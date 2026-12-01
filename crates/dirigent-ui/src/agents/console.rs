//! Sign-in console: the output of a running terminal sign-in as the UI keeps it. The reducer is pure and tested
//! natively. The line the user types is sent at once and never stored here.

use dirigent_protocol::api::{LoginInputRequest, LoginRef};
use dirigent_types::LoginEvent;
use leptos::prelude::*;

use crate::agents::api;
use crate::app::Ctx;

/// One line of console output, with ANSI sequences removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleLine {
    /// Plain text.
    Text(String),
    /// A link the user may open. Only absolute `http` and `https` links are kept.
    Link {
        /// The link, as sent by the server.
        url: String,
    },
}

/// How a sign-in ended, shown as a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitChip {
    /// Whether the sign-in succeeded.
    pub ok: bool,
    /// The final message, with ANSI sequences removed.
    pub message: String,
}

/// The console state for one login: the output and the exit chip. It holds no input line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsoleState {
    /// The output so far, oldest first.
    pub lines: Vec<ConsoleLine>,
    /// Set once the login has ended.
    pub exit: Option<ExitChip>,
}

/// Removes ANSI escape sequences from `text`: CSI sequences (`ESC [` parameters, then a final byte in `@`..=`~`)
/// and two-character escapes (`ESC` followed by one character).
#[must_use]
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        let Some(next) = chars.next() else { break };
        if next == '[' {
            for final_byte in chars.by_ref() {
                if ('@'..='~').contains(&final_byte) {
                    break;
                }
            }
        }
    }
    out
}

/// The link if it is safe to show as an anchor: an absolute `http` or `https` URL with a host part. Everything
/// else, such as `javascript:`, `data:` or `file:`, returns `None`.
#[must_use]
pub fn safe_link(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &trimmed["https://".len()..]
    } else if lower.starts_with("http://") {
        &trimmed["http://".len()..]
    } else {
        return None;
    };
    (!rest.is_empty()).then(|| trimmed.to_owned())
}

impl ConsoleState {
    /// Folds one login event in. Output appends; a link is kept only if [`safe_link`] accepts it; `Finished` sets
    /// the exit chip.
    pub fn apply(&mut self, event: &LoginEvent) {
        match event {
            LoginEvent::Output { text, .. } => {
                self.lines.push(ConsoleLine::Text(strip_ansi(text)));
            }
            LoginEvent::Link { url, .. } => {
                if let Some(url) = safe_link(url) {
                    self.lines.push(ConsoleLine::Link { url });
                }
            }
            LoginEvent::Finished { ok, message, .. } => {
                self.exit = Some(ExitChip { ok: *ok, message: strip_ansi(message) });
            }
        }
    }

    /// Whether the login has ended, so the input line is disabled.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.exit.is_some()
    }
}

/// Renders one console line. Links are anchors with `noopener noreferrer`; the URL is already checked by `safe_link`.
fn render_line(line: ConsoleLine) -> impl IntoView {
    match line {
        ConsoleLine::Text(text) => view! { <p>{text}</p> }.into_any(),
        ConsoleLine::Link { url } => {
            let href = url.clone();
            view! { <p><a href=href rel="noopener noreferrer" target="_blank">{url}</a></p> }.into_any()
        }
    }
}

/// The console of one sign-in: output as text, links as anchors, one input line and the exit chip. The typed line is
/// read from the input element and sent at once; it is never kept in state.
#[component]
pub fn SignInConsole(ctx: Ctx, login_id: String) -> impl IntoView {
    let input: NodeRef<leptos::html::Input> = NodeRef::new();
    let login_id = StoredValue::new(login_id);
    let key = login_id.get_value();
    let console =
        Memo::new(move |_| ctx.state.with(|s| s.catalog.consoles.get(&key).cloned().unwrap_or_default()));
    let finished = move || console.with(ConsoleState::finished);
    let send = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(field) = input.get_untracked() else { return };
        let text = field.value();
        field.set_value("");
        let csrf = ctx.csrf.get_untracked();
        let request = LoginInputRequest { login_id: login_id.get_value(), text };
        leptos::task::spawn_local(async move {
            if let Err(err) = api::login_input(&csrf, &request).await {
                ctx.error.set(Some(err.message));
            }
        });
    };
    let cancel = move |_| {
        let csrf = ctx.csrf.get_untracked();
        let login = LoginRef { login_id: login_id.get_value() };
        leptos::task::spawn_local(async move {
            if let Err(err) = api::login_cancel(&csrf, &login).await {
                ctx.error.set(Some(err.message));
            }
        });
    };
    view! {
        <div class="signin-console">
            <div class="signin-output" role="log" aria-live="polite">
                {move || console.with(|c| c.lines.clone()).into_iter().map(render_line).collect_view()}
            </div>
            <Show when=move || console.with(|c| c.exit.is_some())>
                <p class="chip" data-ready=move || console.with(|c| c.exit.as_ref().is_some_and(|e| e.ok)).to_string()>
                    {move || console.with(|c| c.exit.as_ref().map_or_else(String::new, |e| e.message.clone()))}
                </p>
            </Show>
            <form on:submit=send>
                <label>
                    "Input "
                    <input type="text" node_ref=input disabled=finished autocomplete="off" />
                </label>
                <button type="submit" disabled=finished>"Send"</button>
                <button type="button" on:click=cancel disabled=finished>"Cancel"</button>
            </form>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(text: &str) -> LoginEvent {
        LoginEvent::Output { login_id: "login-1".into(), text: text.into() }
    }

    #[test]
    fn output_appends_in_order() {
        let mut console = ConsoleState::default();
        console.apply(&output("first"));
        console.apply(&output("second"));
        assert_eq!(
            console.lines,
            vec![ConsoleLine::Text("first".into()), ConsoleLine::Text("second".into())]
        );
    }

    #[test]
    fn ansi_sequences_are_removed() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m text"), "red text");
        assert_eq!(strip_ansi("\u{1b}7plain"), "plain");
        assert_eq!(strip_ansi("trailing\u{1b}"), "trailing");
    }

    #[test]
    fn javascript_link_is_dropped() {
        let mut console = ConsoleState::default();
        console.apply(&LoginEvent::Link { login_id: "login-1".into(), url: "javascript:alert(1)".into() });
        assert!(console.lines.is_empty(), "{:?}", console.lines);
    }

    #[test]
    fn https_link_is_kept() {
        let mut console = ConsoleState::default();
        console.apply(&LoginEvent::Link {
            login_id: "login-1".into(),
            url: "https://example.test/login".into(),
        });
        assert_eq!(console.lines, vec![ConsoleLine::Link { url: "https://example.test/login".into() }]);
    }

    #[test]
    fn other_schemes_and_empty_hosts_are_refused() {
        for url in
            ["JavaScript:alert(1)", "data:text/html,x", "file:///etc/passwd", "https://", "http://", ""]
        {
            assert_eq!(safe_link(url), None, "{url}");
        }
    }

    #[test]
    fn finished_sets_the_chip_and_ends_the_input() {
        let mut console = ConsoleState::default();
        assert!(!console.finished());
        console.apply(&LoginEvent::Finished {
            login_id: "login-1".into(),
            ok: true,
            message: "Signed in".into(),
        });
        assert!(console.finished());
        assert_eq!(console.exit, Some(ExitChip { ok: true, message: "Signed in".into() }));
    }
}

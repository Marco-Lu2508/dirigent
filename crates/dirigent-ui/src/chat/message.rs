//! Agent message bodies (P4 PB21). Agent text is split into Markdown and fenced `dirigent-ui` blocks. A block the
//! parser accepts renders as generative UI; a refused block shows its raw text as one text node (CHAT-07).
//!
//! Fences inside another fenced block (for example a ```` ```rust ```` sample that shows a `dirigent-ui` block) are
//! prose, not UI. An unclosed `dirigent-ui` fence is prose too.

use dirigent_types::ui_spec::UiSpec;
use leptos::prelude::*;

use super::ui_spec::{RawBlock, UiSpecView};
use crate::app::Ctx;
use crate::code_block::MarkdownBody;

/// Opening line of a generative UI block.
const OPEN: &str = "```dirigent-ui";
/// Closing line of any fence.
const FENCE: &str = "```";

/// One piece of an agent message, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Markdown text, lines kept exactly as written.
    Markdown(String),
    /// A `dirigent-ui` block: `raw` is the whole block with its fences, `body` is the text between them.
    Ui {
        /// The block with its fence lines, as the agent wrote it.
        raw: String,
        /// The JSON body handed to `UiSpec::parse`.
        body: String,
    },
}

/// Splits agent text into Markdown and `dirigent-ui` blocks, in order.
#[must_use]
pub fn split(text: &str) -> Vec<Part> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut parts = Vec::new();
    let mut markdown = String::new();
    let mut in_other_fence = false;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_end();
        if !in_other_fence
            && trimmed == OPEN
            && let Some(end) = (index + 1..lines.len()).find(|&j| lines[j].trim_end() == FENCE)
        {
            if !markdown.is_empty() {
                parts.push(Part::Markdown(std::mem::take(&mut markdown)));
            }
            parts.push(Part::Ui { raw: lines[index..=end].concat(), body: lines[index + 1..end].concat() });
            index = end + 1;
            continue;
        }
        let opens_fence = trimmed.trim_start().starts_with("```") || trimmed.trim_start().starts_with("~~~");
        if opens_fence {
            in_other_fence = !in_other_fence;
        }
        markdown.push_str(line);
        index += 1;
    }
    if !markdown.is_empty() {
        parts.push(Part::Markdown(markdown));
    }
    parts
}

/// A whole agent message body: Markdown through [`MarkdownBody`], UI blocks through the parser and renderer.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn AgentBody(ctx: Ctx, text: String, complete: bool) -> impl IntoView {
    split(&text)
        .into_iter()
        .map(|part| match part {
            Part::Markdown(md) => view! { <MarkdownBody ctx=ctx text=md complete=complete /> }.into_any(),
            Part::Ui { raw, body } => view! { <UiBlock raw=raw body=body /> }.into_any(),
        })
        .collect_view()
}

/// One `dirigent-ui` block: rendered when the parser accepts it, its raw text when it refuses it.
#[allow(clippy::needless_pass_by_value)]
#[component]
fn UiBlock(raw: String, body: String) -> impl IntoView {
    match UiSpec::parse(&body) {
        Ok(spec) => view! { <div class="ui-spec"><UiSpecView root=spec.root /></div> }.into_any(),
        Err(_) => view! { <RawBlock raw=raw /> }.into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_prose_and_one_block_in_order() {
        let text = "Intro\n```dirigent-ui\n{\"version\":1}\n```\nOutro\n";
        assert_eq!(
            split(text),
            vec![
                Part::Markdown("Intro\n".to_owned()),
                Part::Ui {
                    raw: "```dirigent-ui\n{\"version\":1}\n```\n".to_owned(),
                    body: "{\"version\":1}\n".to_owned(),
                },
                Part::Markdown("Outro\n".to_owned()),
            ]
        );
    }

    #[test]
    fn unclosed_block_stays_prose() {
        let text = "```dirigent-ui\n{\"version\":1}\n";
        assert_eq!(split(text), vec![Part::Markdown(text.to_owned())]);
    }

    #[test]
    fn block_inside_another_fence_is_prose() {
        let text = "```md\n```dirigent-ui\n{}\n```\n```\n";
        assert_eq!(split(text), vec![Part::Markdown(text.to_owned())]);
    }

    #[test]
    fn plain_text_is_one_markdown_part() {
        assert_eq!(split("hello"), vec![Part::Markdown("hello".to_owned())]);
        assert_eq!(split("").len(), 0);
    }
}

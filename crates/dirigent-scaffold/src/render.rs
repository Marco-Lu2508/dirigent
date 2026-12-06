//! Template substitution. Only the literal token `{{name}}` is replaced. Every other `{{...}}` text, including
//! `{{env.HOME}}`, stays exactly as written, so templates cannot read the environment.

/// The one token that templates may use.
pub const NAME_TOKEN: &str = "{{name}}";

/// Replaces every `{{name}}` in `input` with `name`. The name has already passed the charset check, so the result
/// needs no escaping for HTML, TOML or Rust string literals.
#[must_use]
pub fn render_text(input: &str, name: &str) -> String {
    input.replace(NAME_TOKEN, name)
}

//! `badge` node: a short label with a tone. The tone is also written in the class and the text, so colour is never the
//! only signal.

use dirigent_types::ui_spec::Tone;
use leptos::prelude::*;

/// CSS class of a tone.
#[must_use]
pub fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "tone-neutral",
        Tone::Ok => "tone-ok",
        Tone::Warn => "tone-warn",
        Tone::Error => "tone-error",
    }
}

/// A short coloured label.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn BadgeNode(label: String, tone: Tone) -> impl IntoView {
    let class = format!("ui-badge {}", tone_class(tone));
    view! { <span class=class>{label}</span> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_has_its_own_class() {
        let classes = [Tone::Neutral, Tone::Ok, Tone::Warn, Tone::Error].map(tone_class);
        for (i, a) in classes.iter().enumerate() {
            for b in &classes[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }
}

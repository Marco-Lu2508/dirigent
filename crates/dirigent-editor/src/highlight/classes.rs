//! Maps syntect scope names to the backend-neutral [`HighlightClass`] vocabulary.

use dirigent_types::editor::HighlightClass;

/// Ordered rules: the first prefix (on `.`-separated scope segments) that matches decides the class.
const RULES: &[(&str, HighlightClass)] = &[
    ("comment", HighlightClass::Comment),
    ("punctuation.definition.string", HighlightClass::String),
    ("string", HighlightClass::String),
    ("constant.numeric", HighlightClass::Number),
    ("keyword.operator", HighlightClass::Punct),
    ("punctuation", HighlightClass::Punct),
    ("keyword", HighlightClass::Keyword),
    ("storage", HighlightClass::Keyword),
    ("entity.name.function", HighlightClass::Function),
    ("support.function", HighlightClass::Function),
    ("entity.name.type", HighlightClass::Type),
    ("entity.name.class", HighlightClass::Type),
    ("support.type", HighlightClass::Type),
    ("support.class", HighlightClass::Type),
];

/// Class of one scope name, or `None` when the scope is not coloured.
#[must_use]
pub fn classify(scope: &str) -> Option<HighlightClass> {
    RULES.iter().find(|(prefix, _)| has_prefix(scope, prefix)).map(|(_, class)| *class)
}

/// True when `prefix` is the whole scope or its first dot-separated segments.
fn has_prefix(scope: &str, prefix: &str) -> bool {
    scope.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

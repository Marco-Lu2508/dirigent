//! The theme catalogue (P5 look, decision D7): the token values of `light`, `dark` and the twelve named themes.
//!
//! This is the single source of the colour tokens. The CSS custom properties are generated from it by `css.rs`;
//! no copy of the values lives in a stylesheet. Each row lists the values in the order of [`TOKEN_NAMES`].

/// Token names of a theme, in the order of the values of [`Theme::values`]. `--motion` is the last one.
pub const TOKEN_NAMES: [&str; 15] = [
    "bg",
    "surface",
    "border",
    "text",
    "muted",
    "accent",
    "danger",
    "ok",
    "tok-comment",
    "tok-string",
    "tok-keyword",
    "tok-number",
    "tok-function",
    "tok-type",
    "motion",
];

/// One theme: its catalogue name and one value per token of [`TOKEN_NAMES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Name used in `data-theme` and in the settings (`theme` field).
    pub name: &'static str,
    /// Values in the order of [`TOKEN_NAMES`]. Colours are `#rrggbb`; `motion` is a CSS time.
    pub values: [&'static str; 15],
}

/// Every theme of the catalogue, in a fixed order: `light`, `dark`, then the twelve named themes.
pub const THEMES: [Theme; 14] = [
    Theme {
        name: "light",
        values: [
            "#f7f8fb", "#ffffff", "#868fa0", "#1a1d24", "#5b6475", "#2f5fd0", "#b3263c", "#2d7a2d",
            "#5b6475", "#2d7a2d", "#7b3fb0", "#b35c00", "#2f5fd0", "#00758a", "0.2s",
        ],
    },
    Theme {
        name: "dark",
        values: [
            "#0f1115", "#171a21", "#687084", "#e6e8ee", "#9aa3b2", "#7aa2f7", "#f7768e", "#9ece6a",
            "#6b7385", "#9ece6a", "#bb9af7", "#ff9e64", "#7aa2f7", "#2ac3de", "0.2s",
        ],
    },
    Theme {
        name: "solarized-light",
        values: [
            "#fdf6e3", "#eee8d5", "#6f7d7e", "#073642", "#4a5b5f", "#1d5fa8", "#a71d1d", "#4b6a00",
            "#586e75", "#2aa198", "#859900", "#b35c00", "#268bd2", "#0e6e66", "0.2s",
        ],
    },
    Theme {
        name: "solarized-dark",
        values: [
            "#002b36", "#073642", "#7a8e94", "#eee8d5", "#93a1a1", "#6aa9e8", "#ff7b72", "#9bbd3c",
            "#586e75", "#2aa198", "#b58900", "#d33682", "#268bd2", "#2aa198", "0.2s",
        ],
    },
    Theme {
        name: "nord",
        values: [
            "#2e3440", "#3b4252", "#8893a8", "#eceff4", "#a3b1c6", "#88c0d0", "#bf616a", "#a3be8c",
            "#616e88", "#a3be8c", "#b48ead", "#d08770", "#81a1c1", "#8fbcbb", "0.2s",
        ],
    },
    Theme {
        name: "dracula",
        values: [
            "#282a36", "#343746", "#7b86b8", "#f8f8f2", "#bdc3d6", "#bd93f9", "#ff5555", "#50fa7b",
            "#6272a4", "#f1fa8c", "#ff79c6", "#bd93f9", "#50fa7b", "#8be9fd", "0.2s",
        ],
    },
    Theme {
        name: "gruvbox-dark",
        values: [
            "#282828", "#3c3836", "#928374", "#ebdbb2", "#bdae93", "#fabd2f", "#fb4934", "#b8bb26",
            "#928374", "#b8bb26", "#fb4934", "#d3869b", "#83a598", "#8ec07c", "0.2s",
        ],
    },
    Theme {
        name: "gruvbox-light",
        values: [
            "#fbf1c7", "#f2e5bc", "#8f8068", "#3c3836", "#665c54", "#076678", "#9d0006", "#79740e",
            "#928374", "#79740e", "#9d0006", "#8f3f71", "#427b58", "#b57614", "0.2s",
        ],
    },
    Theme {
        name: "one-dark",
        values: [
            "#282c34", "#21252b", "#6e7787", "#dcdfe4", "#abb2bf", "#61afef", "#e06c75", "#98c379",
            "#5c6370", "#98c379", "#c678dd", "#d19a66", "#61afef", "#e5c07b", "0.2s",
        ],
    },
    Theme {
        name: "github-light",
        values: [
            "#ffffff", "#f6f8fa", "#7d8590", "#1f2328", "#59636e", "#0969da", "#cf222e", "#1a7f37",
            "#6e7781", "#0a3069", "#cf222e", "#0550ae", "#8250df", "#953800", "0.2s",
        ],
    },
    Theme {
        name: "github-dark",
        values: [
            "#0d1117", "#161b22", "#7d8590", "#e6edf3", "#8d96a0", "#4493f8", "#f85149", "#3fb950",
            "#8b949e", "#a5d6ff", "#ff7b72", "#79c0ff", "#d2a8ff", "#ffa657", "0.2s",
        ],
    },
    Theme {
        name: "monokai",
        values: [
            "#272822", "#3e3d32", "#8f8c7a", "#f8f8f2", "#b8b29a", "#66d9ef", "#f92672", "#a6e22e",
            "#75715e", "#e6db74", "#f92672", "#ae81ff", "#a6e22e", "#66d9ef", "0.2s",
        ],
    },
    Theme {
        name: "tokyo-night",
        values: [
            "#1a1b26", "#24283b", "#737aa2", "#c0caf5", "#9aa5ce", "#7aa2f7", "#f7768e", "#9ece6a",
            "#565f89", "#9ece6a", "#bb9af7", "#ff9e64", "#7aa2f7", "#2ac3de", "0.2s",
        ],
    },
    Theme {
        name: "catppuccin-latte",
        values: [
            "#eff1f5", "#e6e9ef", "#7c7f93", "#4c4f69", "#5c5f77", "#1e66f5", "#d20f39", "#40a02b",
            "#8c8fa1", "#40a02b", "#8839ef", "#fe640b", "#1e66f5", "#df8e1d", "0.2s",
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::{THEMES, TOKEN_NAMES};

    #[test]
    fn catalogue_has_light_dark_and_twelve_named_themes() {
        assert_eq!(THEMES.len(), 14);
        assert_eq!(THEMES[0].name, "light");
        assert_eq!(THEMES[1].name, "dark");
        assert!(THEMES.iter().all(|theme| theme.name != "system"));
    }

    #[test]
    fn every_theme_has_a_value_for_every_token() {
        for theme in THEMES {
            assert_eq!(theme.values.len(), TOKEN_NAMES.len(), "{}", theme.name);
            assert!(theme.values.iter().all(|value| !value.is_empty()), "{}", theme.name);
        }
    }
}

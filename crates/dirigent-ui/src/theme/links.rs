//! What the page carries for the custom look (P5 look, `PFL8c`, D10 and D11).
//!
//! The custom stylesheet is a `<link rel=stylesheet>` to `/api/v1/custom-css/{id}`, never inline `<style>` text. The
//! wallpaper is a CSS background of the app root, through `/api/v1/wallpapers/{id}`. [`appearance_links`] is pure and
//! decides what is carried; an id that fails [`valid_id`] yields no link, so an id from the settings never reaches a
//! URL unchecked.
//!
//! Order in `<head>`: the generated theme `<style id="dirigent-theme">` comes first, then the custom stylesheet link,
//! so a user stylesheet overrides the theme variables but a theme cannot be applied after it. [`AppearanceLinks`]
//! writes both in that order, every time the settings change.

use dirigent_types::AppearanceSettings;
use leptos::prelude::*;

use super::inject_theme_css;
use crate::app::Ctx;

/// Element id of the custom stylesheet `<link>` in `<head>`.
pub const STYLESHEET_ID: &str = "dirigent-custom-css";
/// Route prefix of a stored stylesheet; the id is appended.
pub const CSS_PREFIX: &str = "/api/v1/custom-css/";
/// Route prefix of a stored wallpaper; the id is appended. This is the sanitiser's allowed prefix for `url(`.
pub const WALLPAPER_PREFIX: &str = "/api/v1/wallpapers/";

/// One thing the page must carry for the appearance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A `<link rel=stylesheet>` to this URL.
    Stylesheet(String),
    /// The app root background: `background-image` with this URL.
    Wallpaper(String),
}

/// Whether `id` has the shape of a server id: a lowercase hyphenated UUID (36 characters, hex digits, hyphens at 8, 13,
/// 18 and 23). Anything else is refused before it can reach a URL or an attribute.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        })
}

/// The links `appearance` needs: a stylesheet when `custom_css_id` names a valid id, a wallpaper when `wallpaper_id`
/// does. Cleared ids and hostile ids give no link, so the element is removed.
#[must_use]
pub fn appearance_links(appearance: &AppearanceSettings) -> Vec<Link> {
    let mut links = Vec::new();
    if let Some(id) = appearance.custom_css_id.as_deref().filter(|id| valid_id(id)) {
        links.push(Link::Stylesheet(format!("{CSS_PREFIX}{id}")));
    }
    if let Some(id) = appearance.wallpaper_id.as_deref().filter(|id| valid_id(id)) {
        links.push(Link::Wallpaper(format!("{WALLPAPER_PREFIX}{id}")));
    }
    links
}

/// Writes `links` to the page: the theme first, then the stylesheet link at the end of `<head>`, and the wallpaper as
/// the `style` attribute of the app root (`.app`). Removing a link removes its element or attribute.
fn apply_links(links: &[Link]) {
    inject_theme_css();
    let doc = document();
    if let Some(old) = doc.get_element_by_id(STYLESHEET_ID)
        && let Some(parent) = old.parent_node()
    {
        let _ = parent.remove_child(&old);
    }
    let stylesheet = links.iter().find_map(|link| match link {
        Link::Stylesheet(href) => Some(href.as_str()),
        Link::Wallpaper(_) => None,
    });
    if let (Some(href), Some(head)) = (stylesheet, doc.head())
        && let Ok(element) = doc.create_element("link")
    {
        let _ = element.set_attribute("rel", "stylesheet");
        let _ = element.set_attribute("href", href);
        element.set_id(STYLESHEET_ID);
        let _ = head.append_child(&element);
    }
    let wallpaper = links.iter().find_map(|link| match link {
        Link::Wallpaper(url) => Some(url.as_str()),
        Link::Stylesheet(_) => None,
    });
    if let Some(root) = doc.query_selector(".app").ok().flatten() {
        match wallpaper {
            // The id is checked by `valid_id`, so the URL contains no quote or parenthesis.
            Some(url) => {
                let _ = root.set_attribute("style", &format!("background-image: url(\"{url}\")"));
            }
            None => {
                let _ = root.remove_attribute("style");
            }
        }
    }
}

/// Mounts the custom look: one effect per settings change calls [`apply_links`]. It renders nothing.
#[component]
pub fn AppearanceLinks(ctx: Ctx) -> impl IntoView {
    // A memo: the effect used to read the whole app state and ran on every change of it, removing and re-adding the
    // stylesheet link each time (a request per terminal frame or log line). Now it runs when the appearance changes.
    let appearance = Memo::new(move |_| ctx.state.with(|s| s.settings.appearance.clone()));
    Effect::new(move |_| {
        apply_links(&appearance_links(&appearance.get()));
    });
}

#[cfg(test)]
mod tests {
    use dirigent_types::AppearanceSettings;

    use super::{Link, appearance_links, valid_id};

    const CSS_ID: &str = "0190a7c2-1f3e-7b2a-9d4c-5e6f7a8b9c0d";
    const WALLPAPER_ID: &str = "0190a7c3-2e4f-7c3b-8e5d-6f7a8b9c0d1e";

    fn with(css: Option<&str>, wallpaper: Option<&str>) -> AppearanceSettings {
        AppearanceSettings {
            custom_css_id: css.map(str::to_owned),
            wallpaper_id: wallpaper.map(str::to_owned),
            ..AppearanceSettings::default()
        }
    }

    #[test]
    fn no_ids_give_no_links() {
        assert_eq!(appearance_links(&with(None, None)).len(), 0);
    }

    #[test]
    fn css_id_gives_a_stylesheet_link_only() {
        let links = appearance_links(&with(Some(CSS_ID), None));
        assert_eq!(links, vec![Link::Stylesheet(format!("/api/v1/custom-css/{CSS_ID}"))]);
    }

    #[test]
    fn wallpaper_id_gives_a_background_only() {
        let links = appearance_links(&with(None, Some(WALLPAPER_ID)));
        assert_eq!(links, vec![Link::Wallpaper(format!("/api/v1/wallpapers/{WALLPAPER_ID}"))]);
    }

    #[test]
    fn both_ids_give_both_links_in_order() {
        let links = appearance_links(&with(Some(CSS_ID), Some(WALLPAPER_ID)));
        assert_eq!(links.len(), 2);
        assert!(matches!(links[0], Link::Stylesheet(_)));
        assert!(matches!(links[1], Link::Wallpaper(_)));
    }

    #[test]
    fn hostile_ids_give_no_link() {
        let hostile = [
            "../../etc/passwd",
            "0190a7c2-1f3e-7b2a-9d4c-5e6f7a8b9c0\"",
            "https://evil.example/x.css",
            "0190A7C2-1F3E-7B2A-9D4C-5E6F7A8B9C0D",
            "0190a7c21f3e7b2a9d4c5e6f7a8b9c0d",
            "",
        ];
        for id in hostile {
            assert!(appearance_links(&with(Some(id), Some(id))).is_empty(), "id {id:?} must give no link");
        }
    }

    #[test]
    fn valid_id_accepts_only_the_hyphenated_lowercase_shape() {
        assert!(valid_id(CSS_ID));
        assert!(!valid_id(&CSS_ID.replace('-', "_")));
        assert!(!valid_id(&CSS_ID[..35]));
    }
}

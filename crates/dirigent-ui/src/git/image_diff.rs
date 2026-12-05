//! Image comparison of a changed image file, from `data:` URLs. Old and new side by side; SVG is never embedded.

// `ImageDiff` is mounted by the Changes tab (GIT27) once it fetches the two blobs; until then nothing calls it.
#![allow(dead_code)]

use dirigent_types::BlobContent;
use leptos::prelude::*;

use super::diff_vm::data_url;

/// Extensions shown as images. Matched case-insensitively.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// True when `path` ends in an image extension this view can show.
#[must_use]
pub fn is_image_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| IMAGE_EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// Old and new image of a file. A missing side means the file was added (no old) or deleted (no new).
#[component]
pub fn ImageDiff(old: Option<BlobContent>, new: Option<BlobContent>) -> impl IntoView {
    view! {
        <div class="image-diff">
            {side("old", "none (added)", old)}
            {side("new", "none (deleted)", new)}
        </div>
    }
}

/// One side: the picture when it has a previewable image, otherwise a note and its size.
fn side(label: &'static str, missing: &'static str, blob: Option<BlobContent>) -> AnyView {
    match blob {
        None => view! { <figure class="image-side"><p class="muted">{missing}</p></figure> }.into_any(),
        Some(blob) => {
            let size = format!("{} bytes", blob.size);
            match data_url(&blob) {
                Some(url) => {
                    view! { <figure class="image-side"><img src=url alt=label /><figcaption>{size}</figcaption></figure> }
                        .into_any()
                }
                None => view! {
                    <figure class="image-side"><p class="muted">"No preview"</p><figcaption>{size}</figcaption></figure>
                }
                .into_any(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_image_path;

    #[test]
    fn image_extensions_match_case_insensitively() {
        assert!(is_image_path("logo.PNG"));
        assert!(is_image_path("dir/photo.jpeg"));
        assert!(!is_image_path("icon.svg"));
        assert!(!is_image_path("README"));
        assert!(!is_image_path("notes.txt"));
    }
}

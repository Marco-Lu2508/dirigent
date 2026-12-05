//! Image comparison of a changed image file, from `data:` URLs. Filled by GIT26.

#![allow(dead_code)] // Stub: the caller arrives with GIT26.

use dirigent_types::BlobContent;
use leptos::prelude::*;

/// Old and new image of a file. Until GIT26 lands it shows a placeholder.
#[component]
pub fn ImageDiff(old: Option<BlobContent>, new: Option<BlobContent>) -> impl IntoView {
    let _ = (old, new);
    view! { <p class="muted">"Not available yet"</p> }
}

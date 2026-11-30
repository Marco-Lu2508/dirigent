//! The divider that marks a context compaction in the transcript. Drawn by CV-21.

use leptos::prelude::*;

/// A compaction divider. Empty until CV-21.
#[component]
pub fn CompactionItem() -> impl IntoView {
    view! { <div class="compaction" role="separator"></div> }
}

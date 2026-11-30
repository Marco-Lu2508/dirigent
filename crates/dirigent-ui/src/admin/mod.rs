//! Admin pages for each Hermes agent: profiles, skills, memory and schedules. Placeholder until HM-H8a fills them.

pub mod memory;
pub mod profiles;
pub mod schedules;
pub mod skills;

use leptos::prelude::*;

/// Admin page: an empty state until an agent's admin pages can be listed.
#[component]
pub fn AdminPage() -> impl IntoView {
    view! {
        <section class="admin" aria-label="Admin">
            <h2>"Admin"</h2>
            <p class="muted empty">"Choose an agent to manage its profiles, skills, memory and schedules."</p>
        </section>
    }
}

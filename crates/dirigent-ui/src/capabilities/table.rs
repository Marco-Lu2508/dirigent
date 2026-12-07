//! Table components of the capabilities page (P4 PB16). Every server text (names, versions, sources, error text) is
//! rendered as a text node; nothing is set as HTML. DOM code only compiles for wasm32; it was not executed here.

use leptos::prelude::*;

use super::model::{Group, View, enabled_label, kind_label};

/// The page body for one listing: a table per kind, or the empty state, or one error row.
#[component]
pub fn CapabilityTable(view: View) -> impl IntoView {
    match view {
        View::Empty => view! {
            <p class="capabilities-empty">"This agent reports no installed capabilities."</p>
        }
        .into_any(),
        View::Error(row) => view! {
            <table class="capabilities-table">
                <tbody>
                    <tr class="capabilities-error">
                        <th scope="row">{row.code}</th>
                        <td>{row.message}</td>
                    </tr>
                    {row.stderr.map(|text| view! {
                        <tr>
                            <td colspan="2"><pre class="capabilities-stderr">{text}</pre></td>
                        </tr>
                    })}
                </tbody>
            </table>
        }
        .into_any(),
        View::Rows(groups) => view! {
            <div class="capabilities-groups">
                {groups.into_iter().map(group_table).collect_view()}
            </div>
        }
        .into_any(),
    }
}

/// One kind's table: name, version, source and the enabled flag.
fn group_table(group: Group) -> impl IntoView {
    let title = kind_label(group.kind);
    view! {
        <section class="capabilities-group">
            <h3>{title}</h3>
            <table class="capabilities-table">
                <thead>
                    <tr>
                        <th scope="col">"Name"</th>
                        <th scope="col">"Version"</th>
                        <th scope="col">"Source"</th>
                        <th scope="col">"Enabled"</th>
                    </tr>
                </thead>
                <tbody>
                    {group.rows.into_iter().map(|item| {
                        let version = item.version.unwrap_or_default();
                        let enabled = enabled_label(item.enabled);
                        view! {
                            <tr>
                                <th scope="row">{item.name}</th>
                                <td>{version}</td>
                                <td>{item.source}</td>
                                <td>{enabled}</td>
                            </tr>
                        }
                    }).collect_view()}
                </tbody>
            </table>
        </section>
    }
}

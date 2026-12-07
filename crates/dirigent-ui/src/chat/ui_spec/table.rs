//! `table` node: text cells, with rendered rows capped at [`MAX_ROWS`].

use leptos::prelude::*;

/// Most body rows rendered; the rest are reported as truncated.
pub const MAX_ROWS: usize = 500;

/// Rows shown for a table of `total` rows.
#[must_use]
pub fn shown_rows(total: usize) -> usize {
    total.min(MAX_ROWS)
}

/// A table with a header row and at most [`MAX_ROWS`] body rows. Every cell is a text node.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn TableNode(headers: Vec<String>, rows: Vec<Vec<String>>) -> impl IntoView {
    let total = rows.len();
    let head = headers.into_iter().map(|h| view! { <th scope="col">{h}</th> }).collect_view();
    let body = rows
        .into_iter()
        .take(shown_rows(total))
        .map(|row| {
            let cells = row.into_iter().map(|cell| view! { <td>{cell}</td> }).collect_view();
            view! { <tr>{cells}</tr> }
        })
        .collect_view();
    let truncated = (total > MAX_ROWS).then(|| {
        view! { <p class="ui-truncated">{format!("Showing {MAX_ROWS} of {total} rows; the rest is truncated.")}</p> }
    });
    view! {
        <div class="ui-table-wrap">
            <table class="ui-table">
                <thead><tr>{head}</tr></thead>
                <tbody>{body}</tbody>
            </table>
            {truncated}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_cap_is_applied() {
        assert_eq!(shown_rows(0), 0);
        assert_eq!(shown_rows(3), 3);
        assert_eq!(shown_rows(500), 500);
        assert_eq!(shown_rows(501), 500);
    }
}

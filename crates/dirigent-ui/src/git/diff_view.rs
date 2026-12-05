//! The diff view: split or inline layout of one file's diff, windowed for large diffs, with hunk actions and a
//! toolbar that stores its options in `Settings.git`.

use dirigent_diff::layout::{Cell, RowView, row_count, window_rows};
use dirigent_protocol::api::SettingsUpdateRequest;
use dirigent_protocol::routes;
use dirigent_types::{DiffViewMode, FileDiff, LineKind, Settings, Span};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;

use super::api;
use super::diff_vm;
use super::image_diff::is_image_path;
use crate::api::post;
use crate::app::Ctx;
use crate::panel_settings::patch_for;

/// Callbacks of the hunk buttons. Each receives the hunk id of the diff.
#[derive(Debug, Clone, Copy)]
pub struct HunkActions {
    /// Stages one hunk.
    pub stage: Callback<u32>,
    /// Unstages one hunk.
    pub unstage: Callback<u32>,
    /// Discards one hunk.
    pub discard: Callback<u32>,
}

/// Diff of one file. Scrolls inside its own region; only the rows in view are mounted.
#[component]
pub fn DiffView(
    file: Signal<FileDiff>,
    mode: Signal<DiffViewMode>,
    actions: Option<HunkActions>,
) -> impl IntoView {
    let ctx = use_context::<Ctx>();
    let scroll = RwSignal::new(0.0_f64);
    let viewport = RwSignal::new(diff_vm::ROW_HEIGHT_PX * 30.0);
    let word_diff = move || ctx.is_none_or(|c| c.state.with(|s| s.settings.git.word_diff));
    let body = move || {
        file.with(|f| {
            let m = mode.get();
            let total = row_count(f, m);
            let range = diff_vm::visible_rows(total, scroll.get(), viewport.get());
            let (top, bottom) = diff_vm::spacers(total, &range);
            let rows = window_rows(f, m, range.start, range.len(), word_diff());
            let views: Vec<AnyView> = rows.into_iter().map(|row| row_view(f, row, actions)).collect();
            (top, bottom, views)
        })
    };
    let summary = move || file.with(summary_view);
    let region_label = move || file.with(|f| f.path.clone());
    view! {
        <div class="diff-view">
            {ctx.map(|c| toolbar(c, mode))}
            {move || summary()}
            <div class="diff-scroll" role="region" aria-label=region_label
                on:scroll=move |ev| {
                    if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
                        scroll.set(f64::from(el.scroll_top()));
                        viewport.set(f64::from(el.client_height()));
                    }
                }>
                {move || {
                    let (top, bottom, views) = body();
                    view! {
                        <div class="diff-spacer" style=format!("height:{top}px")></div>
                        {views}
                        <div class="diff-spacer" style=format!("height:{bottom}px")></div>
                    }
                }}
            </div>
        </div>
    }
}

/// Path (with `old → new` for renames), counts and banners of the file.
fn summary_view(file: &FileDiff) -> AnyView {
    let path = match &file.old_path {
        Some(old) => format!("{old} → {}", file.path),
        None => file.path.clone(),
    };
    let banner = if file.truncated {
        Some("Diff truncated: only part of the file is shown.")
    } else if file.binary && is_image_path(&file.path) {
        Some("Image changed: no preview in this view.")
    } else if file.binary {
        Some("Binary file: no text diff.")
    } else if file.submodule {
        Some("Submodule change.")
    } else {
        None
    };
    let counts = format!("+{} −{}", file.additions, file.deletions);
    view! {
        <header class="diff-header">
            <code class="diff-path">{path}</code>
            <span class="diff-counts">{counts}</span>
            {banner.map(|text| view! { <p class="banner banner-info" role="status">{text}</p> })}
        </header>
    }
    .into_any()
}

/// Layout toggle and the option checkboxes. Each change is saved as a settings patch; whitespace also reloads.
fn toolbar(ctx: Ctx, mode: Signal<DiffViewMode>) -> impl IntoView {
    let toggle_label = move || match diff_vm::mode_toggle(mode.get()) {
        DiffViewMode::Inline => "Inline",
        DiffViewMode::Split => "Split",
    };
    view! {
        <div class="diff-toolbar">
            <button type="button" class="btn" on:click=move |_| {
                save(ctx, &["git", "view"], mode_name(diff_vm::mode_toggle(mode.get_untracked())), false);
            }>{move || format!("Show {}", toggle_label().to_lowercase())}</button>
            <label>
                <input type="checkbox"
                    prop:checked=move || ctx.state.with(|s| s.settings.git.word_diff)
                    on:change=move |ev| save(ctx, &["git", "word_diff"], json!(checked(&ev)), false)/>
                " Word diff"
            </label>
            <label>
                <input type="checkbox"
                    prop:checked=move || ctx.state.with(|s| s.settings.git.ignore_whitespace)
                    on:change=move |ev| save(ctx, &["git", "ignore_whitespace"], json!(checked(&ev)), true)/>
                " Whitespace"
            </label>
        </div>
    }
}

/// Saves one `Settings.git` key through the settings patch call; `reload` requests the diff again afterwards.
fn save(ctx: Ctx, path: &'static [&'static str], value: Value, reload: bool) {
    let merge = patch_for(path, value);
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = SettingsUpdateRequest { patch: merge };
        match post::<_, Settings>(routes::SETTINGS_UPDATE, Some(token.as_str()), &body).await {
            Ok(settings) => ctx.state.update(|s| s.settings = settings),
            Err(err) => {
                ctx.error.set(Some(err.message));
                return;
            }
        }
        if reload {
            let target = ctx.state.with_untracked(|s| (s.git.repo.clone(), s.git.selection.clone()));
            if let (Some(repo), Some(selection)) = target {
                api::load_diff(ctx, repo, selection).await;
            }
        }
    });
}

fn mode_name(mode: DiffViewMode) -> Value {
    match mode {
        DiffViewMode::Split => json!("split"),
        DiffViewMode::Inline => json!("inline"),
    }
}

fn checked(ev: &web_sys::Event) -> bool {
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .is_some_and(|input| input.checked())
}

/// One row of the window as a view. Hunk headers get the hunk buttons when `actions` is set.
fn row_view(file: &FileDiff, row: RowView, actions: Option<HunkActions>) -> AnyView {
    match row {
        RowView::HunkHeader { text } => {
            let buttons = actions.zip(diff_vm::hunk_id_for_header(file, &text)).map(|(acts, id)| {
                view! {
                    <span class="hunk-actions">
                        <button type="button" class="btn" on:click=move |_| acts.stage.run(id)>"Stage"</button>
                        <button type="button" class="btn" on:click=move |_| acts.unstage.run(id)>"Unstage"</button>
                        <button type="button" class="btn btn-reject" on:click=move |_| acts.discard.run(id)>"Discard"</button>
                    </span>
                }
            });
            view! {
                <div class="diff-row diff-hunk" role="row">
                    <span class="code">{text}</span>
                    {buttons}
                </div>
            }
            .into_any()
        }
        RowView::Inline { kind, old_no, new_no, text, spans } => {
            let class = format!("diff-row {}", kind_class(kind));
            let sign = sign(kind);
            let pieces = text_pieces(&text, &spans);
            view! {
                <div class=class role="row">
                    <span class="gutter">{num(old_no)}</span>
                    <span class="gutter">{num(new_no)}</span>
                    <span class="sign" aria-hidden="true">{sign}</span>
                    <span class="code">{pieces}</span>
                </div>
            }
            .into_any()
        }
        RowView::Split { left, right } => view! {
            <div class="diff-row split" role="row">
                {split_cell(left)}
                {split_cell(right)}
            </div>
        }
        .into_any(),
    }
}

fn split_cell(cell: Option<Cell>) -> AnyView {
    match cell {
        Some(cell) => {
            let class = format!("cell {}", kind_class(cell.kind));
            let pieces = text_pieces(&cell.text, &cell.spans);
            let no = num(Some(cell.no));
            view! {
                <span class=class>
                    <span class="gutter">{no}</span>
                    <span class="sign" aria-hidden="true">{sign(cell.kind)}</span>
                    <span class="code">{pieces}</span>
                </span>
            }
            .into_any()
        }
        None => view! { <span class="cell empty"></span> }.into_any(),
    }
}

/// Text with the changed ranges in `<mark>` elements. Rendered as text nodes, never as HTML.
fn text_pieces(text: &str, spans: &[Span]) -> Vec<AnyView> {
    diff_vm::split_by_spans(text, spans)
        .into_iter()
        .map(|(part, marked)| {
            if marked {
                view! { <mark>{part}</mark> }.into_any()
            } else {
                view! { <span>{part}</span> }.into_any()
            }
        })
        .collect()
}

fn num(no: Option<u32>) -> String {
    no.map_or_else(String::new, |n| n.to_string())
}

fn kind_class(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Added => "diff-added",
        LineKind::Removed => "diff-removed",
        LineKind::Context => "diff-context",
    }
}

fn sign(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Added => "+",
        LineKind::Removed => "−",
        LineKind::Context => " ",
    }
}

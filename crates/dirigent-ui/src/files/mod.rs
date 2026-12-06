//! Files browser: the lazy, virtualised tree and the preview pane. The tree state and the preview chooser are pure
//! (`tree`, `preview`) and tested natively; this module is the Leptos glue. Names and contents are untrusted: every
//! one is rendered as a text node, and the only raw HTML is the sanitised Markdown of `preview_markdown`.
//!
//! No caller until the panel mounts `FilesBrowser` (ED21 wiring); the native tests still exercise every item.

#![allow(dead_code)]

pub mod api;
pub mod preview;
pub mod preview_markdown;
pub mod preview_media;
pub mod preview_office;
pub mod tree;

use dirigent_types::DirEntry;
use leptos::prelude::*;

use crate::editor::EditorView;
use preview::{Preview, choose, download_name, download_url, preview_url};
use preview_markdown::MarkdownView;
use preview_media::{ImagePreview, PdfPreview};
use tree::{ROW_HEIGHT_PX, TREE_VIEWPORT_PX, TreeState, window};

/// Row index to its top offset in pixels. The row count is far below 2^52, so the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn row_px(index: usize) -> f64 {
    index as f64 * ROW_HEIGHT_PX
}

/// Files browser of one project. `root` is the project identifier; the root directory is listed on mount and every
/// other directory when it is first expanded.
#[component]
pub fn FilesBrowser(#[prop(into)] root: String) -> impl IntoView {
    let root = StoredValue::new(root);
    let tree = RwSignal::new(TreeState::new());
    let scroll = RwSignal::new(0.0_f64);
    let selected = RwSignal::new(None::<DirEntry>);

    // Sends the `FILES_LIST` request of one directory and stores the answer. Copy-able: it captures only signals
    // and the stored root.
    let list = move |dir: String| {
        let project = root.get_value();
        leptos::task::spawn_local(async move {
            match api::list(&project, &dir).await {
                Ok(answer) => tree.update(|t| t.set_loaded(&dir, answer.entries)),
                Err(err) => tree.update(|t| t.set_failed(&dir, err.message)),
            }
        });
    };

    // Expand or collapse a directory; a listing is requested only when the tree asks for it.
    let toggle = move |dir: String| {
        let requested = tree.try_update(|t| t.toggle(&dir)).flatten();
        if let Some(dir) = requested {
            list(dir);
        }
    };

    // Root listing on mount.
    let first = tree.try_update(|t| t.request("")).flatten();
    if let Some(dir) = first {
        list(dir);
    }

    let rows = Memo::new(move |_| tree.with(TreeState::rows));
    let window_rows = move || {
        let all = rows.get();
        let range = window(all.len(), scroll.get());
        let start = range.start;
        let slice: Vec<_> = all.get(range).unwrap_or(&[]).to_vec();
        (all.len(), start, slice)
    };

    view! {
        <div class="files-browser">
            <div
                class="files-tree"
                role="tree"
                aria-label="Project files"
                style=format!("overflow:auto;height:{TREE_VIEWPORT_PX}px;position:relative")
                on:scroll=move |ev| {
                    let target = event_target::<web_sys::HtmlElement>(&ev);
                    scroll.set(f64::from(target.scroll_top()));
                }
            >
                <div style=move || format!("height:{}px;position:relative", row_px(window_rows().0))>
                    <For
                        each=move || {
                            let (_, start, slice) = window_rows();
                            slice.into_iter().enumerate().map(|(i, row)| (start + i, row)).collect::<Vec<_>>()
                        }
                        key=|(index, row)| (*index, row.entry.path.0.clone(), row.expanded)
                        children=move |(index, row)| {
                            let top = row_px(index);
                            let indent = row.depth * 16 + 4;
                            let is_dir = row.entry.is_dir;
                            let dir_path = row.entry.path.0.clone();
                            let entry = row.entry.clone();
                            let expanded = row.expanded;
                            view! {
                                <div
                                    class="files-row"
                                    role="treeitem"
                                    aria-expanded=move || is_dir.then(|| expanded.to_string())
                                    style=format!(
                                        "position:absolute;left:0;right:0;height:{ROW_HEIGHT_PX}px;top:{top}px;padding-left:{indent}px"
                                    )
                                    on:click=move |_| {
                                        if is_dir {
                                            toggle(dir_path.clone());
                                        } else {
                                            selected.set(Some(entry.clone()));
                                        }
                                    }
                                >
                                    // Names are text nodes: never raw HTML.
                                    {if is_dir { "▸ " } else { "" }}
                                    {row.entry.name.clone()}
                                </div>
                            }
                        }
                    />
                </div>
            </div>
            <FilePreview root=root.get_value() selected=selected />
        </div>
    }
}

/// What the preview pane holds for the selected file. Fetched content is stored as text or sanitised HTML only.
#[derive(Debug, Clone, PartialEq)]
enum Content {
    /// Nothing selected, or the file needs no fetch (image, PDF, download only).
    Idle,
    /// A `FILES_OPEN`, `FILES_MARKDOWN` or `FILES_OFFICE` request is in flight.
    Loading,
    /// Text of a `FILES_OPEN` answer, for the read-only editor.
    Text(String),
    /// Sanitised Markdown HTML of `FILES_MARKDOWN`; checked again by [`preview_markdown::check`].
    Markdown(String),
    /// Office answer, already reduced to body, note and download flag.
    Office(preview_office::OfficeView),
    /// The request failed; the message is shown.
    Failed(String),
}

/// Preview pane of the selected entry. The component is chosen by [`choose`]. Text opens the read-only editor,
/// Markdown is checked and shown, Office shows the converted text or its note. Names and contents are never placed
/// in the DOM as raw HTML, except the sanitised Markdown through its one checked path.
#[component]
pub fn FilePreview(#[prop(into)] root: String, selected: RwSignal<Option<DirEntry>>) -> impl IntoView {
    let root = StoredValue::new(root);
    let content = RwSignal::new(Content::Idle);

    // Fetch the content the chooser needs when the selection changes. Image, PDF and download-only files need none.
    Effect::new(move |_| {
        let Some(entry) = selected.get() else {
            content.set(Content::Idle);
            return;
        };
        let project = root.get_value();
        let path = entry.path.clone();
        match choose(entry.kind, &entry.name) {
            Preview::Editor => {
                content.set(Content::Loading);
                leptos::task::spawn_local(async move {
                    content.set(match api::open(&project, &path).await {
                        Ok(answer) => Content::Text(answer.text),
                        Err(err) => Content::Failed(err.message),
                    });
                });
            }
            Preview::Markdown => {
                content.set(Content::Loading);
                leptos::task::spawn_local(async move {
                    content.set(match api::markdown(&project, &path).await {
                        Ok(answer) => Content::Markdown(answer.html),
                        Err(err) => Content::Failed(err.message),
                    });
                });
            }
            Preview::Office => {
                content.set(Content::Loading);
                leptos::task::spawn_local(async move {
                    content.set(match api::office(&project, &path).await {
                        Ok(answer) => Content::Office(preview_office::office_view(&answer)),
                        Err(err) => Content::Failed(err.message),
                    });
                });
            }
            _ => content.set(Content::Idle),
        }
    });

    move || {
        let Some(entry) = selected.get() else {
            return view! { <p class="files-note">"Select a file to preview it."</p> }.into_any();
        };
        let url = preview_url(&root.get_value(), entry.path.as_str());
        let download = download_url(&root.get_value(), entry.path.as_str());
        let link = view! {
            <a class="files-download" href=download download=download_name(&entry.name)>"Download"</a>
        };
        let name = entry.name.clone();
        match choose(entry.kind, &name) {
            Preview::Image => view! { <ImagePreview src=url name=name /> }.into_any(),
            Preview::Pdf => view! { <PdfPreview src=url name=name /> }.into_any(),
            Preview::DownloadOnly => view! {
                <p class="files-note">"No inline preview for this file."</p>
                {link}
            }
            .into_any(),
            _ => match content.get() {
                Content::Idle | Content::Loading => view! { <p class="files-note">"Loading…"</p> }.into_any(),
                Content::Failed(message) => view! { <p class="files-note">{message}</p>{link} }.into_any(),
                Content::Text(text) => view! {
                    <EditorView text=text read_only=true />
                    {link}
                }
                .into_any(),
                Content::Markdown(html) => view! {
                    <MarkdownView html=html download=download_url(&root.get_value(), entry.path.as_str()) />
                }
                .into_any(),
                Content::Office(view_data) => view! {
                    <p class="files-note">{view_data.note.clone()}</p>
                    <p class="files-office">{view_data.body.clone()}</p>
                    {link}
                }
                .into_any(),
            },
        }
    }
}

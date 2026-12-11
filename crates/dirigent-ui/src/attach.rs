//! Attachment controls in the composer: pick, drop and paste files, and the tray of the draft.
//!
//! The rules (`classify`, `plan_attachments`, `format_size`, `tray_rows`) are pure and tested natively. The server
//! decides again on upload; the verdicts here only spare the user a round trip.

use dirigent_types::{AgentCapabilities, AttachmentKind, AttachmentMeta, AttachmentSettings};
use leptos::ev::ClipboardEvent;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{DragEvent, Event, File, HtmlInputElement};

use crate::act_attach::{Entry, Status, finish_entry, next_key, remove_entry, upload_bytes};
use crate::app::Ctx;

/// Extensions accepted as images when the MIME type is empty or generic.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// Extensions accepted as text when the MIME type is empty or generic.
const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "log", "csv", "json", "toml", "yaml", "yml", "xml", "rs", "py", "js", "ts", "html", "css",
    "sh",
];
/// The file picker's `accept` list; the rules in `classify` remain the authority.
pub const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp,text/*,.txt,.md,.log,.csv,.json,.toml,.yaml,.yml,.xml,.rs,.py,.js,.ts,.html,.css,.sh";

/// A file as the browser describes it, before any upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// File name as the user sees it.
    pub name: String,
    /// MIME type the browser reports; may be empty.
    pub mime: String,
    /// Size in bytes.
    pub size: u64,
}

/// The advisory outcome for one picked file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The file may be uploaded as this kind.
    Accept(AttachmentKind),
    /// The file is refused; the text is for the user.
    Refuse(String),
}

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase())
}

/// Decides the kind of a file from its MIME type, or from its extension when the MIME type is empty or generic.
/// `None` means unsupported.
#[must_use]
pub fn classify(name: &str, mime: &str) -> Option<AttachmentKind> {
    let mime = mime.to_ascii_lowercase();
    if matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") {
        return Some(AttachmentKind::Image);
    }
    if mime.starts_with("text/") || mime == "application/json" {
        return Some(AttachmentKind::Text);
    }
    let ext = extension(name)?;
    if mime.is_empty() || mime == "application/octet-stream" {
        if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            return Some(AttachmentKind::Image);
        }
        if TEXT_EXTENSIONS.contains(&ext.as_str()) {
            return Some(AttachmentKind::Text);
        }
    }
    None
}

/// Human-readable size with integer arithmetic: `512 B`, `1.5 KiB`, `10.0 MiB`.
#[must_use]
pub fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    if bytes < KIB {
        return format!("{bytes} B");
    }
    let (base, name) = if bytes < MIB { (KIB, "KiB") } else { (MIB, "MiB") };
    let tenths = bytes * 10 / base;
    format!("{}.{} {name}", tenths / 10, tenths % 10)
}

/// Checks a batch of picked files against the draft (`current`), the agent's image support and the limits.
/// Files are judged in order; a refused file does not count against the later ones.
#[must_use]
pub fn plan_attachments(
    files: &[Candidate],
    current: &[AttachmentMeta],
    caps: &AgentCapabilities,
    limits: &AttachmentSettings,
) -> Vec<Verdict> {
    let mut count = u64::try_from(current.len()).unwrap_or(u64::MAX);
    let mut total: u64 = current.iter().map(|meta| meta.size).sum();
    files
        .iter()
        .map(|file| {
            let Some(kind) = classify(&file.name, &file.mime) else {
                return Verdict::Refuse(format!(
                    "{} is not a supported type (PNG, JPEG, GIF, WebP or text).",
                    file.name
                ));
            };
            if kind == AttachmentKind::Image && !caps.image_prompts {
                return Verdict::Refuse("This agent does not accept images.".to_owned());
            }
            let limit =
                if kind == AttachmentKind::Image { limits.max_image_bytes } else { limits.max_text_bytes };
            if file.size > limit {
                return Verdict::Refuse(format!(
                    "{} is larger than the {} limit.",
                    file.name,
                    format_size(limit)
                ));
            }
            if count + 1 > u64::from(limits.max_per_message) {
                return Verdict::Refuse(format!(
                    "A message takes at most {} attachments.",
                    limits.max_per_message
                ));
            }
            if total + file.size > limits.max_total_bytes {
                return Verdict::Refuse(format!(
                    "Attachments together are larger than the {} limit.",
                    format_size(limits.max_total_bytes)
                ));
            }
            count += 1;
            total += file.size;
            Verdict::Accept(kind)
        })
        .collect()
}

/// What the tray shows for one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayRow {
    /// Key used by the remove button.
    pub key: u64,
    /// File name.
    pub name: String,
    /// Size as text.
    pub size_label: String,
    /// Thumbnail path, for a finished image.
    pub thumb: Option<String>,
    /// Upload state, as text for the row.
    pub status_label: String,
}

/// Rows of the tray, in the order the files were added.
#[must_use]
pub fn tray_rows(entries: &[Entry]) -> Vec<TrayRow> {
    entries
        .iter()
        .map(|entry| {
            let (thumb, status_label) = match &entry.status {
                Status::Uploading => (None, "Uploading…".to_owned()),
                Status::Done(meta) => {
                    let thumb = (meta.kind == AttachmentKind::Image)
                        .then(|| dirigent_protocol::routes::attachment_path(&meta.id));
                    (thumb, "Attached".to_owned())
                }
                Status::Failed(message) => (None, message.clone()),
            };
            TrayRow {
                key: entry.key,
                name: entry.name.clone(),
                size_label: format_size(entry.size),
                thumb,
                status_label,
            }
        })
        .collect()
}

/// Adds picked files: refused ones show as failed rows, accepted ones upload and join the draft when done.
/// The draft is the one of the session open at pick time (`origin`): an upload that finishes after a
/// session switch still lands in its own session's draft, never in the session that is open by then.
pub fn add_candidates(ctx: Ctx, entries: RwSignal<Vec<Entry>>, files: Vec<(File, Candidate)>) {
    let (draft, caps, limits, origin) = ctx.state.with_untracked(|s| {
        let caps = s
            .open
            .as_ref()
            .and_then(|id| s.details.get(id))
            .map_or_else(AgentCapabilities::default, |detail| detail.capabilities);
        (s.drafts.attachments(s.open.as_ref()).to_vec(), caps, s.settings.attachments.clone(), s.open.clone())
    });
    let candidates: Vec<Candidate> = files.iter().map(|(_, candidate)| candidate.clone()).collect();
    let verdicts = plan_attachments(&candidates, &draft, &caps, &limits);
    for ((file, candidate), verdict) in files.into_iter().zip(verdicts) {
        let key = next_key(&entries.get_untracked());
        match verdict {
            Verdict::Refuse(message) => {
                let entry = Entry {
                    key,
                    name: candidate.name,
                    size: candidate.size,
                    status: Status::Failed(message),
                };
                entries.update(|list| {
                    list.push(entry);
                });
            }
            Verdict::Accept(kind) => {
                let entry = Entry {
                    key,
                    name: candidate.name.clone(),
                    size: candidate.size,
                    status: Status::Uploading,
                };
                entries.update(|list| {
                    list.push(entry);
                });
                let csrf = ctx.csrf.get_untracked();
                let origin = origin.clone();
                leptos::task::spawn_local(async move {
                    let result = match read_file(&file).await {
                        Ok(bytes) => upload_bytes(&csrf, &candidate.name, kind, &bytes).await,
                        Err(message) => Err(message),
                    };
                    // The row may have been removed (or the draft cleared) while uploading: only a still
                    // listed row joins its origin session's draft.
                    let still_listed =
                        ctx.state.with_untracked(|s| s.drafts.draft(origin.as_ref()).tray_lists(key))
                            || entries.with_untracked(|list| list.iter().any(|e| e.key == key));
                    if let (Ok(meta), true) = (&result, still_listed) {
                        ctx.state.update(|s| s.drafts.add_attachment(origin.as_ref(), meta.clone()));
                    }
                    let outcome = result.clone();
                    ctx.state.update(|s| s.drafts.draft_mut(origin.as_ref()).finish_tray(key, outcome));
                    // The tray signal mirrors the origin draft while that session is the open one.
                    if ctx.state.with_untracked(|s| s.open.clone()) == origin {
                        entries.update(|list| finish_entry(list, key, result));
                    }
                });
            }
        }
    }
}

/// Reads a browser `File` into bytes.
async fn read_file(file: &File) -> Result<Vec<u8>, String> {
    let buffer =
        JsFuture::from(file.array_buffer()).await.map_err(|_| "The file could not be read.".to_owned())?;
    Ok(web_sys::js_sys::Uint8Array::new(&buffer).to_vec())
}

/// Turns a browser `File` into a candidate for the rules.
// Browser sizes are non-negative byte counts stored as f64; a non-finite or negative value clamps to 0 and the server decides.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn candidate_of(file: &File) -> Candidate {
    Candidate {
        name: file.name(),
        mime: file.type_(),
        // The browser reports a non-negative size; a bad value becomes 0 and the server decides anyway.
        size: file.size().max(0.0) as u64,
    }
}

/// Converts a file list into (file, candidate) pairs.
pub fn files_from(list: impl IntoIterator<Item = File>) -> Vec<(File, Candidate)> {
    list.into_iter()
        .map(|file| {
            let candidate = candidate_of(&file);
            (file, candidate)
        })
        .collect()
}

/// Button that opens the file picker. A native file input, so it is keyboard reachable.
#[component]
pub fn AttachButton(ctx: Ctx, entries: RwSignal<Vec<Entry>>) -> impl IntoView {
    let on_change = move |ev: Event| {
        let Some(input) = ev.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok()) else {
            return;
        };
        let picked =
            input.files().map(|list| (0..list.length()).filter_map(|i| list.get(i)).collect::<Vec<File>>());
        input.set_value("");
        if let Some(files) = picked {
            add_candidates(ctx, entries, files_from(files));
        }
    };
    view! {
        <div class="attach-button">
            <label for="attach-input" class="attach-label">"Attach files"</label>
            <input
                id="attach-input"
                type="file"
                multiple=true
                accept=ACCEPT
                aria-label="Attach files"
                on:change=on_change
            />
        </div>
    }
}

/// Row of attachments on the draft: a thumbnail or a file chip, its size and state, and remove.
#[component]
pub fn AttachmentTray(ctx: Ctx, entries: RwSignal<Vec<Entry>>) -> impl IntoView {
    let on_dragover = move |ev: DragEvent| ev.prevent_default();
    let on_drop = move |ev: DragEvent| {
        ev.prevent_default();
        let Some(list) = ev.data_transfer().and_then(|dt| dt.files()) else {
            return;
        };
        let files = (0..list.length()).filter_map(|i| list.get(i));
        add_candidates(ctx, entries, files_from(files));
    };
    view! {
        <div class="attachment-tray" aria-label="Attachments" on:dragover=on_dragover on:drop=on_drop>
            <For
                each=move || tray_rows(&entries.get())
                key=|row| row.key
                children=move |row| {
                    let key = row.key;
                    let remove_label = format!("Remove {}", row.name);
                    let thumb = row.thumb.clone();
                    let name = row.name.clone();
                    view! {
                        <div class="attachment-row">
                            {match thumb {
                                Some(src) => view! { <img class="attachment-thumb" src=src alt=name.clone() width="160" /> }.into_any(),
                                None => view! { <span class="attachment-chip">{name.clone()}</span> }.into_any(),
                            }}
                            <span class="attachment-meta">{row.size_label.clone()}" · "{row.status_label.clone()}</span>
                            <button
                                type="button"
                                class="btn attachment-remove"
                                aria-label=remove_label
                                on:click=move |_| {
                                    let removed = entries.with_untracked(|list| {
                                        list.iter().find(|e| e.key == key).and_then(|e| match &e.status {
                                            Status::Done(meta) => Some(meta.id.clone()),
                                            _ => None,
                                        })
                                    });
                                    entries.update(|list| {
                                        remove_entry(list, key);
                                    });
                                    // The tray mirrors the open session's draft; keep the store in step.
                                    let open = ctx.state.with_untracked(|s| s.open.clone());
                                    ctx.state.update(|s| {
                                        if let Some(id) = &removed {
                                            s.drafts.remove_attachment(open.as_ref(), id);
                                        }
                                        s.drafts.draft_mut(open.as_ref()).remove_tray_entry(key);
                                    });
                                }
                            >
                                "Remove"
                            </button>
                        </div>
                    }
                }
            />
        </div>
    }
}

/// Paste handler for the composer: clipboard files become attachments. Text pastes pass through untouched.
pub fn paste_handler(ctx: Ctx, entries: RwSignal<Vec<Entry>>) -> impl Fn(ClipboardEvent) + Clone + 'static {
    move |ev: ClipboardEvent| {
        let Some(list) = ev.clipboard_data().and_then(|dt| dt.files()) else {
            return;
        };
        if list.length() == 0 {
            return;
        }
        ev.prevent_default();
        let files = (0..list.length()).filter_map(|i| list.get(i));
        add_candidates(ctx, entries, files_from(files));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::AttachmentId;

    fn caps(image_prompts: bool) -> AgentCapabilities {
        AgentCapabilities { image_prompts, ..AgentCapabilities::default() }
    }

    fn cand(name: &str, mime: &str, size: u64) -> Candidate {
        Candidate { name: name.into(), mime: mime.into(), size }
    }

    fn limits() -> AttachmentSettings {
        AttachmentSettings::default()
    }

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn classify_by_mime_and_extension() {
        assert_eq!(classify("a.png", "image/png"), Some(AttachmentKind::Image));
        assert_eq!(classify("a.webp", ""), Some(AttachmentKind::Image));
        assert_eq!(classify("notes.md", ""), Some(AttachmentKind::Text));
        assert_eq!(classify("data.bin", "application/octet-stream"), None);
        assert_eq!(classify("movie.mp4", "video/mp4"), None);
        assert_eq!(classify("noext", ""), None);
    }

    #[test]
    fn format_size_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_size(10 * MIB), "10.0 MiB");
    }

    #[test]
    fn verdict_table() {
        let l = limits();
        let no = caps(false);
        let yes = caps(true);
        let cases: Vec<(Candidate, AgentCapabilities, Vec<AttachmentMeta>, bool)> = vec![
            (cand("a.png", "image/png", 1), yes, vec![], true),
            (cand("a.png", "image/png", 1), no, vec![], false),
            (cand("a.png", "image/png", 11 * MIB), yes, vec![], false),
            (cand("a.txt", "text/plain", 300 * 1024), yes, vec![], false),
            (cand("a.exe", "application/x-msdownload", 1), yes, vec![], false),
        ];
        for (file, caps, current, accepted) in cases {
            let verdict = plan_attachments(std::slice::from_ref(&file), &current, &caps, &l);
            assert_eq!(matches!(verdict[0], Verdict::Accept(_)), accepted, "{}", file.name);
        }
    }

    #[test]
    fn refusal_texts_name_the_limit() {
        let v = plan_attachments(&[cand("big.png", "image/png", 11 * MIB)], &[], &caps(true), &limits());
        assert_eq!(v[0], Verdict::Refuse("big.png is larger than the 10.0 MiB limit.".into()));
        let v = plan_attachments(&[cand("a.png", "image/png", 1)], &[], &caps(false), &limits());
        assert_eq!(v[0], Verdict::Refuse("This agent does not accept images.".into()));
    }

    #[test]
    fn too_many_and_too_large_in_total() {
        let l = limits();
        let eight: Vec<AttachmentMeta> = (0..8)
            .map(|i| AttachmentMeta {
                id: AttachmentId::new(format!("x{i}")),
                name: format!("f{i}.txt"),
                mime: "text/plain".into(),
                kind: AttachmentKind::Text,
                size: 1,
            })
            .collect();
        let v = plan_attachments(&[cand("nine.txt", "text/plain", 1)], &eight, &caps(true), &l);
        assert!(matches!(&v[0], Verdict::Refuse(m) if m.contains("at most 8")));

        let v = plan_attachments(
            &[
                cand("a.png", "image/png", 10 * MIB),
                cand("b.png", "image/png", 10 * MIB),
                cand("c.png", "image/png", 10 * MIB),
            ],
            &[],
            &caps(true),
            &l,
        );
        assert!(matches!(v[0], Verdict::Accept(_)));
        assert!(matches!(v[1], Verdict::Accept(_)));
        assert!(matches!(&v[2], Verdict::Refuse(m) if m.contains("25.0 MiB")));
    }

    #[test]
    fn broken_check_images_allowed_without_capability_fails() {
        // Broken-implementation check: this table must refuse images when image_prompts is false.
        let v = plan_attachments(&[cand("a.png", "image/png", 1)], &[], &caps(false), &limits());
        assert!(!matches!(v[0], Verdict::Accept(_)));
    }

    #[test]
    fn tray_rows_order_status_and_thumb() {
        let meta = AttachmentMeta {
            id: AttachmentId::new("a1"),
            name: "shot.png".into(),
            mime: "image/png".into(),
            kind: AttachmentKind::Image,
            size: 2048,
        };
        let entries = vec![
            Entry { key: 1, name: "shot.png".into(), size: 2048, status: Status::Done(meta) },
            Entry { key: 2, name: "b.txt".into(), size: 10, status: Status::Uploading },
            Entry { key: 3, name: "c.txt".into(), size: 10, status: Status::Failed("too big".into()) },
        ];
        let rows = tray_rows(&entries);
        assert_eq!(rows.iter().map(|r| r.key).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(rows[0].thumb.as_deref(), Some("/api/v1/attachments/a1"));
        assert_eq!(rows[0].status_label, "Attached");
        assert_eq!(rows[1].status_label, "Uploading…");
        assert_eq!(rows[2].status_label, "too big");
        assert_eq!(rows[2].thumb, None);
    }
}

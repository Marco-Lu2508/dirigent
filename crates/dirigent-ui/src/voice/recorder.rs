//! Browser recorder (P5 PFM4, ADR 0003): `getUserMedia` and `MediaRecorder` through web-sys, WebM/Opus in 250 ms chunks.
//! No JavaScript is authored. The state transitions are the pure ones in `logic`; this file only calls them.
//! Not executed on this host (no browser); it is checked by the wasm32 clippy run only.

use std::cell::RefCell;
use std::rc::Rc;

use dirigent_protocol::routes;
use dirigent_types::TranscriptResult;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, BlobEvent, BlobPropertyBag, DomException, MediaRecorder, MediaRecorderOptions, MediaStream,
    MediaStreamConstraints, MediaStreamTrack,
};

use super::button::insert_transcript;
use super::logic::{FailReason, RecEvent, RecState, is_denial_name, multipart_body, pick_boundary, step};
use crate::api::post_bytes;

/// The recorder of the current dictation, kept alive until the next one replaces it. The closures live here so the
/// browser can call them after `start` returns.
struct Session {
    recorder: MediaRecorder,
    _on_data: Closure<dyn FnMut(BlobEvent)>,
    _on_stop: Closure<dyn FnMut()>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Opens the microphone and starts recording. The caller has already moved the state to `Recording`; a refusal
/// moves it to `Failed(MicDenied)`, any other recorder failure to `Failed(Failed)`.
pub fn start(state: RwSignal<RecState>, csrf: String) {
    spawn_local(async move {
        let stream = match user_media().await {
            Ok(stream) => stream,
            Err(name) => {
                let event = if is_denial_name(&name) { RecEvent::Denied } else { RecEvent::RecorderError };
                fail(state, event);
                return;
            }
        };
        // The user may have pressed stop while the permission dialog was open.
        if state.get_untracked() != RecState::Recording {
            stop_tracks(&stream);
            return;
        }
        let Ok(session) = build_session(&stream, state, csrf) else {
            stop_tracks(&stream);
            fail(state, RecEvent::RecorderError);
            return;
        };
        SESSION.with(|slot| *slot.borrow_mut() = Some(session));
    });
}

/// Stops the recorder; the chunks are then uploaded by the `stop` handler. Without a live recorder the attempt fails.
pub fn stop(state: RwSignal<RecState>) {
    let stopped = SESSION.with(|slot| slot.borrow().as_ref().map(|session| session.recorder.stop().is_ok()));
    if stopped != Some(true) {
        state.set(RecState::Failed(FailReason::Failed));
    }
}

/// Applies a failure event to the state machine; a state that does not accept it is left alone.
fn fail(state: RwSignal<RecState>, event: RecEvent) {
    let current = state.get_untracked();
    if let Some(next) = step(current, event) {
        state.set(next);
    }
}

/// Asks the browser for the microphone. The error is the `DOMException` name, or empty when there is none.
async fn user_media() -> Result<MediaStream, String> {
    let window = web_sys::window().ok_or_else(String::new)?;
    let devices = window.navigator().media_devices().map_err(|err| error_name(&err))?;
    let constraints = MediaStreamConstraints::new();
    constraints.set_audio_bool(true);
    let promise = devices.get_user_media_with_constraints(&constraints).map_err(|err| error_name(&err))?;
    let value = JsFuture::from(promise).await.map_err(|err| error_name(&err))?;
    value.dyn_into::<MediaStream>().map_err(|_| String::new())
}

/// The `name` of a `DOMException`, or empty for any other value.
fn error_name(err: &JsValue) -> String {
    err.dyn_ref::<DomException>().map_or_default(DomException::name)
}

/// Builds the recorder with WebM/Opus, wires its chunk and stop handlers and starts it with 250 ms slices.
fn build_session(stream: &MediaStream, state: RwSignal<RecState>, csrf: String) -> Result<Session, JsValue> {
    let options = MediaRecorderOptions::new();
    options.set_mime_type("audio/webm;codecs=opus");
    let recorder = MediaRecorder::new_with_media_stream_and_media_recorder_options(stream, &options)?;

    let chunks: Rc<RefCell<Vec<Blob>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&chunks);
    let on_data = Closure::<dyn FnMut(BlobEvent)>::new(move |event: BlobEvent| {
        if let Some(blob) = event.data().filter(|blob| blob.size() > 0.0) {
            sink.borrow_mut().push(blob);
        }
    });
    let stop_stream = stream.clone();
    let on_stop = Closure::<dyn FnMut()>::new(move || {
        stop_tracks(&stop_stream);
        let parts = std::mem::take(&mut *chunks.borrow_mut());
        spawn_local(upload(parts, state, csrf.clone()));
    });

    recorder.set_ondataavailable(Some(on_data.as_ref().unchecked_ref()));
    recorder.set_onstop(Some(on_stop.as_ref().unchecked_ref()));
    recorder.start_with_time_slice(250)?;
    Ok(Session { recorder, _on_data: on_data, _on_stop: on_stop })
}

/// Releases the microphone: every track of the stream stops.
fn stop_tracks(stream: &MediaStream) {
    for track in stream.get_tracks().iter() {
        if let Ok(track) = track.dyn_into::<MediaStreamTrack>() {
            track.stop();
        }
    }
}

/// Sends the recording to the transcribe route and inserts the transcript at the caret. A `422` answer means the
/// server cannot take this recording (`Unsupported`); every other failure is `Failed`.
async fn upload(parts: Vec<Blob>, state: RwSignal<RecState>, csrf: String) {
    let array = web_sys::js_sys::Array::new();
    for blob in &parts {
        array.push(blob.as_ref());
    }
    let bag = BlobPropertyBag::new();
    bag.set_type("audio/webm");
    let Ok(blob) = Blob::new_with_blob_sequence_and_options(&JsValue::from(array), &bag) else {
        fail(state, RecEvent::UploadFailed(FailReason::Failed));
        return;
    };
    let Ok(buffer) = JsFuture::from(blob.array_buffer()).await else {
        fail(state, RecEvent::UploadFailed(FailReason::Failed));
        return;
    };
    let audio = web_sys::js_sys::Uint8Array::new(&buffer).to_vec();
    let boundary = pick_boundary(&audio);
    let body = multipart_body(&boundary, &audio);
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let headers = [("Content-Type", content_type.as_str())];
    match post_bytes::<TranscriptResult>(routes::VOICE_TRANSCRIBE, Some(csrf.as_str()), &headers, &body).await
    {
        Ok(transcript) => {
            // The transcript is untrusted: it is inserted as plain text, never as markup.
            insert_transcript(&transcript.text);
            fail(state, RecEvent::Uploaded);
        }
        Err(err) => {
            // Only the stable message key is shown; the server's text is not rendered.
            let reason = if err.status == 422 { FailReason::Unsupported } else { FailReason::Failed };
            fail(state, RecEvent::UploadFailed(reason));
        }
    }
}

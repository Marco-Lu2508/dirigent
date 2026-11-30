//! Command router: maps each request envelope to the handler that answers it.
//!
//! Handlers return `Ok(data)` or `Err(fields)`. The fields of an error are merged
//! into the error response, so `errorInfo` can be sent next to `error`.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::conn::ConnState;
use crate::state::Shared;
use crate::{heartbeat, lifecycle, queries, turns};

/// Result of a handler: data for the response, or response fields for an error.
pub type Reply = Result<Value, Value>;

/// Builds a plain error reply with a message.
pub fn err(message: &str) -> Value {
    json!({ "error": message })
}

/// Builds a success response for an envelope id. `Null` data is omitted,
/// as Prime omits `data` for commands that answer with nothing.
pub fn ok_response(id: &Value, command: &str, data: Value) -> Value {
    let mut frame = json!({"type": "response", "id": id, "command": command, "success": true});
    if !data.is_null() {
        frame["data"] = data;
    }
    frame
}

/// Builds an error response. `id` is absent for a line that is not an envelope.
pub fn error_frame(id: Option<Value>, command: Option<&str>, message: &str) -> Value {
    let mut frame = json!({"type": "response", "success": false, "error": message});
    if let Some(id) = id {
        frame["id"] = id;
    }
    if let Some(command) = command {
        frame["command"] = json!(command);
    }
    frame
}

/// Answers one command envelope and returns the frames to write, in order.
pub async fn dispatch(shared: &Arc<Shared>, conn: &mut ConnState, id: &Value, command: &Value) -> Vec<Value> {
    let ty = command.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    if ty == "list_saved_sessions" {
        return lifecycle::list_saved(shared, id, command);
    }
    let reply = match ty.as_str() {
        "list" => lifecycle::list(shared, command),
        "create" => lifecycle::create(shared, command),
        "attach" => lifecycle::attach(shared, conn, command),
        "detach" => lifecycle::detach(conn, command),
        "kill" => lifecycle::kill(shared, command),
        "roster_subscribe" => lifecycle::roster_subscribe(shared, conn),
        "roster_unsubscribe" => {
            conn.roster = false;
            Ok(json!({}))
        }
        "prompt" => turns::prompt(shared, command),
        "steer" => turns::steer(shared, command),
        "abort" => turns::abort(shared, command),
        "get_queue" => Ok(json!({"steering": [], "followUp": []})),
        "get_available_models" => Ok(json!({"models": []})),
        "get_rlm_max_depth_status" => Ok(json!({"maxDepth": 2, "source": "default"})),
        "get_state" => queries::get_state(shared, command),
        "get_messages" => queries::get_messages(shared, command),
        "get_session_stats" => queries::session_stats(shared, command),
        "get_session_header" => queries::session_header(shared, command),
        "get_rlm_children" => queries::rlm_children(shared, command),
        "get_context_tree" => queries::context_tree(shared, command),
        "set_model" => queries::set_model(shared, command),
        "set_thinking_level" => queries::set_thinking(shared, command),
        "compact" => queries::compact(shared, command),
        "cancel_rlm_child" | "delete_rlm_subagent" | "abort_compaction" => {
            queries::session_ack(shared, command)
        }
        "refine" => queries::refine(shared, command),
        "export_jsonl" | "export_html" => queries::export(shared, command, &ty).await,
        "factory_activity" => queries::factory(shared, command),
        "heartbeat_set" => heartbeat::set(shared, command),
        "heartbeat_get" => heartbeat::get(shared, command),
        "heartbeat_update" => heartbeat::update(shared, command),
        "heartbeats_list" => heartbeat::list(shared),
        "heartbeat_manage" => heartbeat::manage(shared, command),
        _ => Err(err(&format!("Unknown daemon command: {ty}"))),
    };
    if ty == "attach" && reply.is_ok() {
        lifecycle::after_attach(shared, &crate::state::str_field(command, "activeSessionId"));
    }
    let frame = match reply {
        Ok(data) => ok_response(id, &ty, data),
        Err(fields) => {
            let mut frame = error_frame(Some(id.clone()), Some(&ty), "");
            if let Some(map) = fields.as_object() {
                for (key, value) in map {
                    frame[key] = value.clone();
                }
            }
            frame
        }
    };
    vec![frame]
}

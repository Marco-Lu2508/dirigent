//! Renders a scripted reply as `OpenAI` chat completion JSON or as a server-sent event stream.

use serde_json::{Value, json};

use crate::script::{Reply, ToolCall};

/// Finish reason for a turn that ends with text.
const STOP: &str = "stop";
/// Finish reason for a turn that ends with tool calls.
const TOOL_CALLS: &str = "tool_calls";

fn finish_reason(reply: &Reply) -> &'static str {
    if reply.tool_calls.is_empty() { STOP } else { TOOL_CALLS }
}

fn wire_tool_call(index: usize, call: &ToolCall) -> Value {
    json!({
        "index": index,
        "id": call.id,
        "type": "function",
        "function": { "name": call.name, "arguments": call.arguments.to_string() },
    })
}

/// The whole reply as one non-streamed `chat.completion` object.
#[must_use]
pub fn completion_json(id: &str, model: &str, reply: &Reply) -> Value {
    let mut message = json!({ "role": "assistant", "content": reply.content });
    if !reply.tool_calls.is_empty() {
        let calls: Vec<Value> =
            reply.tool_calls.iter().enumerate().map(|(i, c)| wire_tool_call(i, c)).collect();
        message["tool_calls"] = Value::Array(calls);
    }
    json!({
        "id": id,
        "object": "chat.completion",
        "created": 0,
        "model": model,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish_reason(reply),
        }],
        "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 },
    })
}

fn sse_event(payload: &Value) -> String {
    format!("data: {payload}\n\n")
}

fn sse_chunk(id: &str, model: &str, delta: &Value, finish: Option<&str>) -> Value {
    json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": 0,
        "model": model,
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }],
    })
}

/// The whole reply as a server-sent event stream: a role delta, one delta per text piece, one
/// delta per tool call, a final chunk with the finish reason, and the `[DONE]` sentinel.
#[must_use]
pub fn sse_body(id: &str, model: &str, reply: &Reply) -> String {
    let mut out = String::new();
    out.push_str(&sse_event(&sse_chunk(id, model, &json!({ "role": "assistant", "content": "" }), None)));
    for piece in reply.stream_pieces() {
        out.push_str(&sse_event(&sse_chunk(id, model, &json!({ "content": piece }), None)));
    }
    for (index, call) in reply.tool_calls.iter().enumerate() {
        let delta = json!({ "tool_calls": [wire_tool_call(index, call)] });
        out.push_str(&sse_event(&sse_chunk(id, model, &delta, None)));
    }
    out.push_str(&sse_event(&sse_chunk(id, model, &json!({}), Some(finish_reason(reply)))));
    out.push_str("data: [DONE]\n\n");
    out
}

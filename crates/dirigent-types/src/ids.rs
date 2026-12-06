//! Typed identifiers. They are opaque strings on the wire; the server generates them.

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Wraps any string-like value.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// The identifier as a string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

id_type!(AgentId, "Identifier of a configured agent, for example `claude-code`.");
id_type!(SessionId, "Identifier of a Dirigent session.");
id_type!(MessageId, "Identifier of a user or agent message inside a transcript.");
id_type!(ToolCallId, "Identifier of a tool call, as reported by the agent.");
id_type!(PermissionRequestId, "Identifier of a pending permission request.");
id_type!(QuestionId, "Identifier of a question the agent asked the user (an elicitation).");
id_type!(CompactionId, "Identifier of one context compaction inside a transcript.");
id_type!(ProjectId, "Identifier of a project: a registered folder that groups sessions.");
id_type!(QueueItemId, "Identifier of a message waiting in a session's queue.");
id_type!(AttachmentId, "Identifier of an uploaded attachment.");
id_type!(ScriptId, "Identifier of a saved project script.");
id_type!(ScriptRunId, "Identifier of one run of a project script.");
id_type!(QuickMessageId, "Identifier of a saved quick message.");
id_type!(ShareId, "Identifier of a share link of a session.");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_serialize_as_plain_strings() {
        let id = SessionId::new("s-1");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"s-1\"");
        let back: SessionId = serde_json::from_str("\"s-1\"").unwrap();
        assert_eq!(back, id);
        assert_eq!(back.to_string(), "s-1");
    }
}

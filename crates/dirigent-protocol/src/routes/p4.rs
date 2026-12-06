//! Routes of the P4 services that are not browser routes: canvas boards, agent capabilities, MCP servers and skill packs.
//! Bodies and responses are in [`crate::api`] where a type is named there, otherwise in `dirigent_types`. Every route
//! is `POST` with a JSON body and the CSRF header, except the `GET` and `DELETE` routes named in each doc comment.

/// Canvas boards: `GET` lists them, `POST` creates one. Body of `POST`: [`crate::api::CreateBoardRequest`].
/// Response: [`crate::api::BoardsResponse`] for `GET`, [`crate::api::CreateBoardResponse`] for `POST`.
pub const CANVAS_BOARDS: &str = "/api/v1/canvas/boards";
/// Items of a board: `GET` lists them ([`crate::api::ItemsResponse`]), `POST` adds one (body
/// [`crate::api::AddItemRequest`], response [`dirigent_types::CanvasItem`]).
pub const CANVAS_ITEMS: &str = "/api/v1/canvas/boards/{id}/items";
/// One item of a board: `PATCH` moves it (body [`crate::api::MoveItemRequest`]), `DELETE` removes it (no body).
/// Response: 204.
pub const CANVAS_ITEM: &str = "/api/v1/canvas/boards/{id}/items/{item}";
/// Installed capabilities of an agent. `GET`; the `kinds` query filters them. Response: [`crate::api::CapabilitiesResponse`].
pub const CAPABILITIES_LIST: &str = "/api/v1/capabilities/{agent}";
/// Force a fresh probe of an agent's capabilities. `POST`, body empty object. Response: [`crate::api::CapabilitiesResponse`].
pub const CAPABILITIES_REFRESH: &str = "/api/v1/capabilities/{agent}/refresh";
/// MCP servers: `POST` adds one, body [`dirigent_types::McpServer`]; the response is the preview
/// `{ argv, cwd, env_keys, transport }` and the entry stays pending until confirmed.
pub const MCP_SERVERS: &str = "/api/v1/mcp/servers";
/// Remove an MCP server. `DELETE`, no body. Response: 204.
pub const MCP_SERVER: &str = "/api/v1/mcp/servers/{id}";
/// Confirm a pending MCP server. `POST`, body empty object. Response: [`crate::api::Ack`].
pub const MCP_CONFIRM: &str = "/api/v1/mcp/servers/{id}/confirm";
/// Skill packs: `GET` lists them; `POST` installs one from a local directory, body [`dirigent_types::SkillPackManifest`].
pub const SKILLS_PACKS: &str = "/api/v1/skills/packs";
/// Remove a skill pack. `DELETE`, no body. Response: 204.
pub const SKILLS_PACK: &str = "/api/v1/skills/packs/{id}";
/// Adopt skill files already on disk into the index without moving them. `POST`. Response: [`crate::api::Ack`].
pub const SKILLS_ADOPT: &str = "/api/v1/skills/adopt";
/// Write a tar backup of an installed skill pack. `POST`, body empty object. Response: [`crate::api::Ack`].
pub const SKILLS_PACK_BACKUP: &str = "/api/v1/skills/packs/{id}/backup";

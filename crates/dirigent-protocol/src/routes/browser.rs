//! Routes of the browser service (P4). Bodies and responses are in [`crate::api::browser`]. Every route is `POST` with
//! a JSON body and the CSRF header; the browser's own routes take the paired session cookie as well (P4 decision D9).
//! The `{tab}` template is a [`dirigent_types::TabId`].

/// Open a tab for the caller's session. Body: [`crate::api::OpenTabRequest`]. Response: [`crate::api::OpenTabResponse`].
pub const BROWSER_TABS: &str = "/api/v1/browser/tabs";
/// Run one action in a tab. Body: [`dirigent_types::BrowserAction`]. Response: [`dirigent_types::ActionResult`].
pub const BROWSER_TAB_ACTION: &str = "/api/v1/browser/tabs/{tab}/action";
/// Close a tab. Body: empty object. Response: [`crate::api::Ack`].
pub const BROWSER_TAB_CLOSE: &str = "/api/v1/browser/tabs/{tab}/close";
/// Take over or hand back a session's browser. Body: [`crate::api::TakeoverRequest`]. Response: [`crate::api::Ack`].
pub const BROWSER_TAKEOVER: &str = "/api/v1/browser/takeover";
/// Add an annotation to a tab. Body: [`crate::api::AnnotateRequest`]. Response: [`dirigent_types::Annotation`].
pub const BROWSER_ANNOTATE: &str = "/api/v1/browser/tabs/{tab}/annotations";
/// Share a tab's page with the agent. Body: empty object. Response: [`dirigent_types::PageShare`].
pub const BROWSER_SHARE: &str = "/api/v1/browser/tabs/{tab}/share";

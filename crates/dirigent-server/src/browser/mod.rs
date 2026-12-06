//! HTTP layer of the browser service (P4 PB6): the routes, the session guard and the per-feature modules. `stream`,
//! `annotations` and `share` are empty until PB7, PB9 and PB10 fill them; `routes` merges their routers.

pub mod annotations;
pub mod guard;
pub mod routes;
pub mod share;
pub mod stream;

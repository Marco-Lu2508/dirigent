//! One test per row of the mapping tables in `docs/plans/P1-prime-mapping.md` (sections 2 and 2.4), plus the
//! catch-up rules. Each module covers one part of the table.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::assert_is_empty)]

#[path = "map_rows/attach.rs"]
mod attach;
#[path = "map_rows/common.rs"]
mod common;
#[path = "map_rows/extras.rs"]
mod extras;
#[path = "map_rows/live.rs"]
mod live;
#[path = "map_rows/tools.rs"]
mod tools;

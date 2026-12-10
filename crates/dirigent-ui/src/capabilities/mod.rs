//! The capabilities page (P4 PB16): what each agent has installed, read from the agent's own listing command.
//! [`model`], [`mcp_logic`] and [`skills_logic`] are pure and tested natively; [`page`], [`table`], [`mcp_section`]
//! and [`skills_section`] are the components.

mod mcp_logic;
mod mcp_section;
mod model;
mod page;
mod skills_logic;
mod skills_section;
mod table;

pub use page::CapabilitiesPanel;

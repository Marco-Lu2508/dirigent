//! The capabilities page (P4 PB16): what each agent has installed, read from the agent's own listing command.
//! [`model`] is pure and tested natively; [`page`] and [`table`] are the components.

mod model;
mod page;
mod table;

pub use page::CapabilitiesPanel;

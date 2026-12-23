//! Networked sessions: one machine hosts and simulates, and the entities it marks
//! [`Replicated`](replicated::Replicated) are kept equal on every machine that joins.
//!
//! Add [`NetPlugin`](plugin::NetPlugin), register the component types to carry with
//! [`ReplicateApp`](plugin::ReplicateApp), and mark entities
//! [`Replicated`](replicated::Replicated). A session starts when a
//! [`Transport`](transport::Transport) is handed to [`Session`](session::Session); this crate
//! brings an in-memory one, and `concerto-net-renet` one over UDP.

mod codec;
mod interpolation;
/// A [`Transport`](transport::Transport) between `App`s in one process, with no socket: for
/// tests, and for a host and its joiners that share a program.
pub mod memory;
/// [`NetPlugin`](plugin::NetPlugin), its system sets, and the registration of replicated types.
pub mod plugin;
mod receive;
/// The components that say what is replicated, who owns it and who is connected.
pub mod replicated;
mod send;
/// The [`Session`](session::Session) resource, its states, and how a session ends.
pub mod session;
mod state;
/// The [`Transport`](transport::Transport) trait a session sends and receives through.
pub mod transport;
mod types;
mod wire;

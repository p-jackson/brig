//! The board: the web page the Operator reads and approves on.

mod connections;
mod page;
mod server;
mod session;
mod sign_in;
mod status;

pub use server::Board;

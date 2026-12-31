//! The board: the web page the Operator reads and approves on.

mod address;
mod all_tasks;
mod attachments;
mod connections;
mod counts;
mod history;
mod in_progress;
mod page;
mod panel;
mod server;
mod session;
mod sign_in;
mod standing;
mod status;
mod tree;

pub use server::Board;

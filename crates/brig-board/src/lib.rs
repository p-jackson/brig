//! The board: the web page the Operator reads and approves on.

#![recursion_limit = "256"]

mod address;
mod all_tasks;
mod attachments;
mod changes;
mod connections;
mod counts;
mod covered;
mod decisions;
mod history;
mod in_progress;
mod page;
mod panel;
mod results;
mod seal;
mod server;
mod session;
mod sign_in;
mod standing;
mod status;
mod tree;
mod verdict;

pub use server::Board;

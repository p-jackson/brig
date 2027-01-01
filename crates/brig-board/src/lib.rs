//! The board: the web page the Operator reads and approves on.

#![recursion_limit = "256"]

mod adding;
mod address;
mod all_tasks;
mod attachments;
mod changes;
mod connections;
mod counts;
mod covered;
mod decisions;
mod follow_ups;
mod history;
mod in_progress;
mod leftovers;
mod links;
mod page;
mod panel;
mod refusals;
mod release;
mod results;
mod seal;
mod server;
mod session;
mod sign_in;
mod standing;
mod status;
mod stuck;
mod tree;
mod troubles;
mod usage;
mod verdict;
mod workers;

pub use server::Board;

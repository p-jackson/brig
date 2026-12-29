//! Everything pure that decides: domain types, the checked conversion from wire messages, and validators. No I/O.

mod worker_token;

use brig_proto as _;

pub use worker_token::{TokenHash, WorkerToken};

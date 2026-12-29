//! The Brig wire contract for the tonic probe: prost messages plus tonic
//! clients and servers for `brig.worker.v1`, `brig.host.v1` and the
//! probe-only `probe.v1`.
pub mod strict;

include!(concat!(env!("OUT_DIR"), "/_brig.rs"));

#[cfg(test)]
mod canon_tests;

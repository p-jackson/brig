/// The version of Brig this build is.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The commit this build was made from, or `unknown-commit` when it was built outside a git repository.
pub const COMMIT: &str = env!("BRIG_COMMIT");

/// The version and the commit as one text, for a person.
pub const VERSION_AND_COMMIT: &str =
    concat!(env!("CARGO_PKG_VERSION"), " (", env!("BRIG_COMMIT"), ")");

/// What the Coordinator says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The version of Brig the Coordinator was built from.
    pub version: &'static str,
    /// The commit the Coordinator was built from.
    pub commit: &'static str,
    /// The protocol version the Coordinator speaks.
    pub protocol_version: u32,
}

/// Says which Coordinator is running and how it is.
#[must_use]
pub fn status() -> Status {
    Status {
        version: VERSION,
        commit: COMMIT,
        protocol_version: brig_proto::PROTOCOL_VERSION,
    }
}

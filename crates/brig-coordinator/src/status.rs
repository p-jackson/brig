use std::time::Duration;

use crate::AlertCommandStanding;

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
    /// How long the Coordinator has been up.
    pub uptime: Duration,
    /// How the Alert command last did.
    pub alert_command: AlertCommandStanding,
}

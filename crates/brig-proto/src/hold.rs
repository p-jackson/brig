use std::time::Duration;

/// The longest a Worker can ask for its `Wait` to be held.
pub const LONGEST_HOLD: Duration = Duration::from_mins(9);

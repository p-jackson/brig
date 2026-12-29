use crate::words::words;

/// A step in a Worker's progress through a claimed Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Working out what to do. Every Claim starts here.
    Plan,
}

words!(Stage { Plan = "plan" });

impl Stage {
    /// The Moves the Coordinator accepts from here.
    #[must_use]
    pub const fn accepted_next(self) -> &'static [Move] {
        match self {
            Self::Plan => &[Move::Plan],
        }
    }
}

/// A Worker's statement that a Stage has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// The plan is written.
    Plan,
}

impl From<Move> for brig_proto::worker::Move {
    fn from(value: Move) -> Self {
        match value {
            Move::Plan => Self::Plan,
        }
    }
}

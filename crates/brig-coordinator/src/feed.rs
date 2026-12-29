use std::future::pending;

use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

const KEPT_FOR_A_SLOW_READER: usize = 64;

/// Something the Coordinator shows that is no longer what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    /// What the Coordinator says about itself.
    Status,
    /// Which board sessions there are: every one has ended.
    BoardSessions,
    /// Which Workers are silent.
    Silence,
}

/// The feed of updates from the moment it was asked for.
#[derive(Debug)]
pub struct Updates(broadcast::Receiver<Update>);

impl Updates {
    /// Waits for the next update. None tells a reader that was too slow that it missed some, and
    /// they may have been of any kind.
    pub async fn next(&mut self) -> Option<Update> {
        match self.0.recv().await {
            Ok(update) => Some(update),
            Err(RecvError::Lagged(_)) => None,
            Err(RecvError::Closed) => pending().await,
        }
    }
}

pub struct Feed(broadcast::Sender<Update>);

impl Feed {
    pub fn new() -> Self {
        Self(broadcast::channel(KEPT_FOR_A_SLOW_READER).0)
    }

    pub fn follow(&self) -> Updates {
        Updates(self.0.subscribe())
    }

    pub fn tell(&self, update: Update) {
        let _ = self.0.send(update);
    }
}

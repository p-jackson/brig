use std::error::Error;

use brig_domain::TaskId;

use crate::git::{GitError, RegisteredCheckout};
use crate::{Coordinator, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum TidyUpError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<sqlx::Error> for TidyUpError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

impl Coordinator {
    pub(crate) async fn tidy_up(&self, task: Option<TaskId>) {
        let untidied = match self.store.untidied(task).await {
            Ok(untidied) => untidied,
            Err(error) => {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not find what ended Tasks left behind");
                return;
            }
        };
        for left in untidied {
            let checkout = RegisteredCheckout::at(&self.clock, &left.checkout);
            let forget_but = async |kept| checkout.forget(left.task, &kept).await;
            let tidied = self.store.tidy(&left, self.clock.now(), forget_but).await;
            let tidied = match tidied {
                Ok(()) => checkout.collect_garbage().await.map_err(Into::into),
                Err(error) => Err(error),
            };
            if let Err(error) = tidied {
                let (task, checkout) = (left.task, left.checkout.display());
                let error: &dyn Error = &error;
                tracing::warn!(%task, %checkout, error, "could not tidy up after a Task");
            }
        }
    }
}

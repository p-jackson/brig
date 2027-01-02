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
    pub(crate) async fn tidy_up_after_the_last_run(&self) {
        match self.store.checkouts().await {
            Ok(checkouts) => {
                for path in checkouts {
                    let checkout = RegisteredCheckout::at(&self.clock, &path);
                    if let Err(error) = checkout.finish_what_was_cut_short().await {
                        let checkout = path.display();
                        tracing::warn!(%checkout, %error, "could not finish what was cut short in a checkout");
                    }
                }
            }
            Err(error) => {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not find the registered checkouts");
            }
        }
        self.tidy_up_refs(None).await;
        self.finish_worktrees_that_were_cut_short().await;
        self.tidy_up_worktrees(None).await;
        self.packs_to_tidy.notify_one();
    }

    pub(crate) async fn tidy_up(&self, task: Option<TaskId>) {
        self.tidy_up_refs(task).await;
        self.worktrees_to_tidy.notify_one();
    }

    pub(crate) async fn tidy_up_refs(&self, task: Option<TaskId>) {
        let untidied = match self.store.untidied(task).await {
            Ok(untidied) => untidied,
            Err(error) => {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not find what Tasks left behind");
                return;
            }
        };
        for left in untidied {
            let checkout = RegisteredCheckout::at(&self.clock, &left.checkout);
            let forget_but = async |kept| checkout.forget(left.task, &kept).await;
            let tidied = self.store.tidy(&left, self.clock.now(), forget_but).await;
            if let Err(error) = tidied {
                let (task, checkout) = (left.task, left.checkout.display());
                let error: &dyn Error = &error;
                tracing::warn!(%task, %checkout, error, "could not tidy up after a Task");
            }
        }
    }
}

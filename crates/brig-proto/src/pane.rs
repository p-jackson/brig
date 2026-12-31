use prost::Message;
use tonic::{Code, Status};

use crate::decode_strict;
use crate::host::PaneTaken;

impl PaneTaken {
    /// The status that carries this as its detail, with a message of the caller's own.
    #[must_use]
    pub fn status_saying(&self, message: impl Into<String>) -> Status {
        let detail = self.encode_to_vec().into();
        Status::with_details(Code::FailedPrecondition, message, detail)
    }

    /// Reads the detail of an error status. None when it carries no `PaneTaken`.
    #[must_use]
    pub fn from_status(status: &Status) -> Option<Self> {
        decode_strict(status.details())
            .ok()
            .filter(|taken: &Self| !taken.worker.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::RefusalReason;

    #[test]
    fn a_taken_pane_is_told_from_every_other_refusal() {
        let worker = "ada".to_owned();
        let taken = PaneTaken { worker };
        let status = taken.status_saying("it is taken");
        assert_eq!(status.code(), Code::FailedPrecondition);
        assert_eq!(PaneTaken::from_status(&status), Some(taken));
        let refusals = (1..).map_while(|number| RefusalReason::try_from(number).ok());
        let others = refusals.map(RefusalReason::status);
        for other in others.chain([Status::failed_precondition("unfinished")]) {
            assert_eq!(PaneTaken::from_status(&other), None, "{other:?}");
        }
    }
}

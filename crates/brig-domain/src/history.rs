use brig_proto::host::GetHistoryRequest;
use jiff::Timestamp;

use crate::{Malformed, TaskId};

/// Which part of the record of host-side changes to read. The default is all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /// Leaves out what was changed before this time.
    pub since: Option<Timestamp>,
    /// Leaves out what was not a change to this Task.
    pub task: Option<TaskId>,
}

impl TryFrom<GetHistoryRequest> for HistoryFilter {
    type Error = Malformed;

    fn try_from(request: GetHistoryRequest) -> Result<Self, Malformed> {
        let since = request
            .since_ms
            .map(Timestamp::from_millisecond)
            .transpose()
            .map_err(|_| Malformed::Time { field: "since_ms" })?;
        Ok(Self {
            since,
            task: request.task_id.map(TaskId),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(since_ms: Option<i64>) -> Result<HistoryFilter, Malformed> {
        HistoryFilter::try_from(GetHistoryRequest {
            since_ms,
            task_id: Some(7),
        })
    }

    #[test]
    fn the_time_may_be_left_out_and_must_be_one_there_is() {
        let task = Some(TaskId(7));
        for (since_ms, since) in [
            (None, None),
            (Some(1_500), Some(Timestamp::constant(1, 500_000_000))),
        ] {
            assert_eq!(filter(since_ms), Ok(HistoryFilter { since, task }));
        }
        let refused = Err(Malformed::Time { field: "since_ms" });
        assert_eq!(filter(Some(i64::MAX)), refused);
    }
}

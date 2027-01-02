use std::fmt;
use std::str::FromStr;

use brig_proto::host::{
    ConfirmWorkerRequest, HoldPaneRequest, RegisterWorkerRequest, RemoveWorkerRequest,
    WaitForUncheckedBaseRequest,
};

use crate::name::{NotAName, checked_name};
use crate::repository::kits;
use crate::words::words;
use crate::{CommitId, Malformed, RepositoryName, TaskId};

pub const LONGEST_VERSION: usize = 48;
pub const KIT_HASH_DIGITS: usize = 64;

/// The name of a Worker's Sandbox.
#[must_use]
pub fn sandbox_name(worker: &str) -> String {
    format!("brig-{worker}")
}

/// The name of a Worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerName(String);

impl WorkerName {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name a Worker gets when nobody chose one. None when its Repository's name is too long to
    /// be followed by the number.
    #[must_use]
    pub fn by_number(repository: Option<&RepositoryName>, number: u32) -> Option<Self> {
        let first = repository.map_or("research", RepositoryName::as_str);
        format!("{first}-{number}").parse().ok()
    }

    fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for WorkerName {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        checked_name(text).map(Self)
    }
}

impl fmt::Display for WorkerName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<ConfirmWorkerRequest> for WorkerName {
    type Error = Malformed;

    fn try_from(request: ConfirmWorkerRequest) -> Result<Self, Malformed> {
        Self::from_field("name", &request.name)
    }
}

/// Which Worker to remove, and how firmly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRemoval {
    /// The Worker's name.
    pub name: WorkerName,
    /// Whether to remove it also when it holds a Task.
    pub is_forced: bool,
    /// Its id, when a Worker of that name with another id is not the one.
    pub id: Option<i64>,
}

impl TryFrom<RemoveWorkerRequest> for WorkerRemoval {
    type Error = Malformed;

    fn try_from(request: RemoveWorkerRequest) -> Result<Self, Malformed> {
        Ok(Self {
            name: WorkerName::from_field("name", &request.name)?,
            is_forced: request.is_forced,
            id: request.id,
        })
    }
}

/// What there is for a Worker to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkStanding {
    /// It holds no Task, and there is none it may claim.
    NothingToDo,
    /// It holds no Task, and there is one it may claim.
    TaskClaimable,
    /// It holds a Task.
    HoldingTask,
    /// It is removed.
    Removed,
}

words!(host WorkStanding {
    NothingToDo = "nothing_to_do",
    TaskClaimable = "task_claimable",
    HoldingTask = "holding_task",
    Removed = "removed",
});

/// Which Worker's pane to hold, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneHold {
    /// The Worker's name.
    pub name: WorkerName,
    /// What the holder knows. It is answered once this is no longer so.
    pub known: Option<WorkStanding>,
    /// The Task the holder knows the Worker holds. With none, any Task is the same to it.
    pub known_task: Option<TaskId>,
    /// Whether the holder runs a Session for each Task.
    pub is_looping: bool,
}

impl PaneHold {
    /// Whether the holder knows this already, so that there is nothing to answer.
    #[must_use]
    pub fn knows(&self, standing: WorkStanding, task: Option<TaskId>) -> bool {
        let is_another = self
            .known_task
            .zip(task)
            .is_some_and(|(known, task)| known != task);
        self.known == Some(standing) && !is_another
    }
}

/// A wait for a base of a Worker's Task that the Coordinator could not check.
#[derive(Debug)]
pub struct UncheckedBaseWait {
    /// The Worker's name.
    pub name: WorkerName,
    /// The Task and the base that the caller knows of. Another of either ends the wait.
    pub known: Option<(TaskId, CommitId)>,
}

impl UncheckedBaseWait {
    /// Whether the caller knows of this base already, so that there is nothing to answer.
    #[must_use]
    pub fn knows(&self, task: TaskId, base: &CommitId) -> bool {
        let known = self.known.as_ref();
        known.is_some_and(|(known, its_base)| *known == task && its_base == base)
    }
}

impl TryFrom<WaitForUncheckedBaseRequest> for UncheckedBaseWait {
    type Error = Malformed;

    fn try_from(request: WaitForUncheckedBaseRequest) -> Result<Self, Malformed> {
        let base = request.known_base.as_deref();
        let base = base.map(|base| CommitId::from_field("known_base", base));
        Ok(Self {
            name: WorkerName::from_field("name", &request.name)?,
            known: request.known_task_id.map(TaskId).zip(base.transpose()?),
        })
    }
}

impl TryFrom<HoldPaneRequest> for PaneHold {
    type Error = Malformed;

    fn try_from(request: HoldPaneRequest) -> Result<Self, Malformed> {
        let field = "known";
        Ok(Self {
            name: WorkerName::from_field("name", &request.name)?,
            known: request
                .known
                .map(|_| {
                    WorkStanding::from_wire(request.known()).ok_or(Malformed::Unspecified { field })
                })
                .transpose()?,
            known_task: request.known_task_id.map(TaskId),
            is_looping: request.is_looping,
        })
    }
}

/// What the host side says of a Worker it registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorker {
    /// The Worker's name, which no other Worker has. With none, the Coordinator gives it one.
    pub name: Option<WorkerName>,
    /// The Worker's Repository, or none.
    pub repository: Option<RepositoryName>,
    /// The version of the `brig-worker` its Sandbox is made with.
    pub brig_worker_version: String,
    /// The hash of the `brig-worker` kit its Sandbox is made with.
    pub kit_hash: String,
    /// The kits its Sandbox is made with besides those every Worker gets and those of its
    /// Repository. Nothing here reads them.
    pub kits: Vec<String>,
}

impl TryFrom<RegisterWorkerRequest> for NewWorker {
    type Error = Malformed;

    fn try_from(request: RegisterWorkerRequest) -> Result<Self, Malformed> {
        let RegisterWorkerRequest {
            name,
            brig_worker_version,
            kit_hash,
            repository,
            kits: sent_kits,
        } = request;
        let is_version = (1..=LONGEST_VERSION).contains(&brig_worker_version.len())
            && brig_worker_version
                .bytes()
                .all(|byte| byte.is_ascii_graphic());
        if !is_version {
            return Err(Malformed::BrigWorkerVersion);
        }
        let is_hash = kit_hash.len() == KIT_HASH_DIGITS
            && kit_hash
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if !is_hash {
            return Err(Malformed::KitHash);
        }
        Ok(Self {
            name: name
                .map(|name| WorkerName::from_field("name", &name))
                .transpose()?,
            repository: repository
                .map(|name| RepositoryName::from_field("repository", &name))
                .transpose()?,
            brig_worker_version,
            kit_hash,
            kits: kits(sent_kits)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> RegisterWorkerRequest {
        RegisterWorkerRequest {
            name: Some("ada".into()),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "0f".repeat(32),
            repository: Some("web".into()),
            kits: vec!["org/one:1".into()],
        }
    }

    #[test]
    fn a_name_may_be_left_to_the_coordinator() {
        let worker = NewWorker::try_from(request()).unwrap();
        assert_eq!(worker.name.unwrap().as_str(), "ada");
        assert_eq!(worker.repository.unwrap().as_str(), "web");
        assert_eq!(worker.kits, ["org/one:1"]);
        let least = RegisterWorkerRequest {
            name: None,
            repository: None,
            ..request()
        };
        let least = NewWorker::try_from(least).unwrap();
        assert_eq!((least.name, least.repository), (None, None));
    }

    #[test]
    fn a_hold_that_knows_something_says_what() {
        use brig_proto::host;

        let hold = |known| {
            PaneHold::try_from(HoldPaneRequest {
                name: "ada".into(),
                known,
                ..Default::default()
            })
        };
        assert_eq!(hold(None).unwrap().known, None);
        let removed = host::WorkStanding::Removed.into();
        let known = hold(Some(removed)).unwrap().known;
        assert_eq!(known, Some(WorkStanding::Removed));
        for unknown in [0, 99] {
            assert_eq!(hold(Some(unknown)).unwrap_err().field(), "known");
        }
    }

    #[test]
    fn a_holder_that_names_no_task_knows_every_task() {
        use WorkStanding::{HoldingTask, NothingToDo};

        let hold = |known_task| PaneHold {
            name: "ada".parse().unwrap(),
            known: Some(HoldingTask),
            known_task,
            is_looping: false,
        };
        let one = Some(TaskId(1));
        for (known_task, standing, task, is_known) in [
            (None, HoldingTask, one, true),
            (one, HoldingTask, one, true),
            (one, HoldingTask, Some(TaskId(2)), false),
            (one, NothingToDo, None, false),
        ] {
            let known = hold(known_task).knows(standing, task);
            assert_eq!(known, is_known, "{known_task:?} {standing:?} {task:?}");
        }
    }

    #[test]
    fn a_name_given_by_number_is_a_name() {
        let name = |repository: Option<&str>, number| {
            let repository = repository.map(|name| name.parse().unwrap());
            WorkerName::by_number(repository.as_ref(), number).map(|name| name.to_string())
        };
        assert_eq!(name(None, 1).unwrap(), "research-1");
        assert_eq!(name(None, u32::MAX).unwrap(), "research-4294967295");
        assert_eq!(name(Some("web"), 12).unwrap(), "web-12");
        let long = "a".repeat(46);
        assert_eq!(name(Some(&long), 9).unwrap(), format!("{long}-9"));
        assert_eq!(name(Some(&long), 10), None);
    }

    #[test]
    fn a_refusal_names_the_field_that_failed() {
        let refused = |request| NewWorker::try_from(request).unwrap_err();
        let name = Some("Ada".into());
        assert_eq!(
            refused(RegisterWorkerRequest { name, ..request() }).field(),
            "name"
        );
        let repository = Some("Web".into());
        let request_for_web = RegisterWorkerRequest {
            repository,
            ..request()
        };
        assert_eq!(refused(request_for_web).field(), "repository");
        let kits = vec!["org/one:1".into(), String::new()];
        let request_with_kits = RegisterWorkerRequest { kits, ..request() };
        assert_eq!(
            refused(request_with_kits),
            Malformed::Line { field: "kits" }
        );
        for version in ["", "0.1 0", "0.1\n", "é", &"1".repeat(49)] {
            let brig_worker_version = version.into();
            let request = RegisterWorkerRequest {
                brig_worker_version,
                ..request()
            };
            assert_eq!(
                refused(request),
                Malformed::BrigWorkerVersion,
                "{version:?}"
            );
        }
        for hash in [
            "",
            "0f",
            &"0F".repeat(32),
            &"0g".repeat(32),
            &"0f".repeat(33),
        ] {
            let kit_hash = hash.into();
            let request = RegisterWorkerRequest {
                kit_hash,
                ..request()
            };
            assert_eq!(refused(request), Malformed::KitHash, "{hash:?}");
        }
    }
}

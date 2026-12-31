use std::collections::BTreeSet;
use std::fmt::Write;

use brig_coordinator::TaskSummary;
use brig_domain::{TaskId, TaskState};

pub const ALL_TASKS: &str = "/tasks";
pub const PANEL: &str = "panel";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    WaitingForYou,
    InProgress,
    Ready,
    Blocked,
    Complete,
}

impl Filter {
    pub const EVERY: [Self; 6] = [
        Self::All,
        Self::WaitingForYou,
        Self::InProgress,
        Self::Ready,
        Self::Blocked,
        Self::Complete,
    ];

    pub const fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::WaitingForYou => "waiting-for-you",
            Self::InProgress => "in-progress",
            Self::Ready => "ready",
            Self::Blocked => "blocked",
            Self::Complete => "complete",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::WaitingForYou => "Waiting for you",
            Self::InProgress => "In progress",
            Self::Ready => "Ready",
            Self::Blocked => "Blocked",
            Self::Complete => "Complete",
        }
    }

    pub fn admits(self, task: &TaskSummary) -> bool {
        let is_stuck = task.claim.as_ref().is_some_and(|claim| claim.is_stuck);
        match self {
            Self::All => true,
            Self::WaitingForYou => task.state == TaskState::WaitingForReview || is_stuck,
            Self::InProgress => task.state == TaskState::Claimed && !is_stuck,
            Self::Ready => task.state == TaskState::Ready,
            Self::Blocked => task.state == TaskState::Blocked,
            Self::Complete => task.state == TaskState::Complete,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub filter: Filter,
    pub picked: Option<TaskId>,
    pub unfolded: BTreeSet<TaskId>,
}

impl Address {
    pub fn from_query(query: &str) -> Self {
        let mut address = Self::default();
        for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
            let task = || value.parse().ok().map(TaskId);
            match name {
                "filter" => {
                    let mut filters = Filter::EVERY.into_iter();
                    let asked_for = filters.find(|filter| filter.word() == value);
                    address.filter = asked_for.unwrap_or_default();
                }
                "task" => address.picked = task(),
                "unfolded" => address.unfolded.extend(task()),
                _ => {}
            }
        }
        address
    }

    pub fn filtering(&self, filter: Filter) -> String {
        let address = Self {
            filter,
            ..self.clone()
        };
        address.at(&filter_id(filter))
    }

    pub fn picking(&self, task: TaskId) -> String {
        let address = Self {
            picked: Some(task),
            ..self.clone()
        };
        address.at(PANEL)
    }

    pub fn closing(&self, focused: &str) -> String {
        let address = Self {
            picked: None,
            ..self.clone()
        };
        address.at(focused)
    }

    pub fn turning(&self, fold: TaskId) -> String {
        let mut address = self.clone();
        if !address.unfolded.remove(&fold) {
            address.unfolded.insert(fold);
        }
        address.at(&fold_id(fold))
    }

    fn at(&self, fragment: &str) -> String {
        let mut path = ALL_TASKS.to_owned();
        let mut separator = '?';
        let mut add = |name: &str, value: &str| {
            let _ = write!(path, "{separator}{name}={value}");
            separator = '&';
        };
        if self.filter != Filter::All {
            add("filter", self.filter.word());
        }
        if let Some(task) = self.picked {
            add("task", &task.to_string());
        }
        for fold in &self.unfolded {
            add("unfolded", &fold.to_string());
        }
        let _ = write!(path, "#{fragment}");
        path
    }
}

pub fn filter_id(filter: Filter) -> String {
    format!("filter-{}", filter.word())
}

pub fn row_id(task: TaskId) -> String {
    format!("task-{task}")
}

pub fn fold_id(fold: TaskId) -> String {
    format!("fold-{fold}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_changes_one_thing_and_keeps_the_rest() {
        let address = Address::from_query("filter=ready&task=7&unfolded=1&unfolded=3");
        let expected = Address {
            filter: Filter::Ready,
            picked: Some(TaskId(7)),
            unfolded: [TaskId(1), TaskId(3)].into(),
        };
        assert_eq!(address, expected);
        for (link, expected) in [
            (
                address.filtering(Filter::WaitingForYou),
                "/tasks?filter=waiting-for-you&task=7&unfolded=1&unfolded=3#filter-waiting-for-you",
            ),
            (
                address.filtering(Filter::All),
                "/tasks?task=7&unfolded=1&unfolded=3#filter-all",
            ),
            (
                address.picking(TaskId(9)),
                "/tasks?filter=ready&task=9&unfolded=1&unfolded=3#panel",
            ),
            (
                address.closing(&row_id(TaskId(7))),
                "/tasks?filter=ready&unfolded=1&unfolded=3#task-7",
            ),
            (
                address.turning(TaskId(3)),
                "/tasks?filter=ready&task=7&unfolded=1#fold-3",
            ),
            (
                address.turning(TaskId(2)),
                "/tasks?filter=ready&task=7&unfolded=1&unfolded=2&unfolded=3#fold-2",
            ),
        ] {
            assert_eq!(link, expected);
        }
        let closed = Address::default().closing(&row_id(TaskId(1)));
        assert_eq!(closed, "/tasks#task-1");
    }

    #[test]
    fn what_an_address_cannot_mean_is_passed_over() {
        for query in [
            "",
            "filter=cancelled",
            "filter=%3Cb%3E&task=seven",
            "task=&unfolded=x&=&&filter",
            "other=1",
            "task=99999999999999999999",
        ] {
            assert_eq!(Address::from_query(query), Address::default(), "{query}");
        }
    }
}

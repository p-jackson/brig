use std::collections::BTreeSet;
use std::fmt::Write;

use brig_coordinator::TaskSummary;
use brig_domain::{AttachmentId, ClaimId, DecisionKind, ShownClaim, TaskId, TaskState, VerdictId};

pub const IN_PROGRESS: &str = "/in-progress";
pub const ALL_TASKS: &str = "/tasks";
pub const FOLLOW_UPS: &str = "/follow-ups";
pub const REFUSALS: &str = "/refusals";
pub const WORKERS: &str = "workers-heading";
pub const PANEL: &str = "panel";
pub const DECIDED: &str = "decided";
pub const RELEASE: &str = "release";
pub const RELEASED: &str = "released";
pub const ADD: &str = "add";
pub const ADDED: &str = "added";
pub const DEALT_WITH: &str = "dealt-with";
const SHOWN: &str = "shown";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    InProgress,
    AllTasks,
    FollowUps,
    Refusals,
}

impl View {
    pub const EVERY: [Self; 4] = [
        Self::InProgress,
        Self::AllTasks,
        Self::FollowUps,
        Self::Refusals,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::InProgress => IN_PROGRESS,
            Self::AllTasks => ALL_TASKS,
            Self::FollowUps => FOLLOW_UPS,
            Self::Refusals => REFUSALS,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::InProgress => "In progress",
            Self::AllTasks => "All Tasks",
            Self::FollowUps => "Follow-ups",
            Self::Refusals => "Refusals and leftovers",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::InProgress => "view-in-progress",
            Self::AllTasks => "view-all-tasks",
            Self::FollowUps => "view-follow-ups",
            Self::Refusals => "view-refusals",
        }
    }
}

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
        let waits = task.waits_for_operator();
        match self {
            Self::All => true,
            Self::WaitingForYou => waits,
            Self::InProgress => task.state == TaskState::Claimed && !waits,
            Self::Ready => task.state == TaskState::Ready,
            Self::Blocked => task.state == TaskState::Blocked,
            Self::Complete => task.state == TaskState::Complete,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Decide(DecisionKind, VerdictId),
    Decided(VerdictId),
    Release(ShownClaim),
    Released(ClaimId),
}

impl Act {
    fn from_pair(name: &str, value: &str) -> Option<Self> {
        let of = || value.parse().ok();
        match name {
            DECIDED => Some(Self::Decided(VerdictId(of()?))),
            RELEASE => Some(Self::Release(value.parse().ok()?)),
            RELEASED => Some(Self::Released(ClaimId(of()?))),
            _ => Some(Self::Decide(name.parse().ok()?, VerdictId(of()?))),
        }
    }

    fn as_pair(self) -> (&'static str, String) {
        match self {
            Self::Decide(kind, of) => (kind.as_str(), of.to_string()),
            Self::Decided(of) => (DECIDED, of.to_string()),
            Self::Release(of) => (RELEASE, of.to_string()),
            Self::Released(of) => (RELEASED, of.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adding {
    Form(AttachmentId),
    Done(AttachmentId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub view: View,
    pub filter: Filter,
    pub picked: Option<TaskId>,
    pub opened: Option<AttachmentId>,
    pub act: Option<Act>,
    pub adding: Option<Adding>,
    pub shows_dealt_with: bool,
    pub unfolded: BTreeSet<TaskId>,
}

impl Address {
    pub const fn of(view: View) -> Self {
        Self {
            view,
            filter: Filter::All,
            picked: None,
            opened: None,
            act: None,
            adding: None,
            shows_dealt_with: false,
            unfolded: BTreeSet::new(),
        }
    }

    pub fn from_query(view: View, query: &str) -> Self {
        let mut address = Self::of(view);
        for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
            let task = || value.parse().ok().map(TaskId);
            match name {
                "filter" | "unfolded" if view != View::AllTasks => {}
                ADD | ADDED | DEALT_WITH if view != View::FollowUps => {}
                ADD => address.adding = value.parse().ok().map(AttachmentId).map(Adding::Form),
                ADDED => address.adding = value.parse().ok().map(AttachmentId).map(Adding::Done),
                DEALT_WITH => address.shows_dealt_with = value == SHOWN,
                "filter" => {
                    let mut filters = Filter::EVERY.into_iter();
                    let asked_for = filters.find(|filter| filter.word() == value);
                    address.filter = asked_for.unwrap_or_default();
                }
                "task" => address.picked = task(),
                "attachment" => address.opened = value.parse().ok().map(AttachmentId),
                "unfolded" => address.unfolded.extend(task()),
                _ => address.act = Act::from_pair(name, value).or(address.act),
            }
        }
        if address.picked.is_none() {
            address.opened = None;
            address.act = None;
        }
        if let Some(Adding::Form(_)) = address.adding {
            address.act = None;
        }
        address
    }

    pub fn from_link(link: &str) -> Option<Self> {
        let link = link.split('#').next().unwrap_or_default();
        let (path, query) = link.split_once('?').unwrap_or((link, ""));
        let mut views = View::EVERY.into_iter();
        let view = views.find(|view| view.path() == path)?;
        Some(Self::from_query(view, query))
    }

    pub fn doing_nothing(&self) -> String {
        let address = Self {
            act: None,
            ..self.clone()
        };
        address.at(PANEL)
    }

    pub fn at_the_panel(&self) -> String {
        self.at(PANEL)
    }

    pub fn deciding(&self, task: TaskId, kind: DecisionKind, verdict: VerdictId) -> String {
        let address = Self {
            picked: Some(task),
            opened: None,
            act: Some(Act::Decide(kind, verdict)),
            adding: None,
            ..self.clone()
        };
        address.at(&words_id(kind.as_str(), task))
    }

    pub fn releasing(&self, task: TaskId, claim: ShownClaim) -> String {
        let address = Self {
            picked: Some(task),
            opened: None,
            act: Some(Act::Release(claim)),
            adding: None,
            ..self.clone()
        };
        address.at(&words_id(RELEASE, task))
    }

    pub fn released(&self, claim: ClaimId) -> String {
        let address = Self {
            opened: None,
            act: Some(Act::Released(claim)),
            ..self.clone()
        };
        address.at(RELEASED)
    }

    pub fn putting_off(&self, name: &str) -> String {
        let address = Self {
            act: None,
            ..self.clone()
        };
        address.at(&open_id(name))
    }

    pub fn decided(&self, of: VerdictId) -> String {
        let address = Self {
            opened: None,
            act: Some(Act::Decided(of)),
            ..self.clone()
        };
        address.at(DECIDED)
    }

    pub fn adding(&self, follow_up: AttachmentId) -> String {
        let address = Self {
            act: None,
            adding: Some(Adding::Form(follow_up)),
            ..self.clone()
        };
        address.at(&title_id(follow_up))
    }

    pub fn added(&self, follow_up: AttachmentId) -> String {
        let address = Self {
            adding: Some(Adding::Done(follow_up)),
            ..self.clone()
        };
        address.at(ADDED)
    }

    pub fn not_adding(&self, focused: &str) -> String {
        let address = Self {
            adding: None,
            ..self.clone()
        };
        address.at(focused)
    }

    pub fn turning_dealt_with(&self) -> String {
        let address = Self {
            shows_dealt_with: !self.shows_dealt_with,
            ..self.clone()
        };
        address.at(DEALT_WITH)
    }

    pub fn reading(&self, task: TaskId, follow_up: AttachmentId) -> String {
        let address = Self {
            picked: Some(task),
            opened: Some(follow_up),
            act: None,
            ..self.clone()
        };
        address.at(PANEL)
    }

    pub fn listing(&self, filter: Filter, fragment: &str) -> String {
        let address = Self {
            filter,
            picked: self.picked,
            opened: self.opened,
            act: self.act,
            ..Self::of(View::AllTasks)
        };
        address.at(fragment)
    }

    pub fn of_the_workers() -> String {
        Self::of(View::InProgress).at(WORKERS)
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
            opened: None,
            act: None,
            ..self.clone()
        };
        address.at(PANEL)
    }

    pub fn opening(&self, attachment: AttachmentId, focused: &str) -> String {
        let address = Self {
            opened: Some(attachment),
            ..self.clone()
        };
        address.at(focused)
    }

    pub fn leaving(&self, focused: &str) -> String {
        let address = Self {
            opened: None,
            ..self.clone()
        };
        address.at(focused)
    }

    pub fn closing(&self, focused: &str) -> String {
        let address = Self {
            picked: None,
            opened: None,
            act: None,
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
        format!("{}#{fragment}", self.without_a_fragment())
    }

    pub fn without_a_fragment(&self) -> String {
        let mut path = self.view.path().to_owned();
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
        if let Some(attachment) = self.opened {
            add("attachment", &attachment.to_string());
        }
        if let Some(act) = self.act {
            let (name, of) = act.as_pair();
            add(name, &of);
        }
        match self.adding {
            Some(Adding::Form(of)) => add(ADD, &of.to_string()),
            Some(Adding::Done(of)) => add(ADDED, &of.to_string()),
            None => {}
        }
        if self.shows_dealt_with {
            add(DEALT_WITH, SHOWN);
        }
        for fold in &self.unfolded {
            add("unfolded", &fold.to_string());
        }
        path
    }
}

pub fn filter_id(filter: Filter) -> String {
    format!("filter-{}", filter.word())
}

pub fn row_id(task: TaskId) -> String {
    format!("task-{task}")
}

pub fn ticket_id(task: TaskId) -> String {
    format!("ticket-{task}")
}

pub fn pull_request_id(task: TaskId) -> String {
    format!("pull-request-{task}")
}

pub fn attachment_id(attachment: AttachmentId) -> String {
    format!("attachment-{attachment}")
}

pub fn open_id(name: &str) -> String {
    format!("open-{name}")
}

pub fn words_id(name: &str, task: TaskId) -> String {
    format!("{name}-{task}-text")
}

pub fn title_id(follow_up: AttachmentId) -> String {
    format!("{ADD}-{follow_up}-title")
}

pub fn follow_up_id(follow_up: AttachmentId) -> String {
    format!("follow-up-{follow_up}")
}

pub fn card_id(task: TaskId) -> String {
    format!("card-{task}")
}

pub fn project_id(oldest: TaskId) -> String {
    format!("project-{oldest}")
}

pub fn counts_id(oldest: TaskId) -> String {
    format!("counts-{oldest}")
}

pub fn fold_id(fold: TaskId) -> String {
    format!("fold-{fold}")
}

#[cfg(test)]
mod tests {
    use brig_domain::HeldUp;

    use super::*;

    #[test]
    fn a_link_changes_one_thing_and_keeps_the_rest() {
        let address =
            Address::from_query(View::AllTasks, "filter=ready&task=7&unfolded=1&unfolded=3");
        let expected = Address {
            view: View::AllTasks,
            filter: Filter::Ready,
            picked: Some(TaskId(7)),
            opened: None,
            act: None,
            adding: None,
            shows_dealt_with: false,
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
        let closed = Address::of(View::AllTasks).closing(&row_id(TaskId(1)));
        assert_eq!(closed, "/tasks#task-1");
    }

    #[test]
    fn an_opened_attachment_stays_open_until_another_task_is_picked() {
        let address = Address::from_query(View::AllTasks, "task=7&attachment=31&unfolded=1");
        assert_eq!(address.opened, Some(AttachmentId(31)));
        for (link, expected) in [
            (
                address.filtering(Filter::Ready),
                "/tasks?filter=ready&task=7&attachment=31&unfolded=1#filter-ready",
            ),
            (
                address.turning(TaskId(1)),
                "/tasks?task=7&attachment=31#fold-1",
            ),
            (
                address.opening(AttachmentId(32), "next"),
                "/tasks?task=7&attachment=32&unfolded=1#next",
            ),
            (
                address.leaving(&attachment_id(AttachmentId(31))),
                "/tasks?task=7&unfolded=1#attachment-31",
            ),
            (address.picking(TaskId(7)), "/tasks?task=7&unfolded=1#panel"),
            (address.closing("task-7"), "/tasks?unfolded=1#task-7"),
        ] {
            assert_eq!(link, expected);
        }
    }

    #[test]
    fn an_open_decision_names_its_verdict_until_another_task_is_picked() {
        let address = Address::from_query(View::AllTasks, "filter=ready&task=7&unfolded=1");
        let (send_back, verdict) = (DecisionKind::SendBack, VerdictId(12));
        let link = address.deciding(TaskId(7), send_back, verdict);
        let expected = "/tasks?filter=ready&task=7&send-back=12&unfolded=1#send-back-7-text";
        assert_eq!(link, expected);
        let address = Address::from_link(&link).unwrap();
        assert_eq!(address.act, Some(Act::Decide(send_back, verdict)));
        for (link, expected) in [
            (
                address.deciding(TaskId(7), DecisionKind::Reject, VerdictId(13)),
                "/tasks?filter=ready&task=7&reject=13&unfolded=1#reject-7-text",
            ),
            (
                address.opening(AttachmentId(3), PANEL),
                "/tasks?filter=ready&task=7&attachment=3&send-back=12&unfolded=1#panel",
            ),
            (
                address.putting_off(send_back.as_str()),
                "/tasks?filter=ready&task=7&unfolded=1#open-send-back",
            ),
            (
                address.decided(verdict),
                "/tasks?filter=ready&task=7&decided=12&unfolded=1#decided",
            ),
            (
                address.picking(TaskId(8)),
                "/tasks?filter=ready&task=8&unfolded=1#panel",
            ),
            (
                address.closing("task-7"),
                "/tasks?filter=ready&unfolded=1#task-7",
            ),
        ] {
            assert_eq!(link, expected);
        }
        let read = Address::from_link(&address.decided(verdict));
        assert_eq!(read.unwrap().act, Some(Act::Decided(verdict)));
        for elsewhere in [
            "",
            "/sign-in",
            "//brig.example/tasks",
            "http://brig.example",
        ] {
            assert_eq!(Address::from_link(elsewhere), None);
        }
    }

    #[test]
    fn a_release_names_its_claim_and_takes_the_place_of_a_decision() {
        let address = Address::from_query(View::InProgress, "task=7&send-back=12");
        let claim = ShownClaim {
            id: ClaimId(3),
            held_up: HeldUp {
                stuck: Some(12),
                silent_since_ms: Some(900_000),
            },
        };
        let link = address.releasing(TaskId(7), claim);
        assert_eq!(
            link,
            "/in-progress?task=7&release=3.12.900000#release-7-text"
        );
        let address = Address::from_link(&link).unwrap();
        assert_eq!(address.act, Some(Act::Release(claim)));
        let back = address.putting_off(RELEASE);
        assert_eq!(back, "/in-progress?task=7#open-release");
        assert_eq!(address.doing_nothing(), "/in-progress?task=7#panel");
        let done = address.released(ClaimId(3));
        assert_eq!(done, "/in-progress?task=7&released=3#released");
        let address = Address::from_link(&done).unwrap();
        assert_eq!(address.act, Some(Act::Released(ClaimId(3))));
    }

    #[test]
    fn what_a_page_was_drawn_for_reads_as_the_same_address() {
        for (view, query, expected) in [
            (View::InProgress, "", "/in-progress"),
            (
                View::InProgress,
                "task=7&release=3.12.900000",
                "/in-progress?task=7&release=3.12.900000",
            ),
            (
                View::AllTasks,
                "unfolded=3&other=1&task=7&filter=ready&attachment=31&approve=5&unfolded=1",
                "/tasks?filter=ready&task=7&attachment=31&approve=5&unfolded=1&unfolded=3",
            ),
            (
                View::FollowUps,
                "task=7&add=4&title=Mine&dealt-with=shown",
                "/follow-ups?task=7&add=4&dealt-with=shown",
            ),
            (View::Refusals, "task=7", "/refusals?task=7"),
        ] {
            let address = Address::from_query(view, query);
            assert_eq!(address.without_a_fragment(), expected);
            assert_eq!(Address::from_link(expected), Some(address));
        }
    }

    #[test]
    fn what_an_address_cannot_mean_is_passed_over() {
        for query in [
            "",
            "filter=cancelled",
            "filter=%3Cb%3E&task=seven",
            "task=&unfolded=x&=&&filter",
            "other=1",
            "attachment=31",
            "send-back=5",
            "release=5",
            "released=5",
            "task=x&release=-",
            "approve=5",
            "reject=x&decided=&decided=1.5",
            "task=99999999999999999999",
        ] {
            assert_eq!(
                Address::from_query(View::AllTasks, query),
                Address::of(View::AllTasks),
                "{query}"
            );
        }
    }

    #[test]
    fn a_link_stays_in_its_view_and_only_all_tasks_has_filters_and_folds() {
        let query = "filter=ready&task=7&attachment=31&unfolded=1";
        let address = Address::from_query(View::InProgress, query);
        for (link, expected) in [
            (address.picking(TaskId(9)), "/in-progress?task=9#panel"),
            (address.leaving(PANEL), "/in-progress?task=7#panel"),
            (address.closing("task-7"), "/in-progress#task-7"),
            (
                address.opening(AttachmentId(32), "next"),
                "/in-progress?task=7&attachment=32#next",
            ),
            (
                address.listing(Filter::All, &project_id(TaskId(3))),
                "/tasks?task=7&attachment=31#project-3",
            ),
        ] {
            assert_eq!(link, expected);
        }
        let address = Address::from_query(View::AllTasks, query);
        let filter = Filter::WaitingForYou;
        assert_eq!(
            address.listing(filter, &filter_id(filter)),
            "/tasks?filter=waiting-for-you&task=7&attachment=31#filter-waiting-for-you"
        );
    }
}

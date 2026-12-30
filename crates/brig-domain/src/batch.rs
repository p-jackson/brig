use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use brig_proto::host::{self, AddTasksRequest};

use crate::name::{NotAName, checked_name};
use crate::task::check_count;
use crate::{Malformed, NewTask};

const MOST_TASKS_AT_ONCE: usize = 200;

/// What a Task to add is called by the others of its call. Nothing keeps it afterwards.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TaskKey(String);

impl TaskKey {
    pub(crate) fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for TaskKey {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        checked_name(text).map(Self)
    }
}

impl fmt::Display for TaskKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The Tasks of one call, which are added all or not at all.
///
/// Each has a key of its own when there are several. What they depend on among themselves is there,
/// is in the same Project and makes no cycle. No two come from the same Follow-up.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewTasks {
    /// The Tasks: at least one.
    pub tasks: Vec<NewTask>,
}

impl TryFrom<AddTasksRequest> for NewTasks {
    type Error = Malformed;

    fn try_from(request: AddTasksRequest) -> Result<Self, Malformed> {
        let count = request.tasks.len();
        check_count("tasks", 1..=MOST_TASKS_AT_ONCE, count)?;
        let tasks = (1..)
            .zip(request.tasks)
            .map(|(position, sent)| entry(position, sent, count > 1))
            .collect::<Result<Vec<_>, _>>()?;
        check_keys(&tasks)?;
        check_follow_ups(&tasks)?;
        Ok(Self { tasks })
    }
}

fn entry(
    position: usize,
    sent: host::NewTask,
    is_one_of_several: bool,
) -> Result<NewTask, Malformed> {
    let has_key = sent.key.is_some();
    let key: Option<TaskKey> = sent.key.as_deref().and_then(|text| text.parse().ok());
    let task = if is_one_of_several && !has_key {
        Err(Malformed::NoKey)
    } else {
        NewTask::try_from(sent)
    };
    task.map_err(|reason| {
        if key.is_none() && (is_one_of_several || has_key) {
            let reason = reason.into();
            Malformed::InTaskAt { position, reason }
        } else {
            reason.in_task(key.as_ref())
        }
    })
}

fn check_keys(tasks: &[NewTask]) -> Result<(), Malformed> {
    let mut by_key = BTreeMap::new();
    for task in tasks {
        if let Some(key) = &task.key
            && by_key.insert(key, task).is_some()
        {
            return Err(Malformed::KeyTaken.in_task(Some(key)));
        }
    }
    for task in tasks {
        for key in &task.depends_on_keys {
            let problem = match by_key.get(key) {
                None => Malformed::UnknownKey(key.clone()),
                Some(other) if other.project != task.project => {
                    Malformed::KeyInAnotherProject(key.clone())
                }
                Some(_) => continue,
            };
            return Err(problem.in_task(task.key.as_ref()));
        }
    }
    match cycle(by_key) {
        Some(keys) => {
            let first = keys.first().cloned();
            Err(Malformed::DependencyCycle(keys).in_task(first.as_ref()))
        }
        None => Ok(()),
    }
}

fn check_follow_ups(tasks: &[NewTask]) -> Result<(), Malformed> {
    let mut taken = BTreeSet::new();
    for task in tasks {
        if let Some(id) = task.follow_up
            && !taken.insert(id)
        {
            return Err(Malformed::FollowUpTaken(id).in_task(task.key.as_ref()));
        }
    }
    Ok(())
}

fn cycle(mut left: BTreeMap<&TaskKey, &NewTask>) -> Option<Vec<TaskKey>> {
    loop {
        let still_there: BTreeSet<_> = left.keys().copied().collect();
        left.retain(|_, task| {
            task.depends_on_keys
                .iter()
                .any(|key| still_there.contains(key))
        });
        if left.len() == still_there.len() {
            break;
        }
    }
    let mut path = Vec::new();
    let mut key = *left.keys().next()?;
    loop {
        if let Some(start) = path.iter().position(|&passed| passed == key) {
            return Some(path.into_iter().skip(start).cloned().collect());
        }
        path.push(key);
        key = left
            .get(key)?
            .depends_on_keys
            .iter()
            .find(|&next| left.contains_key(next))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaskId;

    fn sent(key: &str, depends_on_keys: &[&str]) -> host::NewTask {
        host::NewTask {
            key: Some(key.into()),
            project: "web".into(),
            kind: host::TaskKind::Report.into(),
            title: "Look into caching".into(),
            description: Some("Which cache?".into()),
            depends_on_keys: depends_on_keys.iter().map(|&key| key.into()).collect(),
            ..Default::default()
        }
    }

    fn convert(tasks: Vec<host::NewTask>) -> Result<Vec<NewTask>, Malformed> {
        NewTasks::try_from(AddTasksRequest { tasks }).map(|tasks| tasks.tasks)
    }

    fn refusal(tasks: Vec<host::NewTask>) -> String {
        convert(tasks).unwrap_err().to_string()
    }

    fn key(text: &str) -> TaskKey {
        text.parse().unwrap()
    }

    #[test]
    fn one_call_adds_1_to_200_tasks() {
        let of = |count| convert((0..count).map(|n| sent(&format!("t{n}"), &[])).collect());
        for count in [1, 200] {
            assert_eq!(of(count).unwrap().len(), count);
        }
        for found in [0, 201] {
            assert_eq!(
                of(found),
                Err(Malformed::Count {
                    field: "tasks",
                    least: 1,
                    most: 200,
                    found,
                })
            );
        }
    }

    #[test]
    fn tasks_depend_on_each_other_in_any_order_and_on_others_beside() {
        let tasks = convert(vec![
            sent("last", &["left", "right", "left"]),
            host::NewTask {
                depends_on: vec![7],
                ..sent("left", &["first"])
            },
            sent("right", &["first"]),
            sent("first", &[]),
        ])
        .unwrap();
        assert_eq!(tasks[0].key, Some(key("last")));
        assert_eq!(tasks[0].depends_on_keys, [key("left"), key("right")].into());
        assert_eq!(tasks[1].depends_on_keys, [key("first")].into());
        assert_eq!(tasks[1].depends_on, [TaskId(7)].into());
    }

    #[test]
    fn a_refusal_names_the_task_by_its_key() {
        let untitled = host::NewTask {
            title: String::new(),
            ..sent("b", &[])
        };
        let malformed = convert(vec![sent("a", &[]), untitled]).unwrap_err();
        assert_eq!(malformed.field(), "title");
        assert_eq!(
            malformed.to_string(),
            "Task `b`: `title` is not a title: a title is one line of 1 to 200 bytes"
        );
    }

    #[test]
    fn a_task_without_a_good_key_is_named_by_its_place() {
        let keyless = |title: &str| host::NewTask {
            key: None,
            title: title.into(),
            ..sent("", &[])
        };
        assert_eq!(
            refusal(vec![sent("a", &[]), keyless("Look")]),
            "entry 2 of the call: `key` is missing: each of several Tasks needs one"
        );
        for tasks in [vec![sent("a b", &[])], vec![sent("7", &[]), sent("b", &[])]] {
            assert_eq!(
                refusal(tasks),
                format!("entry 1 of the call: `key` is not a name: {NotAName}")
            );
        }
        assert!(convert(vec![keyless("Look")]).is_ok());
        assert_eq!(convert(vec![keyless("")]), Err(Malformed::Title));
    }

    #[test]
    fn a_key_is_one_tasks_alone() {
        assert_eq!(
            refusal(vec![sent("a", &[]), sent("b", &[]), sent("a", &[])]),
            "Task `a`: `key` is that of another Task of the call too"
        );
    }

    #[test]
    fn a_follow_up_becomes_one_task_of_a_call() {
        let from = |key: &str, follow_up| host::NewTask {
            follow_up,
            ..sent(key, &[])
        };
        let tasks = vec![from("a", Some(1)), from("b", Some(2)), from("c", None)];
        assert!(convert([tasks.clone(), vec![from("d", None)]].concat()).is_ok());
        assert_eq!(
            refusal([tasks, vec![from("d", Some(1))]].concat()),
            "Task `d`: `follow_up` names 1, and so does another Task of the call"
        );
    }

    #[test]
    fn a_key_to_depend_on_is_one_of_the_call_and_of_the_same_project() {
        assert_eq!(
            refusal(vec![sent("a", &[]), sent("b", &["a", "c"])]),
            "Task `b`: `depends_on_keys` names `c`, which is the key of no Task of the call"
        );
        let elsewhere = host::NewTask {
            project: "api".into(),
            ..sent("a", &[])
        };
        assert_eq!(
            refusal(vec![elsewhere, sent("b", &["a"])]),
            "Task `b`: `depends_on_keys` names `a`, which is in another Project"
        );
        let keyless = host::NewTask {
            key: None,
            ..sent("", &["a"])
        };
        assert_eq!(convert(vec![keyless]), Err(Malformed::UnknownKey(key("a"))));
    }

    #[test]
    fn a_cycle_is_refused_and_told_without_the_tasks_that_only_lead_to_it() {
        for (tasks, told) in [
            (
                vec![sent("a", &["a"])],
                "Task `a`: `depends_on_keys` makes a cycle: a, a",
            ),
            (
                vec![
                    sent("a", &["d"]),
                    sent("b", &["free", "c"]),
                    sent("c", &["d"]),
                    sent("d", &["b"]),
                    sent("free", &[]),
                ],
                "Task `d`: `depends_on_keys` makes a cycle: d, b, c, d",
            ),
        ] {
            assert_eq!(refusal(tasks), told);
        }
    }

    #[test]
    fn a_task_has_at_most_50_dependencies_of_both_sorts_together() {
        let others: Vec<_> = (0..25).map(|n| format!("t{n}")).collect();
        let others: Vec<_> = others.iter().map(String::as_str).collect();
        let of = |ids: i64| {
            let last = host::NewTask {
                depends_on: (1..=ids).collect(),
                ..sent("last", &others)
            };
            let others = others.iter().map(|key| sent(key, &[]));
            convert(others.chain([last]).collect())
        };
        assert!(of(25).is_ok());
        assert_eq!(
            of(26).unwrap_err().to_string(),
            "Task `last`: `depends_on` holds 0 to 50 entries and not 51"
        );
    }
}

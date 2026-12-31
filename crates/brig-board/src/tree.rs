use std::collections::{BTreeMap, BTreeSet};

use brig_coordinator::TaskSummary;
use brig_domain::TaskId;

pub struct Branch<'a> {
    pub depth: usize,
    pub task: &'a TaskSummary,
}

pub fn indented<'a>(tasks: &[&'a TaskSummary]) -> Vec<Branch<'a>> {
    let mut left: BTreeMap<TaskId, &TaskSummary> =
        tasks.iter().map(|&task| (task.id, task)).collect();
    let shown: BTreeSet<TaskId> = left.keys().copied().collect();
    let mut dependents: BTreeMap<TaskId, Vec<TaskId>> = BTreeMap::new();
    let mut waits_for: BTreeMap<TaskId, usize> = BTreeMap::new();
    for task in left.values() {
        let above = task.depends_on.iter().filter(|id| shown.contains(id));
        for &dependency in above.clone() {
            dependents.entry(dependency).or_default().push(task.id);
        }
        waits_for.insert(task.id, above.count());
    }
    let placeable = waits_for.iter().filter(|(_, count)| **count == 0);
    let mut placeable: BTreeSet<TaskId> = placeable.map(|(&id, _)| id).collect();
    let mut branches: Vec<Branch<'a>> = Vec::with_capacity(tasks.len());
    while let Some(id) = placeable.pop_first() {
        let Some(task) = left.remove(&id) else {
            continue;
        };
        place(&mut branches, task);
        for dependent in dependents.remove(&id).unwrap_or_default() {
            if let Some(count) = waits_for.get_mut(&dependent) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    placeable.insert(dependent);
                }
            }
        }
    }
    branches
}

fn place<'a>(branches: &mut Vec<Branch<'a>>, task: &'a TaskSummary) {
    let mut above = branches.iter().enumerate().rev();
    let parent = above.find(|(_, branch)| task.depends_on.contains(&branch.task.id));
    let Some((parent, depth)) = parent.map(|(index, branch)| (index, branch.depth)) else {
        branches.push(Branch { depth: 0, task });
        return;
    };
    let under_it = branches.iter().skip(parent + 1);
    let under_it = under_it.take_while(|branch| branch.depth > depth).count();
    let branch = Branch {
        depth: depth + 1,
        task,
    };
    branches.insert(parent + 1 + under_it, branch);
}

#[cfg(test)]
mod tests {
    use brig_domain::{Priority, TaskKind, TaskState};

    use super::*;

    fn task(id: i64, depends_on: &[i64]) -> TaskSummary {
        TaskSummary {
            id: TaskId(id),
            project: "web".into(),
            kind: TaskKind::Report,
            repository: None,
            title: String::new(),
            ticket: None,
            is_part_of_ticket: false,
            minimum_risk: None,
            priority: Priority::Normal,
            depends_on: depends_on.iter().copied().map(TaskId).collect(),
            state: TaskState::Ready,
            is_rejected: false,
            ended_at: None,
            claim: None,
            cancelled_dependencies: Vec::new(),
            pull_requests: Vec::new(),
        }
    }

    fn outline(tasks: &[(i64, &[i64])]) -> Vec<(usize, i64)> {
        let tasks: Vec<_> = tasks.iter().map(|(id, on)| task(*id, on)).collect();
        let tasks: Vec<_> = tasks.iter().collect();
        let branches = indented(&tasks);
        let branches = branches.iter();
        branches.map(|at| (at.depth, at.task.id.0)).collect()
    }

    #[test]
    fn a_task_sits_under_the_one_it_depends_on() {
        assert_eq!(outline(&[]), []);
        assert_eq!(
            outline(&[(1, &[]), (2, &[]), (3, &[1]), (4, &[1]), (5, &[3])]),
            [(0, 1), (1, 3), (2, 5), (1, 4), (0, 2)]
        );
    }

    #[test]
    fn a_task_with_several_dependencies_is_listed_once_below_them_all() {
        assert_eq!(
            outline(&[(1, &[]), (2, &[1]), (3, &[1]), (4, &[2, 3])]),
            [(0, 1), (1, 2), (1, 3), (2, 4)]
        );
        assert_eq!(
            outline(&[(1, &[]), (2, &[]), (3, &[1, 2]), (4, &[1])]),
            [(0, 1), (1, 4), (0, 2), (1, 3)]
        );
    }

    #[test]
    fn a_task_may_depend_on_one_added_after_it() {
        assert_eq!(
            outline(&[(1, &[3]), (2, &[]), (3, &[2])]),
            [(0, 2), (1, 3), (2, 1)]
        );
    }

    #[test]
    fn a_dependency_that_is_not_listed_indents_nothing() {
        assert_eq!(
            outline(&[(4, &[1]), (5, &[1, 4]), (6, &[2])]),
            [(0, 4), (1, 5), (0, 6)]
        );
    }

    #[test]
    fn a_long_chain_goes_as_deep_as_it_is() {
        let above: Vec<[i64; 1]> = (0..300).map(|id| [id]).collect();
        let chain: Vec<(i64, &[i64])> = (1..=300).zip(above.iter().map(|id| &id[..])).collect();
        let expected: Vec<_> = (0..300).zip(1..=300).collect();
        assert_eq!(outline(&chain), expected);
    }
}

use std::io::{self, Write};

use brig_domain::TaskState;
use brig_proto::host::{self, WorkerStanding};
use serde::Serialize;

use crate::output::local_time;
use crate::task::{UNKNOWN, widest};

#[derive(Serialize)]
pub struct NeedsYou {
    tasks: Vec<WaitingTask>,
    all_tasks: u32,
    silent_workers: Vec<SilentWorker>,
    all_silent_workers: u32,
    unavailable_workers: Vec<UnavailableWorker>,
    all_unavailable_workers: u32,
    unseen_refusals: u32,
}

#[derive(Serialize)]
struct WaitingTask {
    id: i64,
    title: String,
    project: String,
    state: &'static str,
    holder: String,
    is_stuck: bool,
    is_holder_silent: bool,
}

#[derive(Serialize)]
struct SilentWorker {
    name: String,
    task_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_check_in_at_ms: Option<i64>,
}

#[derive(Serialize)]
struct UnavailableWorker {
    name: String,
    standing: &'static str,
    port: u32,
}

#[derive(Serialize)]
pub struct Counts {
    waiting_for_you: u32,
    free_workers: Vec<String>,
    all_free_workers: u32,
    unseen_refusals: u32,
}

impl NeedsYou {
    const fn is_nothing(&self) -> bool {
        self.all_tasks == 0
            && self.all_silent_workers == 0
            && self.all_unavailable_workers == 0
            && self.unseen_refusals == 0
    }

    pub fn write(&self, out: &mut impl Write, failure: Option<&str>) -> anyhow::Result<()> {
        if self.is_nothing() && failure.is_none() {
            writeln!(out, "Needs you: nothing")?;
            return Ok(());
        }
        writeln!(out, "Needs you:")?;
        match self.all_tasks {
            0 => {}
            1 => writeln!(out, "  1 Task waits for you")?,
            count => writeln!(out, "  {count} Tasks wait for you")?,
        }
        let id_width = widest(self.tasks.iter().map(|task| task.id.to_string()));
        let why_width = widest(self.tasks.iter().map(WaitingTask::why));
        let project_width = widest(self.tasks.iter().map(|task| &task.project));
        for task in &self.tasks {
            let why = task.why();
            let WaitingTask {
                id, title, project, ..
            } = task;
            writeln!(
                out,
                "    {id:>id_width$}  {why:<why_width$}  {project:<project_width$}  {title}"
            )?;
        }
        write_more(out, self.all_tasks, self.tasks.len(), "brig task list")?;

        match self.all_silent_workers {
            0 => {}
            1 => writeln!(out, "  1 Worker is silent")?,
            count => writeln!(out, "  {count} Workers are silent")?,
        }
        let width = widest(self.silent_workers.iter().map(|worker| &worker.name));
        for worker in &self.silent_workers {
            let last_check_in = worker.last_check_in_at_ms.map(local_time).transpose()?;
            let last_check_in = last_check_in.as_deref().unwrap_or("never");
            let SilentWorker { name, task_id, .. } = worker;
            writeln!(
                out,
                "    {name:<width$}  holds Task {task_id}, last check-in: {last_check_in}"
            )?;
        }
        let shown = self.silent_workers.len();
        write_more(out, self.all_silent_workers, shown, "brig worker list")?;

        match self.all_unavailable_workers {
            0 => {}
            1 => writeln!(out, "  1 Worker can take no Task")?,
            count => writeln!(out, "  {count} Workers can take no Task")?,
        }
        let width = widest(self.unavailable_workers.iter().map(|worker| &worker.name));
        for worker in &self.unavailable_workers {
            let name = &worker.name;
            let standing = standing_in_words(worker.standing, worker.port);
            writeln!(out, "    {name:<width$}  {standing}")?;
        }
        let shown = self.unavailable_workers.len();
        write_more(out, self.all_unavailable_workers, shown, "brig worker list")?;

        match self.unseen_refusals {
            0 => {}
            1 => writeln!(out, "  1 row of Refusals that you have not seen")?,
            count => writeln!(out, "  {count} rows of Refusals that you have not seen")?,
        }
        if let Some(failure) = failure {
            writeln!(
                out,
                "  The newest Refusals may be missing, because the Coordinator {failure}"
            )?;
        }
        Ok(())
    }
}

impl WaitingTask {
    fn why(&self) -> String {
        let why = match (
            self.state == TaskState::WaitingForReview.as_str(),
            self.is_stuck,
        ) {
            (true, true) => "review first and stuck",
            (true, false) => "review first",
            (false, true) => "stuck",
            (false, false) => self.state,
        };
        let silent = if self.is_holder_silent {
            ", silent"
        } else {
            ""
        };
        format!("{why}, held by {}{silent}", self.holder)
    }
}

impl Counts {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(out, "Waiting for you: {}", self.waiting_for_you)?;
        let more = more_than(self.free_workers.len(), self.all_free_workers);
        let free = match (self.all_free_workers, more) {
            (0, _) => "none".into(),
            (_, 0) => self.free_workers.join(", "),
            _ => format!("{} and {more} more", self.free_workers.join(", ")),
        };
        writeln!(out, "Free Workers: {free}")?;
        writeln!(out, "Refusals not seen: {}", self.unseen_refusals)
    }
}

pub fn standing_in_words(standing: &str, port: u32) -> String {
    match standing {
        "pending" => "unfinished".into(),
        "port_taken" => format!("port {port} taken"),
        "removed" => "being removed".into(),
        standing => standing.into(),
    }
}

pub const fn standing_as_a_word(standing: WorkerStanding) -> &'static str {
    match standing {
        WorkerStanding::Pending => "pending",
        WorkerStanding::PortTaken => "port_taken",
        WorkerStanding::Live => "live",
        WorkerStanding::Removed => "removed",
        WorkerStanding::Unspecified => UNKNOWN,
    }
}

fn more_than(shown: usize, all: u32) -> u32 {
    all.saturating_sub(shown.try_into().unwrap_or(u32::MAX))
}

fn write_more(out: &mut impl Write, all: u32, shown: usize, command: &str) -> io::Result<()> {
    match more_than(shown, all) {
        0 => Ok(()),
        more => writeln!(out, "    and {more} more: see `{command}`"),
    }
}

impl From<host::NeedsYou> for NeedsYou {
    fn from(needs_you: host::NeedsYou) -> Self {
        let silent = needs_you.silent_workers.into_iter();
        let unavailable = needs_you.unavailable_workers.into_iter();
        Self {
            tasks: needs_you.tasks.into_iter().map(Into::into).collect(),
            all_tasks: needs_you.all_tasks,
            silent_workers: silent
                .map(|worker| SilentWorker {
                    name: worker.name,
                    task_id: worker.task_id,
                    last_check_in_at_ms: worker.last_check_in_at_ms,
                })
                .collect(),
            all_silent_workers: needs_you.all_silent_workers,
            unavailable_workers: unavailable
                .map(|worker| UnavailableWorker {
                    standing: standing_as_a_word(worker.standing()),
                    name: worker.name,
                    port: worker.port,
                })
                .collect(),
            all_unavailable_workers: needs_you.all_unavailable_workers,
            unseen_refusals: needs_you.unseen_refusals,
        }
    }
}

impl From<host::WaitingTask> for WaitingTask {
    fn from(task: host::WaitingTask) -> Self {
        Self {
            state: TaskState::from_wire(task.state()).map_or(UNKNOWN, TaskState::as_str),
            id: task.id,
            title: task.title,
            project: task.project,
            holder: task.holder,
            is_stuck: task.is_stuck,
            is_holder_silent: task.is_holder_silent,
        }
    }
}

impl From<host::Counts> for Counts {
    fn from(counts: host::Counts) -> Self {
        Self {
            waiting_for_you: counts.waiting_for_you,
            free_workers: counts.free_workers,
            all_free_workers: counts.all_free_workers,
            unseen_refusals: counts.unseen_refusals,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(needs_you: host::NeedsYou, counts: host::Counts) -> String {
        let mut text = Vec::new();
        NeedsYou::from(needs_you).write(&mut text, None).unwrap();
        Counts::from(counts).write(&mut text).unwrap();
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn what_is_left_out_is_counted_and_the_command_that_shows_it_is_named() {
        let task = |id, state: TaskState, is_stuck| host::WaitingTask {
            id,
            title: "Retry failed webhooks".into(),
            project: "shop".into(),
            state: host::TaskState::from(state).into(),
            holder: format!("shop-{id}"),
            is_stuck,
            is_holder_silent: id == 10,
        };
        let worker = |name: &str, standing: WorkerStanding| host::UnavailableWorker {
            name: name.into(),
            standing: standing.into(),
            port: 24_801,
        };
        let needs_you = host::NeedsYou {
            tasks: vec![
                task(9, TaskState::WaitingForReview, false),
                task(10, TaskState::Claimed, true),
            ],
            all_tasks: 40,
            silent_workers: vec![host::SilentWorker {
                name: "ada".into(),
                task_id: 3,
                last_check_in_at_ms: None,
            }],
            all_silent_workers: 2,
            unavailable_workers: vec![
                worker("grace", WorkerStanding::Pending),
                worker("mary", WorkerStanding::PortTaken),
            ],
            all_unavailable_workers: 3,
            unseen_refusals: 2,
        };
        let counts = host::Counts {
            waiting_for_you: 40,
            free_workers: vec!["hedy".into(), "joan".into()],
            all_free_workers: 7,
            unseen_refusals: 2,
        };
        let expected = "\
Needs you:
  40 Tasks wait for you
     9  review first, held by shop-9    shop  Retry failed webhooks
    10  stuck, held by shop-10, silent  shop  Retry failed webhooks
    and 38 more: see `brig task list`
  2 Workers are silent
    ada  holds Task 3, last check-in: never
    and 1 more: see `brig worker list`
  3 Workers can take no Task
    grace  unfinished
    mary   port 24801 taken
    and 1 more: see `brig worker list`
  2 rows of Refusals that you have not seen
Waiting for you: 40
Free Workers: hedy, joan and 5 more
Refusals not seen: 2
";
        assert_eq!(written(needs_you, counts), expected);
    }

    #[test]
    fn one_kind_of_thing_alone_is_not_nothing() {
        for (needs_you, line) in [
            (
                host::NeedsYou {
                    all_tasks: 1,
                    ..Default::default()
                },
                "  1 Task waits for you\n",
            ),
            (
                host::NeedsYou {
                    all_silent_workers: 1,
                    ..Default::default()
                },
                "  1 Worker is silent\n",
            ),
            (
                host::NeedsYou {
                    all_unavailable_workers: 1,
                    ..Default::default()
                },
                "  1 Worker can take no Task\n",
            ),
            (
                host::NeedsYou {
                    unseen_refusals: 1,
                    ..Default::default()
                },
                "  1 row of Refusals that you have not seen\n",
            ),
        ] {
            let text = written(needs_you, host::Counts::default());
            assert!(text.starts_with(&format!("Needs you:\n{line}")), "{text}");
        }
        let nothing = written(host::NeedsYou::default(), host::Counts::default());
        assert!(nothing.starts_with("Needs you: nothing\n"), "{nothing}");
        assert!(nothing.contains("\nFree Workers: none\n"), "{nothing}");
    }
}

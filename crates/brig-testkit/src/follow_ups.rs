use std::sync::Arc;

use anyhow::Result;
use brig_coordinator::{Clock, Coordinator, Door, Paths};
use brig_domain::{AttachmentId, WorkerRemoval};
use brig_proto::host::{NewTask, TaskKind};
use brig_proto::worker::{
    AttachmentLabel, ChangeValues, ChecksResult, OpenedChange, PlannedChange, Recommendation,
    ReviewResult, Reviewer, RiskLevel,
};

use crate::all_tasks::a_sandbox_commits;
use crate::checkout::{commit, head};
use crate::scenario::{
    add_task, build_while_it_runs, live_worker, register_a_fixture, register_a_fixture_of,
};
use crate::worker::CallingWorker;

const SHOP: &str = "https://github.com/corner-shop/shop";
const ROUNDING: &str = "\
## The refund page rounds twice

A refund of **three items at 1.15** comes out a cent short, because the page rounds each line and \
then the total again.

- `refund/total.rs` rounds the sum
- `refund/lines.rs` has rounded every line before that

The receipt is right, so only the page needs to change.
";
const LOG: &str = "\
The log keeps every address a customer ever typed\u{200b}, the mistaken ones too. Delete what is \
older than a month.

1. Find out who reads the log
2. Keep a month of it
";
const RETRIES: &str = "- Webhooks are sent again for two days. One would do.\n";
const OLD_QUEUE: &str = "- The settings of the old queue are still there, and nothing reads them\n";
const WORDING: &str = "- The order page calls the basket a \u{201c}trolley\u{201d}\n";
const BUTTON: &str = "- The button that pays can be pressed twice on a slow connection\n";

struct Shop<'a> {
    coordinator: &'a Arc<Coordinator>,
    paths: &'a Paths,
}

pub fn follow_ups(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        for name in ["shop", "website"] {
            let name = name.parse()?;
            coordinator.create_project(&name, Door::Socket).await?;
        }
        register_a_fixture(coordinator, paths, "website").await?;
        let shop = Shop { coordinator, paths };
        shop.opens_two_pull_requests().await?;
        shop.reports_and_is_removed().await?;
        shop.is_at_work().await
    })
}

impl Shop<'_> {
    async fn opens_two_pull_requests(&self) -> Result<()> {
        let origin = format!("{SHOP}.git");
        let shop = register_a_fixture_of(self.coordinator, self.paths, "shop", &origin).await?;
        let ada = live_worker(self.coordinator, "ada", Some(shop.clone())).await?;
        let mut ada = CallingWorker::connect(&ada).await?;
        add_task(
            self.coordinator,
            NewTask {
                project: "shop".into(),
                kind: TaskKind::PullRequest.into(),
                repository: Some(shop.to_string()),
                title: "Charge a card only once".into(),
                ticket: Some("corner-shop/shop#12".into()),
                description: Some("- However often the page is sent".into()),
                ..Default::default()
            },
        )
        .await?;
        let task = ada.takes_a_task().await?;
        for text in [ROUNDING, BUTTON, WORDING] {
            ada.writes(task, AttachmentLabel::FollowUp, text).await?;
        }
        let home = self.paths.config_file();
        let checkout = home.with_file_name("checkouts").join("shop");
        let sandboxes = home.with_file_name("sandboxes");
        let base = head(&checkout)?;
        let first = a_sandbox_commits(&checkout, &sandboxes, "ada")?;
        let planned = ["key", "charge"].map(|key| PlannedChange {
            key: key.into(),
            values: Some(ChangeValues {
                risk_level: RiskLevel::Low.into(),
                ..Default::default()
            }),
        });
        ada.plans_changes(task, planned.into()).await?;
        let second = [("charge.txt", "once\n")];
        let mut built = Vec::new();
        for (change, base) in [("key", Some(&*base)), ("charge", None)] {
            let head = match base {
                Some(_) => first.clone(),
                None => commit(&sandboxes.join("ada"), &second)?,
            };
            ada.implements(task, change, base, &head).await?;
            ada.checks(task, change, &head, ChecksResult::Pass).await?;
            let passed = [(Reviewer::Code, ReviewResult::Pass)];
            ada.reviews(task, change, &passed).await?;
            built.push((change, head));
        }
        let named: Vec<_> = built.iter().map(|(key, head)| (*key, &**head)).collect();
        ada.recommends(task, Recommendation::Open, &named).await?;
        let opened = built.into_iter().zip(41..).map(|((change, head), number)| {
            let url = format!("{SHOP}/pull/{number}");
            OpenedChange {
                change: change.into(),
                url,
                branch: format!("charge-once/{change}"),
                head,
            }
        });
        ada.opens(task, opened.collect()).await
    }

    async fn reports_and_is_removed(&self) -> Result<()> {
        let grace = live_worker(self.coordinator, "grace", None).await?;
        let mut grace = CallingWorker::connect(&grace).await?;
        let title = "Find out why webhooks arrive late";
        let late = NewTask {
            ticket: Some("SHOP-7".into()),
            ..report("shop", title)
        };
        add_task(self.coordinator, late).await?;
        let task = grace.takes_a_task().await?;
        for text in [LOG, RETRIES] {
            grace.writes(task, AttachmentLabel::FollowUp, text).await?;
        }
        let old = grace.writes(task, AttachmentLabel::FollowUp, OLD_QUEUE);
        let old = old.await?;
        grace.reports(task).await?;
        let add = NewTask {
            follow_up: Some(old),
            ticket: Some("SHOP-8".into()),
            is_part_of_ticket: true,
            ..report("shop", "Remove the settings of the old queue")
        };
        add_task(self.coordinator, add).await?;
        let removal = WorkerRemoval {
            name: "grace".parse()?,
            is_forced: false,
            id: None,
        };
        self.coordinator
            .remove_worker(removal, Door::Socket)
            .await?;
        Ok(())
    }

    async fn is_at_work(&self) -> Result<()> {
        let joan = live_worker(self.coordinator, "joan", None).await?;
        joan.leaves_its_access(self.paths)?;
        let mut joan = CallingWorker::connect(&joan).await?;
        joan.takes_a_task().await?;
        let linus = live_worker(self.coordinator, "linus", None).await?;
        linus.leaves_its_access(self.paths)?;
        let mut linus = CallingWorker::connect(&linus).await?;
        let title = "List every page that is slow to open";
        let slow = NewTask {
            ticket: Some("corner-shop/website#31".into()),
            ..report("website", title)
        };
        add_task(self.coordinator, slow).await?;
        let task = linus.takes_a_task().await?;
        let text = "- The pictures on the front page are ten times too large\n";
        let done = linus.writes(task, AttachmentLabel::FollowUp, text).await?;
        self.coordinator
            .mark_follow_up(AttachmentId(done), true, Door::Socket)
            .await?;
        Ok(())
    }
}

fn report(project: &str, title: &str) -> NewTask {
    NewTask {
        project: project.into(),
        kind: TaskKind::Report.into(),
        title: title.into(),
        description: Some(format!("- {title}")),
        ..Default::default()
    }
}

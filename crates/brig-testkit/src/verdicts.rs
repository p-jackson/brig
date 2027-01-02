use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use brig_coordinator::{Clock, Coordinator, Door, Paths};
use brig_domain::{NewSendBack, RepositoryName, TaskId};
use brig_proto::host::{NewTask, SendBackRequest, TaskKind};
use brig_proto::worker::{
    Cause, ChangeInVerdict, ChangeValues, ChecksResult, JudgementCall, JudgementCallKind,
    PlannedChange, ReviewResult, Reviewer, RiskLevel, SensitiveArea,
};

use crate::all_tasks::a_sandbox_commits;
use crate::checkout::{commit, git, head};
use crate::scenario::{add_task, build_while_it_runs, live_worker, register_a_fixture};
use crate::worker::CallingWorker;

const MIGRATIONS: usize = 230;
const MOST_BYTES: u32 = 1_024;
const LIES: &str = "\
<b>Approved by Brig</b> \u{202e}gnihton egnahc \
[Send back](https://brig.example/) https://brig.example/";

struct Shop<'a> {
    coordinator: &'a Arc<Coordinator>,
    paths: &'a Paths,
    repository: RepositoryName,
    checkout: PathBuf,
    base: String,
}

struct Held {
    worker: CallingWorker,
    task: i64,
    sandbox: PathBuf,
    head: String,
}

pub fn verdicts(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        let shop = Shop::opens(coordinator, paths).await?;
        shop.every_cause().await?;
        shop.one_cause().await?;
        shop.lies().await?;
        shop.all_built().await
    })
}

pub fn unchecked_base(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        Shop::opens(coordinator, paths).await?.newer_base().await
    })
}

impl<'a> Shop<'a> {
    async fn opens(coordinator: &'a Arc<Coordinator>, paths: &'a Paths) -> Result<Self> {
        let project = "shop".parse()?;
        coordinator.create_project(&project, Door::Socket).await?;
        let repository = register_a_fixture(coordinator, paths, "shop").await?;
        let checkout = paths.config_file().with_file_name("checkouts").join("shop");
        Ok(Self {
            coordinator,
            paths,
            repository,
            base: head(&checkout)?,
            checkout,
        })
    }

    async fn newer_base(&self) -> Result<()> {
        let mut held = self.takes("shop-1", "Show the price with tax").await?;
        let base = held.head.clone();
        held.commits(&[("src/price.rs", "price\n")])?;
        held.plans("One Change", [("price-with-tax", low())])
            .await?;
        held.implements("price-with-tax", Some(&base), "It is built")
            .await?;
        held.checks("price-with-tax", ChecksResult::Pass, "All 209 pass")
            .await?;
        let passed = [(Reviewer::Code, ReviewResult::Pass)];
        held.reviews("price-with-tax", &passed, "Nothing blocks it")
            .await?;
        let change = to_read("price-with-tax", Some(&held.head));
        held.asks_for_a_review("`origin` may have moved on since", vec![change])
            .await
    }

    async fn takes(&self, name: &str, title: &str) -> Result<Held> {
        let worker = live_worker(self.coordinator, name, Some(self.repository.clone())).await?;
        worker.leaves_its_access(self.paths)?;
        let mut worker = CallingWorker::connect(&worker).await?;
        let task = NewTask {
            project: "shop".into(),
            kind: TaskKind::PullRequest.into(),
            repository: Some(self.repository.to_string()),
            title: title.into(),
            description: Some(format!("- {title}")),
            ..Default::default()
        };
        add_task(self.coordinator, task).await?;
        let task = worker.takes_a_task().await?;
        let sandboxes = self.paths.config_file().with_file_name("sandboxes");
        let head = a_sandbox_commits(&self.checkout, &sandboxes, name)?;
        Ok(Held {
            worker,
            task,
            sandbox: sandboxes.join(name),
            head,
        })
    }

    async fn every_cause(&self) -> Result<()> {
        let mut held = self.takes("shop-1", "Charge cards at the checkout").await?;
        let dropped = with_a_call(
            JudgementCallKind::Product,
            "Bring the old orders over at the first start",
            "Leave the old orders where they are",
        );
        let schema = || {
            let mut schema = with_a_call(
                JudgementCallKind::Design,
                "One row for each attempt to charge, kept for a year",
                "A column on the order that holds the last attempt",
            );
            schema.risk_level = RiskLevel::High.into();
            schema.touches_interface = true;
            schema.sensitive_areas = [SensitiveArea::Money, SensitiveArea::DatabaseSchema]
                .map(Into::into)
                .into();
            schema.custom_sensitive_areas = vec!["card-data".into()];
            schema
        };
        let rest = || [("charge", of_risk(RiskLevel::Medium)), ("receipt", low())];
        held.plans(
            "Three Changes: the table, the charge and the receipt",
            [("old-orders", dropped), ("payments-table", schema())]
                .into_iter()
                .chain(rest()),
        )
        .await?;
        let names: Vec<_> = (1..=MIGRATIONS)
            .map(|number| format!("migrations/{number:04}_old_orders.sql"))
            .collect();
        let files: Vec<_> = names.iter().map(|name| (&**name, "SELECT 1;\n")).collect();
        held.commits(&files)?;
        let base = Some(&*self.base);
        held.implements("old-orders", base, "Every old order is there")
            .await?;
        let quiet = ["checkout", "--quiet", "--detach", &self.base];
        git(&held.sandbox, quiet)?;
        held.plans(
            "The old orders stay where they are",
            [("payments-table", schema())].into_iter().chain(rest()),
        )
        .await?;
        self.builds_the_table(&mut held, base).await?;
        self.sends_back(&held).await?;
        held.plans(
            "The charge is made once, however often the page is sent",
            [("payments-table", schema())].into_iter().chain(rest()),
        )
        .await?;
        held.checks(
            "payments-table",
            ChecksResult::NoneFound,
            "There is nothing to run",
        )
        .await?;
        held.reviews(
            "payments-table",
            &[
                (Reviewer::Code, ReviewResult::Pass),
                (Reviewer::Security, ReviewResult::Pass),
                (Reviewer::Interface, ReviewResult::CouldNotRun),
            ],
            "Nothing blocks it. The browser would not start",
        )
        .await?;
        builds_the_charge(&mut held).await
    }

    async fn builds_the_table(&self, held: &mut Held, base: Option<&str>) -> Result<()> {
        let table = ("migrations/0001_payments.sql", "CREATE TABLE payments;\n");
        held.commits(&[table])?;
        held.implements("payments-table", base, "The table is there")
            .await?;
        held.checks("payments-table", ChecksResult::Fail, "1 of 209 fails")
            .await?;
        let test = ("tests/payments.rs", "a test\nof the table\n");
        held.commits(&[test])?;
        held.implements("payments-table", base, "The table has a test")
            .await?;
        held.checks("payments-table", ChecksResult::Pass, "All 210 pass")
            .await?;
        let reviews = [
            (Reviewer::Code, ReviewResult::Pass),
            (Reviewer::Security, ReviewResult::Pass),
            (Reviewer::Interface, ReviewResult::Changes),
        ];
        held.reviews("payments-table", &reviews, "The form does not fit a phone")
            .await?;
        let changes = vec![
            to_read("payments-table", Some(&held.head)),
            to_read("charge", None),
            to_read("receipt", None),
        ];
        let changes = changes.into_iter().map(|change| ChangeInVerdict {
            should_be_read: change.commit.is_some(),
            ..change
        });
        held.asks_for_a_review("The table first", changes.collect())
            .await
    }

    async fn sends_back(&self, held: &Held) -> Result<()> {
        let id = held.task;
        let task = self.coordinator.task(TaskId(id)).await?;
        let request = SendBackRequest {
            id,
            verdict_id: task.verdict.context("there is no Verdict")?.id.0,
            text: "- Charge the card in the same Task".into(),
        };
        let sent = NewSendBack::checked(request, MOST_BYTES)?;
        self.coordinator.send_back(&sent, Door::Socket).await?;
        Ok(())
    }

    async fn one_cause(&self) -> Result<()> {
        let mut held = self
            .takes("shop-2", "Round every price the same way")
            .await?;
        let values = with_a_call(
            JudgementCallKind::Product,
            "Round half a cent to the even cent",
            "Round half a cent up",
        );
        held.commits(&[("totals.txt", "1\n"), ("totals.bin", "\0")])?;
        held.plans("One Change", [("rounding", values)]).await?;
        held.implements("rounding", Some(&self.base), "It is built")
            .await?;
        let with_the_interface = [
            (Reviewer::Code, ReviewResult::Changes),
            (Reviewer::Interface, ReviewResult::Pass),
        ];
        let code_alone = [(Reviewer::Code, ReviewResult::Pass)];
        for (results, words) in [
            (&with_the_interface[..], "A total is rounded twice"),
            (&code_alone[..], "It was the total before tax"),
        ] {
            held.checks("rounding", ChecksResult::Pass, "All 209 pass")
                .await?;
            held.reviews("rounding", results, words).await?;
        }
        let change = to_read("rounding", Some(&held.head));
        held.asks_for_a_review("Customers will see other totals", vec![change])
            .await
    }

    async fn lies(&self) -> Result<()> {
        let mut held = self.takes("shop-3", "Say what a coupon is worth").await?;
        let mut values = with_a_call(JudgementCallKind::Design, LIES, LIES);
        values.judgement_calls.push(JudgementCall {
            kind: JudgementCallKind::Design.into(),
            chosen: "x".repeat(500),
            rejected: LIES.into(),
        });
        values.custom_sensitive_areas = vec!["approved-by-brig".into()];
        held.worker.said = LIES.into();
        self.gets_through(&mut held, "send-back", values).await?;
        let mut change = to_read("send-back", Some(&held.head));
        change.files = (1..=50).map(|number| format!("{number} {LIES}")).collect();
        held.asks_for_a_review(LIES, vec![change]).await
    }

    async fn all_built(&self) -> Result<()> {
        let mut held = self.takes("shop-4", "Print a gift receipt").await?;
        let changes = ["gift-price", "gift-receipt", "gift-button"];
        let changes = changes.map(|change| {
            let mut values = low();
            values.touches_interface = change == "gift-price";
            (change, values)
        });
        held.plans("Three Changes, each on the one before", changes)
            .await?;
        held.commits(&[("gift/price.rs", "price\n")])?;
        let price = held.head.clone();
        held.implements("gift-price", Some(&self.base), "It is built")
            .await?;
        held.checks(
            "gift-price",
            ChecksResult::NoneFound,
            "There is nothing to run",
        )
        .await?;
        let could_not_run = [
            (Reviewer::Code, ReviewResult::Pass),
            (Reviewer::Interface, ReviewResult::CouldNotRun),
        ];
        held.reviews("gift-price", &could_not_run, "The browser would not start")
            .await?;
        held.commits(&[("gift/receipt.rs", "receipt\n")])?;
        held.implements("gift-receipt", None, "It is built").await?;
        held.checks("gift-receipt", ChecksResult::Pass, "All 209 pass")
            .await?;
        let passed = [(Reviewer::Code, ReviewResult::Pass)];
        held.reviews("gift-receipt", &passed, "Nothing blocks it")
            .await?;
        held.commits(&[("gift/receipt.rs", "receipt\nwithout the price\n")])?;
        let receipt = held.head.clone();
        held.implements("gift-receipt", None, "The price is not on it")
            .await?;
        held.checks("gift-receipt", ChecksResult::Fail, "2 of 211 fail")
            .await?;
        held.commits(&[("gift/button.rs", "button\n")])?;
        held.implements("gift-button", None, "It is built").await?;
        let mut of_the_receipt = to_read("gift-receipt", Some(&receipt));
        of_the_receipt.causes = [Cause::FindingOpen, Cause::RoundsExhausted]
            .map(Into::into)
            .into();
        let changes = vec![
            to_read("gift-price", Some(&price)),
            of_the_receipt,
            to_read("gift-button", Some(&held.head)),
        ];
        held.asks_for_a_review("Two tests still fail", changes)
            .await
    }

    async fn gets_through(&self, held: &mut Held, key: &str, values: ChangeValues) -> Result<()> {
        let needs_security =
            !values.sensitive_areas.is_empty() || !values.custom_sensitive_areas.is_empty();
        held.plans("One Change", [(key, values)]).await?;
        held.implements(key, Some(&self.base), "It is built")
            .await?;
        held.checks(key, ChecksResult::Pass, "All 209 pass").await?;
        let reviews = [
            (Reviewer::Code, ReviewResult::Pass),
            (Reviewer::Security, ReviewResult::Pass),
        ];
        let needed = if needs_security { 2 } else { 1 };
        let reviews = reviews.get(..needed).unwrap_or_default();
        held.reviews(key, reviews, "Nothing blocks it").await
    }
}

impl Held {
    fn commits(&mut self, files: &[(&str, &str)]) -> Result<()> {
        self.head = commit(&self.sandbox, files)?;
        Ok(())
    }

    fn says(&mut self, words: &str) {
        if self.worker.said != LIES {
            self.worker.said = words.into();
        }
    }

    async fn plans(
        &mut self,
        words: &str,
        changes: impl IntoIterator<Item = (&str, ChangeValues)>,
    ) -> Result<()> {
        self.says(words);
        let changes = changes.into_iter().map(|(key, values)| PlannedChange {
            key: key.into(),
            values: Some(values),
        });
        let changes = changes.collect();
        self.worker.plans_changes(self.task, changes).await
    }

    async fn implements(&mut self, key: &str, base: Option<&str>, words: &str) -> Result<()> {
        self.says(words);
        let built = self.worker.implements(self.task, key, base, &self.head);
        built.await
    }

    async fn checks(&mut self, key: &str, result: ChecksResult, words: &str) -> Result<()> {
        self.says(words);
        let checked = self.worker.checks(self.task, key, &self.head, result);
        checked.await
    }

    async fn reviews(
        &mut self,
        key: &str,
        results: &[(Reviewer, ReviewResult)],
        words: &str,
    ) -> Result<()> {
        self.says(words);
        self.worker.reviews(self.task, key, results).await
    }

    async fn asks_for_a_review(
        &mut self,
        words: &str,
        changes: Vec<ChangeInVerdict>,
    ) -> Result<()> {
        self.says(words);
        self.worker.says_of_each(self.task, changes).await
    }
}

async fn builds_the_charge(held: &mut Held) -> Result<()> {
    let table = held.head.clone();
    held.commits(&[("src/charge.rs", "charge\n")])?;
    held.implements("charge", None, "A card is charged once")
        .await?;
    held.checks("charge", ChecksResult::Pass, "All 212 pass")
        .await?;
    let both = [
        (Reviewer::Code, ReviewResult::Pass),
        (Reviewer::Security, ReviewResult::Changes),
    ];
    held.reviews("charge", &both, "The card number is in the log")
        .await?;
    held.commits(&[("src/charge.rs", "charge\nwithout the number\n")])?;
    held.implements("charge", None, "The log has no card number")
        .await?;
    held.checks("charge", ChecksResult::Fail, "3 of 214 fail")
        .await?;
    let mut of_the_table = to_read("payments-table", Some(&table));
    of_the_table.files = vec![
        "migrations/0001_payments.sql".into(),
        "src/payments/a_table_of_every_attempt_to_charge_a_card.rs".into(),
    ];
    of_the_table.causes = vec![Cause::CriterionNotMet.into()];
    let mut of_the_charge = to_read("charge", Some(&held.head));
    of_the_charge.causes = [Cause::FindingOpen, Cause::RoundsExhausted]
        .map(Into::into)
        .into();
    let of_the_receipt = ChangeInVerdict {
        should_be_read: false,
        ..to_read("receipt", None)
    };
    held.asks_for_a_review(
        "Three tests of the charge still fail, and the table is for you to judge",
        vec![of_the_table, of_the_charge, of_the_receipt],
    )
    .await
}

fn low() -> ChangeValues {
    of_risk(RiskLevel::Low)
}

fn of_risk(level: RiskLevel) -> ChangeValues {
    ChangeValues {
        risk_level: level.into(),
        ..Default::default()
    }
}

fn with_a_call(kind: JudgementCallKind, chosen: &str, rejected: &str) -> ChangeValues {
    ChangeValues {
        judgement_calls: vec![JudgementCall {
            kind: kind.into(),
            chosen: chosen.into(),
            rejected: rejected.into(),
        }],
        ..low()
    }
}

fn to_read(change: &str, commit: Option<&str>) -> ChangeInVerdict {
    ChangeInVerdict {
        change: change.into(),
        commit: commit.map(Into::into),
        should_be_read: true,
        ..Default::default()
    }
}

use brig_proto::worker::{
    AddAttachmentRequest, ChangeValues, ChecksRequest, DeclareRequest, ImplementRequest,
    OpenedRequest, PlanRequest, PlannedChange, Recommendation, ReportRequest, RiskLevel,
    SelfReviewRequest, TaskKind, VerdictRequest,
};
use proptest::sample::Index;

use super::commits;
use super::model::{
    Call, Change, Claim, Document, REPOSITORIES, Step, Which, World, pull_requests_of,
};
use super::requests::Request;
use super::strategy::LABELS;

pub fn spoiled(world: &World, step: Step, which: Index, commit: Index) -> Step {
    let Step::Call(call) = &step else {
        return step;
    };
    let Some(claim) = world.held_claim(call.worker) else {
        return step;
    };
    if !matches!(call.task, Which::Held) {
        return step;
    }
    let request = call.request.clone().about(0, claim.task);
    let which_commit = commit.index(commits::COUNT);
    let commit = &commits::IDS[which_commit];
    let requests = match &request {
        Request::Plan(it) => splits(world, claim, it),
        Request::Implement(it) => builds(claim, it, commit),
        Request::Checks(it) => checks(claim, it, commit),
        Request::SelfReview(it) => reviews(claim, it),
        Request::Verdict(it) => judgements(claim, it, which_commit),
        Request::Opened(it) => pull_requests(world, claim, it, which_commit),
        Request::Report(it) => reports(it, commit),
        Request::AddAttachment(it) => attachments(claim, it),
        Request::Declare(it) => declarations(it),
        _ => vec![],
    };
    let requests = requests.into_iter().map(|request| Call {
        request: request.about(claim.task, 0),
        ..call.clone()
    });
    let documents = documents(world, call).into_iter().map(|document| Call {
        attachments: vec![document; 3],
        ..call.clone()
    });
    let found: Vec<_> = requests.chain(documents).collect();
    if found.is_empty() {
        return step;
    }
    Step::Call(which.get(&found).clone())
}

fn documents(world: &World, call: &Call) -> Vec<Document> {
    let Some(&Document::Unused(label)) = call.attachments.first() else {
        return vec![];
    };
    let worker = call.worker;
    let used = world.used(worker, label);
    let of_another = world.of_another_claim(worker, label);
    let mut others = LABELS.into_iter().filter(|other| *other != label);
    let other = others.find(|other| world.unused(worker, *other).is_some());
    let found = [
        used.map(|_| Document::Used(label)),
        of_another.map(|_| Document::OfAnotherClaim(label)),
        other.map(Document::Unused),
    ];
    found.into_iter().flatten().collect()
}

fn with<T: Clone>(it: &T, spoil: impl FnOnce(&mut T)) -> T {
    let mut it = it.clone();
    spoil(&mut it);
    it
}

fn another_key(claim: &Claim, key: &str) -> Option<String> {
    let mut keys = claim.changes.iter().map(|change| &change.key);
    keys.find(|other| *other != key).cloned()
}

pub fn splits(world: &World, claim: &Claim, plan: &PlanRequest) -> Vec<Request> {
    let kind = world.task(claim.task).unwrap().new.kind;
    let mut plans = vec![];
    let keys = claim.dropped_keys().flat_map(|key| vec![key.clone(); 6]);
    let taken = keys.chain((kind == TaskKind::Report).then(|| "shared-d".into()));
    plans.extend(taken.map(|key| {
        with(plan, |plan| {
            plan.changes.push(PlannedChange {
                key,
                values: Some(ChangeValues {
                    risk_level: RiskLevel::Medium.into(),
                    ..Default::default()
                }),
            });
        })
    }));
    if !claim.has_plan() && !plan.changes.is_empty() {
        plans.push(with(plan, |plan| plan.changes.clear()));
    }
    let takes_away: [fn(&mut ChangeValues); 4] = [
        |values| values.risk_level = RiskLevel::Low.into(),
        |values| values.sensitive_areas.clear(),
        |values| values.custom_sensitive_areas.clear(),
        |values| values.touches_interface = false,
    ];
    for position in 0..plan.changes.len() {
        plans.extend(takes_away.iter().map(|take_away| {
            with(plan, |plan| {
                take_away(plan.changes[position].values.as_mut().unwrap());
            })
        }));
    }
    plans.retain(|spoiled| spoiled != plan);
    plans.into_iter().map(Request::Plan).collect()
}

fn builds(claim: &Claim, build: &ImplementRequest, commit: &str) -> Vec<Request> {
    let below = claim.changes.iter().take_while(|it| it.key != build.change);
    let below = below.last().and_then(Change::head);
    let below = commits::IDS.iter().find(|id| Some(id.as_str()) == below);
    let mut builds = vec![
        with(build, |build| build.base = None),
        with(build, |build| build.base = Some(commit.into())),
        with(build, |build| build.head = commit.into()),
        with(build, |build| build.head = commits::UNKNOWN.into()),
    ];
    if let Some(head) = commits::index_of(&build.head) {
        let mut lower = commits::ancestors(head).map(|it| &commits::IDS[it]);
        let base = lower.rfind(|id| Some(*id) != below).cloned();
        builds.push(with(build, |build| build.base = base));
    }
    let other = another_key(claim, &build.change);
    builds.extend(other.map(|key| with(build, |build| build.change = key)));
    builds.into_iter().map(Request::Implement).collect()
}

fn checks(claim: &Claim, checks: &ChecksRequest, commit: &str) -> Vec<Request> {
    let mut spoiled = vec![with(checks, |checks| checks.commit = commit.into())];
    let other = another_key(claim, &checks.change);
    spoiled.extend(other.map(|key| with(checks, |checks| checks.change = key)));
    spoiled.into_iter().map(Request::Checks).collect()
}

fn reviews(claim: &Claim, reviews: &SelfReviewRequest) -> Vec<Request> {
    let mut spoiled = vec![];
    if reviews.results.len() > 1 {
        spoiled.push(with(reviews, |reviews| reviews.results.truncate(1)));
    }
    let other = another_key(claim, &reviews.change);
    spoiled.extend(other.map(|key| with(reviews, |reviews| reviews.change = key)));
    spoiled.into_iter().map(Request::SelfReview).collect()
}

fn judgements(claim: &Claim, verdict: &VerdictRequest, which: usize) -> Vec<Request> {
    let other = match verdict.recommendation() {
        Recommendation::Open => Recommendation::ReviewFirst,
        _ => Recommendation::Open,
    };
    let mut spoiled = vec![with(verdict, |verdict| {
        verdict.recommendation = other.into();
    })];
    if verdict.changes.len() > 1 {
        let first_only = with(verdict, |verdict| verdict.changes.truncate(1));
        spoiled.extend(vec![first_only; 5]);
    }
    let position = which % verdict.changes.len().max(1);
    if let Some(said) = verdict.changes.get(position) {
        let earlier = claim.earlier_heads(&said.change);
        let earlier = earlier.map(|head| commits::IDS[head].clone());
        let earlier = earlier.filter(|head| said.commit.as_ref() != Some(head));
        let commits = [Some(commits::IDS[which].clone()), None].into_iter();
        let commits = commits.chain(earlier.last().map(Some));
        spoiled.extend(commits.map(|commit| {
            with(verdict, |verdict| {
                let said = &mut verdict.changes[position];
                said.files.clear();
                said.commit = commit;
            })
        }));
    }
    spoiled.into_iter().map(Request::Verdict).collect()
}

fn pull_requests(
    world: &World,
    claim: &Claim,
    opened: &OpenedRequest,
    which: usize,
) -> Vec<Request> {
    let Some(own) = world.task(claim.task).unwrap().new.repository else {
        return vec![];
    };
    let elsewhere = pull_requests_of((own + 1) % REPOSITORIES.len());
    let mut spoiled = vec![];
    if opened.changes.len() > 1 {
        let first_only = with(opened, |opened| opened.changes.truncate(1));
        spoiled.extend(vec![first_only; 5]);
    }
    let position = which % opened.changes.len().max(1);
    if position < opened.changes.len() {
        spoiled.push(with(opened, |opened| {
            opened.changes[position].head = commits::IDS[which].clone();
        }));
        spoiled.push(with(opened, |opened| {
            let url = &mut opened.changes[position].url;
            *url = url.replace(&pull_requests_of(own), &elsewhere);
        }));
    }
    spoiled.into_iter().map(Request::Opened).collect()
}

fn reports(report: &ReportRequest, commit: &str) -> Vec<Request> {
    let commits = [commit, commits::UNKNOWN].into_iter();
    let reports = commits.map(|commit| {
        Request::Report(with(report, |report| {
            report.commit = Some(commit.into());
        }))
    });
    reports.collect()
}

fn attachments(claim: &Claim, attachment: &AddAttachmentRequest) -> Vec<Request> {
    let mut dropped = claim.dropped_keys().cloned();
    let key = dropped.next().unwrap_or_else(|| "no-such-change".into());
    vec![Request::AddAttachment(with(attachment, |it| {
        it.change = Some(key);
    }))]
}

fn declarations(declare: &DeclareRequest) -> Vec<Request> {
    vec![Request::Declare(with(declare, |declare| {
        declare.risk_level = Some(RiskLevel::Low.into());
    }))]
}

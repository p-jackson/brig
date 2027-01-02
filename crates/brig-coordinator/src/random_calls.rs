mod commits;
mod coordinator;
mod fixed;
mod model;
mod requests;
mod spoil;
pub mod stored;
mod strategy;

use std::collections::BTreeMap;
use std::env;

use brig_proto::worker::RefusalReason;
use proptest::strategy::{Strategy, ValueTree};
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};
use proptest_state_machine::{ReferenceStateMachine, StateMachineTest};

use coordinator::Driven;
use requests::Request;
use strategy::Workers;

const STEPS: usize = 150;
const CASES: u32 = 20;
const MOST_TRIES_TO_SHORTEN: u32 = 5_000;
const LONGEST_SHORTENING: u32 = 60 * 1000;
const SEQUENCES_LOOKED_AT: usize = 200;
const LEAST_REACHED: usize = 5;
const FAR_FROM_THE_START: [&str; 36] = [
    "no longer held",
    "a Move made again",
    "claimed with a dependency",
    "claimed again after a release",
    "read what a dependency's Worker wrote",
    "read a Task without what its Worker wrote",
    "asked for what an indirect dependency's Worker wrote",
    "a revised split",
    "a dropped Change",
    "a Change due again",
    "a Watched Path that matched",
    "a Verdict to open",
    "a Verdict to review first",
    "a Verdict on a Change that is not through",
    "a Verdict whose causes were dropped",
    "a Verdict on a base that could not be checked",
    "a held Wait",
    "Waits of two Workers at once",
    "a Wait that ends an older one",
    "a send-back",
    "a revision after a send-back",
    "another Verdict after a send-back",
    "a rejection",
    "an approval",
    "an approval of a Change that is not through",
    "an approval after a send-back",
    "a dropped Verdict to open",
    "a dropped approval",
    "pull requests of a dropped Verdict",
    "another Verdict after a dropped approval",
    "an approval after a dropped one",
    "a second dropped approval",
    "approved pull requests",
    "a Task completed with pull requests",
    "a Task completed with a report",
    "a report with a commit",
];
const RULES: [RefusalReason; 36] = [
    RefusalReason::Field,
    RefusalReason::NotAllowed,
    RefusalReason::NoTaskHeld,
    RefusalReason::WorkerPending,
    RefusalReason::CommitNotTaken,
    RefusalReason::StartNotConfirmed,
    RefusalReason::MoveOutOfOrder,
    RefusalReason::AttachmentOfAnotherClaim,
    RefusalReason::AttachmentLabel,
    RefusalReason::AttachmentUsed,
    RefusalReason::NoSuchChange,
    RefusalReason::NoChanges,
    RefusalReason::ChangesNotTaken,
    RefusalReason::RiskBelowMinimum,
    RefusalReason::RiskLowered,
    RefusalReason::ValueLeftOut,
    RefusalReason::ChangeDropped,
    RefusalReason::NotFetched,
    RefusalReason::NoBase,
    RefusalReason::BaseNotAnAncestor,
    RefusalReason::BaseNotTheHeadBelow,
    RefusalReason::BaseHoldsAnotherChange,
    RefusalReason::ChangeBelowNotImplemented,
    RefusalReason::ChangeNotImplemented,
    RefusalReason::CommitNotTheHead,
    RefusalReason::ChecksNotPassed,
    RefusalReason::ReviewMissing,
    RefusalReason::VerdictAccepted,
    RefusalReason::ChangeLeftOut,
    RefusalReason::CommitLeftOut,
    RefusalReason::CauseForReview,
    RefusalReason::NoCauseForReview,
    RefusalReason::SentBack,
    RefusalReason::ChangeNotOpened,
    RefusalReason::HeadNotJudged,
    RefusalReason::PullRequestElsewhere,
];

#[test]
fn random_worker_calls_change_nothing_but_the_task_their_worker_holds() {
    let mut config = Config {
        failure_persistence: None,
        ..Config::default()
    };
    let is_unset = |name| env::var_os(name).is_none();
    if is_unset("PROPTEST_CASES") {
        config.cases = CASES;
    }
    if is_unset("PROPTEST_MAX_SHRINK_ITERS") {
        config.max_shrink_iters = MOST_TRIES_TO_SHORTEN;
    }
    if is_unset("PROPTEST_MAX_SHRINK_TIME") {
        config.max_shrink_time = LONGEST_SHORTENING;
    }
    let seed = match config.rng_seed {
        RngSeed::Fixed(seed) => seed,
        RngSeed::Random => getrandom::u64().unwrap(),
    };
    config.rng_seed = RngSeed::Fixed(seed);
    let cases = config.cases;
    let same_calls =
        format!("PROPTEST_RNG_SEED={seed} PROPTEST_CASES={cases} makes the same calls");
    println!("{same_calls}");
    let steps = Workers::sequential_strategy(STEPS);
    let ran = TestRunner::new(config.clone()).run(&steps, |(world, steps, seen)| {
        Driven::test_sequential(config.clone(), world, steps, seen);
        Ok(())
    });
    match ran {
        Ok(()) => {}
        Err(TestError::Abort(reason)) => panic!("{reason}"),
        Err(TestError::Fail(reason, (tasks, steps, _))) => {
            let steps: Vec<_> = steps.iter().map(|step| format!("{step:?}")).collect();
            panic!(
                "{reason}\nThe Tasks, from 1:\n{tasks:?}\n\
                 The shortest sequence found that fails:\n{}\n\
                 {same_calls}",
                steps.join("\n")
            )
        }
    }
}

#[test]
fn random_worker_calls_reach_the_states_that_are_far_from_the_start() {
    let mut runner = TestRunner::new(Config {
        rng_seed: RngSeed::Fixed(1),
        ..Config::default()
    });
    let mut reached = BTreeMap::new();
    for _ in 0..SEQUENCES_LOOKED_AT {
        let steps = Workers::sequential_strategy(STEPS).new_tree(&mut runner);
        let (mut world, steps, _) = steps.unwrap().current();
        for step in &steps {
            world.take(step);
        }
        for (what, times) in world.reached {
            *reached.entry(what).or_insert(0) += times;
        }
    }
    println!("in {SEQUENCES_LOOKED_AT} sequences of {STEPS}: {reached:#?}");
    let rules = RULES.iter().map(RefusalReason::as_str_name);
    let states = Request::NAMES.into_iter().chain(FAR_FROM_THE_START);
    let rare: Vec<_> = states
        .chain(rules)
        .filter(|what| reached.get(what).copied().unwrap_or_default() < LEAST_REACHED)
        .collect();
    assert!(rare.is_empty(), "hardly reached: {rare:?}");
}

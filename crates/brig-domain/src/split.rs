use std::collections::BTreeSet;

use brig_proto::worker::{Refusal, RefusalReason};

use crate::{Cause, ChangeKey, ChangeProgress, ChangeValues, PlannedChange};

const MOST_CHANGES_OF_A_CLAIM: usize = 48;

/// A Change that a later plan left out. Its results are gone, and what it gave the Operator to
/// review is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedChange {
    /// Its key, which no later Change has.
    pub key: ChangeKey,
    /// What was declared about it.
    pub values: ChangeValues,
    /// Whether a Watched Path matched a file of it in any implement Move.
    pub is_watched: bool,
}

impl DroppedChange {
    /// The causes for the Operator's review that it leaves on its Task.
    #[must_use]
    pub fn causes(&self) -> BTreeSet<Cause> {
        self.values.causes(self.is_watched)
    }
}

/// The Changes of a plan as they are once it is accepted, with all that was declared before about
/// those the Task has already. Refused when the plan takes a value away, gives the key of a dropped
/// Change to another, or brings the Task more Changes than one Claim may have, the dropped ones
/// counted.
pub fn revised_by(
    planned: &[PlannedChange],
    changes: &[ChangeProgress],
    dropped: &[DroppedChange],
) -> Result<Vec<PlannedChange>, Box<Refusal>> {
    let mut count = changes.len() + dropped.len();
    let mut revised = Vec::with_capacity(planned.len());
    for PlannedChange { key, values } in planned {
        let of_change = |refusal: Box<Refusal>| Box::new(refusal.of_change(key.as_str()));
        let values = match changes.iter().find(|change| change.key == *key) {
            Some(change) => change.values.revised_by(values).map_err(of_change)?,
            None if dropped.iter().any(|dropped| dropped.key == *key) => {
                return Err(of_change(
                    Refusal::from(RefusalReason::ChangeDropped).into(),
                ));
            }
            None => {
                count += 1;
                values.clone()
            }
        };
        revised.push(PlannedChange {
            key: key.clone(),
            values,
        });
    }
    if count > MOST_CHANGES_OF_A_CLAIM {
        return Err(Refusal::from(RefusalReason::TooManyChanges).into());
    }
    Ok(revised)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::progress::tests::{planned, through};
    use crate::{JudgementCall, JudgementCallKind, RiskLevel, SensitiveArea};

    pub fn dropped(key: &str, alter: impl FnOnce(&mut DroppedChange)) -> DroppedChange {
        let ChangeProgress { key, values, .. } = planned(key);
        let mut dropped = DroppedChange {
            key,
            values,
            is_watched: false,
        };
        alter(&mut dropped);
        dropped
    }

    pub fn call(chosen: &str) -> JudgementCall {
        JudgementCall {
            kind: JudgementCallKind::Design,
            chosen: chosen.into(),
            rejected: "One".into(),
        }
    }

    fn in_plan(key: &str, alter: impl FnOnce(&mut ChangeValues)) -> PlannedChange {
        let ChangeProgress {
            key, mut values, ..
        } = planned(key);
        alter(&mut values);
        PlannedChange { key, values }
    }

    type Take<'a> = &'a dyn Fn(&mut ChangeValues);

    #[test]
    fn a_change_that_stays_is_added_to_and_nothing_is_taken_away() {
        let mut before = through("api");
        before.values = ChangeValues {
            risk_level: RiskLevel::Medium,
            sensitive_areas: [SensitiveArea::Money].into(),
            custom_sensitive_areas: ["tax-rules".into()].into(),
            judgement_calls: vec![call("Two")],
            touches_interface: true,
        };
        let before = [before];
        let revise = |alter: &dyn Fn(&mut ChangeValues)| {
            let plan = in_plan("api", |values| {
                *values = before[0].values.clone();
                alter(values);
            });
            revised_by(&[plan], &before, &[]).map(|mut revised| revised.remove(0).values)
        };
        assert_eq!(revise(&|_| ()).as_ref(), Ok(&before[0].values));
        let left_out = RefusalReason::ValueLeftOut;
        let taken: [(RefusalReason, &str, Take<'_>); 4] = [
            (RefusalReason::RiskLowered, "risk_level", &|values| {
                values.risk_level = RiskLevel::Low;
            }),
            (left_out, "sensitive_areas", &|values| {
                values.sensitive_areas = [SensitiveArea::AgentRules].into();
            }),
            (left_out, "custom_sensitive_areas", &|values| {
                values.custom_sensitive_areas.clear();
            }),
            (left_out, "touches_interface", &|values| {
                values.touches_interface = false;
            }),
        ];
        for (reason, field, take) in taken {
            let refusal = revise(take).unwrap_err();
            let named = (refusal.reason(), refusal.field(), refusal.change());
            assert_eq!(named, (reason, field, "api"));
        }

        let revised = revise(&|values| {
            values.risk_level = RiskLevel::High;
            values.sensitive_areas.insert(SensitiveArea::AgentRules);
            values.judgement_calls = vec![call("Three")];
        });
        let revised = revised.unwrap();
        assert_eq!(revised.risk_level, RiskLevel::High);
        assert_eq!(revised.sensitive_areas.len(), 2);
        assert_eq!(revised.judgement_calls, [call("Two"), call("Three")]);
        let calls = |count: usize| (0..count).map(|number| call(&number.to_string())).collect();
        let revised = revise(&|values| values.judgement_calls = calls(7));
        assert_eq!(revised.unwrap().judgement_calls.len(), 8);
        let refusal = revise(&|values| values.judgement_calls = calls(8)).unwrap_err();
        assert_eq!(refusal.reason(), RefusalReason::TooManyJudgementCalls);
    }

    #[test]
    fn a_new_change_is_as_the_plan_has_it_and_has_no_key_that_was_dropped() {
        let before = [through("schema"), through("api")];
        let gone = [dropped("web", |_| ())];
        let plan = [
            in_plan("jobs", |values| values.risk_level = RiskLevel::High),
            in_plan("api", |_| ()),
        ];
        assert_eq!(revised_by(&plan, &before, &gone).unwrap(), plan);
        assert_eq!(revised_by(&plan, &[], &[]).unwrap(), plan);
        let back = [in_plan("web", |_| ())];
        let refusal = revised_by(&back, &before, &gone).unwrap_err();
        let named = (refusal.reason(), refusal.change());
        assert_eq!(named, (RefusalReason::ChangeDropped, "web"));
    }

    #[test]
    fn a_claim_has_at_most_48_changes_with_the_dropped_ones() {
        let gone: Vec<_> = (0..45)
            .map(|number| dropped(&format!("gone-{number}"), |_| ()))
            .collect();
        let before = [through("schema"), through("api")];
        let mut plan = vec![in_plan("api", |_| ()), in_plan("web", |_| ())];
        assert!(revised_by(&plan, &before, &gone).is_ok());
        plan.push(in_plan("jobs", |_| ()));
        let refusal = revised_by(&plan, &before, &gone).unwrap_err();
        assert_eq!(refusal.reason(), RefusalReason::TooManyChanges);
    }
}

use std::collections::BTreeSet;
use std::fmt;
use std::ops::RangeInclusive;
use std::str::FromStr;

use brig_proto::host;
use brig_proto::worker::{self, DeclareRequest, Refusal, RefusalReason};
use serde::{Deserialize, Serialize};

use crate::name::has_the_shape_of_a_name;
use crate::task::check_count;
use crate::text::one_line;
use crate::words::words;
use crate::{Malformed, RiskLevel, TaskId};

pub const LONGEST_CHANGE_KEY: usize = 32;
pub const LONGEST_AREA_NAME: usize = 48;
const LONGEST_SENTENCE: u32 = 500;
pub const CHANGES_OF_A_PLAN: RangeInclusive<usize> = 0..=12;
const MOST_CUSTOM_AREAS: usize = 8;
const MOST_JUDGEMENT_CALLS: usize = 8;

/// What a Change is named by within its Task.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeKey(String);

impl ChangeKey {
    pub(crate) fn from_field(field: &'static str, value: String) -> Result<Self, Malformed> {
        if has_the_shape_of_a_name(&value, LONGEST_CHANGE_KEY) {
            Ok(Self(value))
        } else {
            Err(Malformed::ChangeKey { field })
        }
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ChangeKey {
    type Error = Malformed;

    fn try_from(value: String) -> Result<Self, Malformed> {
        Self::from_field("change", value)
    }
}

impl fmt::Display for ChangeKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A kind of code or configuration where a mistake is costly or hard to spot, from the fixed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SensitiveArea {
    /// Who can sign in, or what a signed-in party may do.
    AccessControl,
    /// A secret, cryptography, or a protection that is in place.
    SecurityControls,
    /// What is charged, to whom, or what is free.
    Money,
    /// What runs on a pull request, or what publishes.
    ReleasePipeline,
    /// Where or how the software runs.
    Deployment,
    /// Code that runs without being called by name.
    UnaskedScripts,
    /// A dependency or other code of a third party that was not there.
    NewDependencies,
    /// The database schema, or stored data in bulk.
    DatabaseSchema,
    /// What is sent to real people, to whom or when.
    MessagesToPeople,
    /// Personal or confidential data that goes somewhere new.
    PersonalData,
    /// What tells agents what to do, or decides how changes are reviewed.
    AgentRules,
    /// The bar the Change is measured against, lowered.
    WeakenedVerification,
}

words!(SensitiveArea {
    AccessControl = "access-control",
    SecurityControls = "security-controls",
    Money = "money",
    ReleasePipeline = "release-pipeline",
    Deployment = "deployment",
    UnaskedScripts = "unasked-scripts",
    NewDependencies = "new-dependencies",
    DatabaseSchema = "database-schema",
    MessagesToPeople = "messages-to-people",
    PersonalData = "personal-data",
    AgentRules = "agent-rules",
    WeakenedVerification = "weakened-verification",
});

impl SensitiveArea {
    /// Its name in full, as the Operator knows it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::AccessControl => "Access control",
            Self::SecurityControls => "Secrets, cryptography and security controls",
            Self::Money => "Money",
            Self::ReleasePipeline => "CI and release pipeline",
            Self::Deployment => "Deployment, hosting and infrastructure",
            Self::UnaskedScripts => "Scripts that run unasked",
            Self::NewDependencies => "New dependencies and third-party code",
            Self::DatabaseSchema => "Database schema and bulk data changes",
            Self::MessagesToPeople => "Messages to real people",
            Self::PersonalData => "Personal or confidential data going somewhere new",
            Self::AgentRules => "Agent, review and repository rules",
            Self::WeakenedVerification => "Weakened verification",
        }
    }
}

/// What a Judgement Call is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JudgementCallKind {
    /// A behaviour users will notice.
    Product,
    /// A structure or format the repository did not have.
    Design,
}

words!(JudgementCallKind {
    Product = "product",
    Design = "design",
});

/// A choice that nothing had settled for the Worker and that later work will have to live with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgementCall {
    /// What it is about.
    pub kind: JudgementCallKind,
    /// What was chosen, in one line exactly as it was sent.
    pub chosen: String,
    /// What was rejected, in one line exactly as it was sent.
    pub rejected: String,
}

impl TryFrom<worker::JudgementCall> for JudgementCall {
    type Error = Malformed;

    fn try_from(sent: worker::JudgementCall) -> Result<Self, Malformed> {
        let kind = JudgementCallKind::from_worker(sent.kind());
        Ok(Self {
            kind: kind.ok_or(Malformed::Unspecified { field: "kind" })?,
            chosen: one_line("chosen", sent.chosen, LONGEST_SENTENCE)?,
            rejected: one_line("rejected", sent.rejected, LONGEST_SENTENCE)?,
        })
    }
}

/// What a Worker declared about a Change. Values are only ever added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeValues {
    /// How much could go wrong with it.
    pub risk_level: RiskLevel,
    /// The Sensitive Areas of the fixed list that it touches.
    pub sensitive_areas: BTreeSet<SensitiveArea>,
    /// The names of the Sensitive Areas outside that list that it touches.
    pub custom_sensitive_areas: BTreeSet<String>,
    /// The Judgement Calls made in it, in the order they were declared.
    pub judgement_calls: Vec<JudgementCall>,
    /// Whether it touches the interface.
    pub touches_interface: bool,
}

impl ChangeValues {
    /// These values and the added ones. What is there already is not added again. Refused when the
    /// Risk Level would be lowered, or when there would be more of something than there may be.
    pub fn with(&self, added: &AddedValues) -> Result<Self, RefusalReason> {
        let mut values = self.clone();
        if let Some(level) = added.risk_level {
            if level < values.risk_level {
                return Err(RefusalReason::RiskLowered);
            }
            values.risk_level = level;
        }
        values.sensitive_areas.extend(&added.sensitive_areas);
        let custom = added.custom_sensitive_areas.iter().cloned();
        values.custom_sensitive_areas.extend(custom);
        if values.custom_sensitive_areas.len() > MOST_CUSTOM_AREAS {
            return Err(RefusalReason::TooManySensitiveAreas);
        }
        if let Some(call) = &added.judgement_call
            && !values.judgement_calls.contains(call)
        {
            values.judgement_calls.push(call.clone());
        }
        if values.judgement_calls.len() > MOST_JUDGEMENT_CALLS {
            return Err(RefusalReason::TooManyJudgementCalls);
        }
        values.touches_interface |= added.touches_interface;
        Ok(values)
    }

    /// These values and those a later plan gives the same Change. Judgement Calls that the plan
    /// leaves out stay. Refused when it leaves out anything else or has a lower Risk Level.
    pub fn revised_by(&self, planned: &Self) -> Result<Self, Box<Refusal>> {
        let refused =
            |reason: RefusalReason, field| Err(Refusal::from(reason).naming(field).into());
        let left_out = |field| refused(RefusalReason::ValueLeftOut, field);
        if planned.risk_level < self.risk_level {
            return refused(RefusalReason::RiskLowered, "risk_level");
        }
        if !self.sensitive_areas.is_subset(&planned.sensitive_areas) {
            return left_out("sensitive_areas");
        }
        let custom = &self.custom_sensitive_areas;
        if !custom.is_subset(&planned.custom_sensitive_areas) {
            return left_out("custom_sensitive_areas");
        }
        if self.touches_interface && !planned.touches_interface {
            return left_out("touches_interface");
        }
        let mut judgement_calls = self.judgement_calls.clone();
        let calls = planned.judgement_calls.iter();
        let new = calls.filter(|call| !self.judgement_calls.contains(call));
        judgement_calls.extend(new.cloned());
        if judgement_calls.len() > MOST_JUDGEMENT_CALLS {
            return refused(RefusalReason::TooManyJudgementCalls, "judgement_calls");
        }
        Ok(Self {
            judgement_calls,
            ..planned.clone()
        })
    }

    /// What a Self-review rests on: these values without the Judgement Calls.
    #[must_use]
    pub fn without_judgement_calls(&self) -> Self {
        Self {
            judgement_calls: Vec::new(),
            ..self.clone()
        }
    }
}

impl TryFrom<worker::ChangeValues> for ChangeValues {
    type Error = Malformed;

    fn try_from(sent: worker::ChangeValues) -> Result<Self, Malformed> {
        let risk_level = RiskLevel::from_worker(sent.risk_level());
        let calls = sent.judgement_calls;
        check_count("judgement_calls", 0..=MOST_JUDGEMENT_CALLS, calls.len())?;
        let mut judgement_calls = Vec::with_capacity(calls.len());
        for call in calls {
            let call = JudgementCall::try_from(call)?;
            if judgement_calls.contains(&call) {
                let field = "judgement_calls";
                return Err(Malformed::Twice { field });
            }
            judgement_calls.push(call);
        }
        Ok(Self {
            risk_level: risk_level.ok_or(Malformed::Unspecified {
                field: "risk_level",
            })?,
            sensitive_areas: areas(&sent.sensitive_areas)?,
            custom_sensitive_areas: custom_areas(sent.custom_sensitive_areas)?,
            judgement_calls,
            touches_interface: sent.touches_interface,
        })
    }
}

impl From<ChangeValues> for worker::ChangeValues {
    fn from(values: ChangeValues) -> Self {
        let areas = values.sensitive_areas.into_iter();
        let calls = values.judgement_calls.into_iter();
        Self {
            risk_level: worker::RiskLevel::from(values.risk_level).into(),
            sensitive_areas: areas
                .map(|area| worker::SensitiveArea::from(area).into())
                .collect(),
            custom_sensitive_areas: values.custom_sensitive_areas.into_iter().collect(),
            judgement_calls: calls
                .map(|call| worker::JudgementCall {
                    kind: worker::JudgementCallKind::from(call.kind).into(),
                    chosen: call.chosen,
                    rejected: call.rejected,
                })
                .collect(),
            touches_interface: values.touches_interface,
        }
    }
}

impl From<ChangeValues> for host::ChangeValues {
    fn from(values: ChangeValues) -> Self {
        let areas = values.sensitive_areas.into_iter();
        let calls = values.judgement_calls.into_iter();
        Self {
            risk_level: host::RiskLevel::from(values.risk_level).into(),
            sensitive_areas: areas
                .map(|area| host::SensitiveArea::from(area).into())
                .collect(),
            custom_sensitive_areas: values.custom_sensitive_areas.into_iter().collect(),
            judgement_calls: calls
                .map(|call| host::JudgementCall {
                    kind: host::JudgementCallKind::from(call.kind).into(),
                    chosen: call.chosen,
                    rejected: call.rejected,
                })
                .collect(),
            touches_interface: values.touches_interface,
        }
    }
}

fn areas(sent: &[i32]) -> Result<BTreeSet<SensitiveArea>, Malformed> {
    let field = "sensitive_areas";
    let mut areas = BTreeSet::new();
    for &area in sent {
        let area = worker::SensitiveArea::try_from(area).ok();
        let area = area.and_then(SensitiveArea::from_worker);
        if !areas.insert(area.ok_or(Malformed::Unspecified { field })?) {
            return Err(Malformed::Twice { field });
        }
    }
    Ok(areas)
}

fn custom_areas(sent: Vec<String>) -> Result<BTreeSet<String>, Malformed> {
    let field = "custom_sensitive_areas";
    check_count(field, 0..=MOST_CUSTOM_AREAS, sent.len())?;
    let mut areas = BTreeSet::new();
    for name in sent {
        let is_custom = has_the_shape_of_a_name(&name, LONGEST_AREA_NAME)
            && SensitiveArea::from_str(&name).is_err();
        if !is_custom {
            return Err(Malformed::CustomArea);
        }
        if !areas.insert(name) {
            return Err(Malformed::Twice { field });
        }
    }
    Ok(areas)
}

/// A Change as a plan has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedChange {
    /// What it is named by.
    pub key: ChangeKey,
    /// What is declared about it.
    pub values: ChangeValues,
}

impl TryFrom<worker::PlannedChange> for PlannedChange {
    type Error = Malformed;

    fn try_from(sent: worker::PlannedChange) -> Result<Self, Malformed> {
        let key = ChangeKey::from_field("key", sent.key)?;
        match sent.values.unwrap_or_default().try_into() {
            Ok(values) => Ok(Self { key, values }),
            Err(reason) => Err(Malformed::InChange {
                key,
                reason: Box::new(reason),
            }),
        }
    }
}

pub fn planned_changes(sent: Vec<worker::PlannedChange>) -> Result<Vec<PlannedChange>, Malformed> {
    check_count("changes", CHANGES_OF_A_PLAN, sent.len())?;
    let mut changes: Vec<PlannedChange> = Vec::with_capacity(sent.len());
    for change in sent {
        let change = PlannedChange::try_from(change)?;
        if changes.iter().any(|other| other.key == change.key) {
            return Err(Malformed::InChange {
                key: change.key,
                reason: Box::new(Malformed::Twice { field: "key" }),
            });
        }
        changes.push(change);
    }
    Ok(changes)
}

/// Values that a Worker adds to a Change between Moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedValues {
    /// Its Risk Level from now on.
    pub risk_level: Option<RiskLevel>,
    /// Sensitive Areas of the fixed list.
    pub sensitive_areas: BTreeSet<SensitiveArea>,
    /// The names of Sensitive Areas outside that list.
    pub custom_sensitive_areas: BTreeSet<String>,
    /// A Judgement Call.
    pub judgement_call: Option<JudgementCall>,
    /// Whether it is to be marked as touching the interface.
    pub touches_interface: bool,
}

/// What a Worker declares about one Change. Only the checked conversion makes one. Two that are
/// equal are the same call made twice.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewDeclaration {
    /// The Task.
    pub task: TaskId,
    /// The Change.
    pub change: ChangeKey,
    /// What to add: at least one value.
    pub added: AddedValues,
}

impl TryFrom<DeclareRequest> for NewDeclaration {
    type Error = Malformed;

    fn try_from(request: DeclareRequest) -> Result<Self, Malformed> {
        let unspecified = Malformed::Unspecified {
            field: "risk_level",
        };
        let risk_level = request
            .risk_level
            .map(|_| RiskLevel::from_worker(request.risk_level()).ok_or(unspecified))
            .transpose()?;
        let added = AddedValues {
            risk_level,
            sensitive_areas: areas(&request.sensitive_areas)?,
            custom_sensitive_areas: custom_areas(request.custom_sensitive_areas)?,
            judgement_call: request
                .judgement_call
                .map(JudgementCall::try_from)
                .transpose()?,
            touches_interface: request.touches_interface,
        };
        let adds_something = added.risk_level.is_some()
            || !added.sensitive_areas.is_empty()
            || !added.custom_sensitive_areas.is_empty()
            || added.judgement_call.is_some()
            || added.touches_interface;
        if !adds_something {
            return Err(Malformed::NothingDeclared);
        }
        Ok(Self {
            task: TaskId(request.task_id),
            change: ChangeKey::from_field("change", request.change)?,
            added,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(number: usize) -> worker::JudgementCall {
        worker::JudgementCall {
            kind: worker::JudgementCallKind::Design.into(),
            chosen: format!("A table for each kind, {number}"),
            rejected: "One table".into(),
        }
    }

    fn values() -> worker::ChangeValues {
        worker::ChangeValues {
            risk_level: worker::RiskLevel::Medium.into(),
            sensitive_areas: vec![
                worker::SensitiveArea::Money.into(),
                worker::SensitiveArea::AccessControl.into(),
            ],
            custom_sensitive_areas: vec!["tax-rules".into()],
            judgement_calls: vec![call(1)],
            touches_interface: true,
        }
    }

    fn planned(key: &str) -> worker::PlannedChange {
        worker::PlannedChange {
            key: key.into(),
            values: Some(values()),
        }
    }

    fn refused(change: impl FnOnce(&mut worker::ChangeValues)) -> Malformed {
        let mut values = values();
        change(&mut values);
        let sent = worker::PlannedChange {
            key: "api".into(),
            values: Some(values),
        };
        match planned_changes(vec![sent]).unwrap_err() {
            Malformed::InChange { key, reason } => {
                assert_eq!(key.as_str(), "api");
                *reason
            }
            malformed => panic!("{malformed}"),
        }
    }

    fn names(count: usize) -> Vec<String> {
        (0..count).map(|number| format!("area-{number}")).collect()
    }

    #[test]
    fn a_change_is_kept_as_it_was_declared() {
        let changes = planned_changes(vec![planned("schema"), planned("api")]).unwrap();
        let keys: Vec<_> = changes.iter().map(|change| change.key.as_str()).collect();
        assert_eq!(keys, ["schema", "api"]);
        let expected = ChangeValues {
            risk_level: RiskLevel::Medium,
            sensitive_areas: [SensitiveArea::AccessControl, SensitiveArea::Money].into(),
            custom_sensitive_areas: ["tax-rules".into()].into(),
            judgement_calls: vec![JudgementCall {
                kind: JudgementCallKind::Design,
                chosen: "A table for each kind, 1".into(),
                rejected: "One table".into(),
            }],
            touches_interface: true,
        };
        assert_eq!(changes[0].values, expected);
        assert_eq!(planned_changes(vec![]), Ok(vec![]));
    }

    #[test]
    fn a_key_is_a_letter_and_up_to_31_letters_digits_and_hyphens() {
        for key in ["a", "api-2", &"k".repeat(32)] {
            assert_eq!(
                planned_changes(vec![planned(key)]).unwrap()[0].key.as_str(),
                key
            );
        }
        let field = "key";
        for key in ["", "2-api", "-api", "Api", "a b", "a_b", &"k".repeat(33)] {
            let refused = planned_changes(vec![planned(key)]);
            assert_eq!(refused, Err(Malformed::ChangeKey { field }), "{key}");
        }
    }

    #[test]
    fn a_plan_holds_at_most_12_changes_and_no_key_twice() {
        let changes = |count| (0..count).map(|number| planned(&format!("c{number}")));
        assert_eq!(planned_changes(changes(12).collect()).unwrap().len(), 12);
        let too_many = Malformed::Count {
            field: "changes",
            least: 0,
            most: 12,
            found: 13,
        };
        assert_eq!(planned_changes(changes(13).collect()), Err(too_many));
        let twice = planned_changes(vec![planned("a"), planned("b"), planned("a")]);
        let reason = Malformed::Twice { field: "key" };
        let key = ChangeKey("a".into());
        let expected = Malformed::InChange {
            key,
            reason: Box::new(reason),
        };
        assert_eq!(twice, Err(expected));
    }

    #[test]
    fn a_risk_level_and_an_area_are_ones_of_their_lists() {
        for level in [0, 4] {
            let refused = refused(|values| values.risk_level = level);
            assert_eq!(refused.field(), "risk_level");
        }
        let field = "sensitive_areas";
        for area in [0, 13] {
            let refused = refused(|values| values.sensitive_areas.push(area));
            assert_eq!(refused, Malformed::Unspecified { field });
        }
        let twice = refused(|values| values.sensitive_areas = vec![3, 3]);
        assert_eq!(twice, Malformed::Twice { field });
        let no_values = worker::PlannedChange {
            key: "a".into(),
            values: None,
        };
        let refused = planned_changes(vec![no_values]).unwrap_err();
        assert_eq!(refused.field(), "risk_level");
        for &word in SensitiveArea::WORDS {
            assert_eq!(word.parse().map(SensitiveArea::as_str), Ok(word));
        }
        for &word in JudgementCallKind::WORDS {
            assert_eq!(word.parse().map(JudgementCallKind::as_str), Ok(word));
        }
    }

    #[test]
    fn a_custom_area_is_a_name_that_is_not_on_the_list() {
        let mut most = values();
        most.custom_sensitive_areas = names(7);
        most.custom_sensitive_areas.push("a".repeat(48));
        assert!(ChangeValues::try_from(most).is_ok());
        for name in ["", "Tax", "tax rules", "money", &"a".repeat(49)] {
            let refused = refused(|values| values.custom_sensitive_areas = vec![name.into()]);
            assert_eq!(refused, Malformed::CustomArea, "{name}");
        }
        let field = "custom_sensitive_areas";
        let twice = refused(|values| values.custom_sensitive_areas = vec!["a".into(); 2]);
        assert_eq!(twice, Malformed::Twice { field });
        let too_many = refused(|values| values.custom_sensitive_areas = names(9));
        assert!(matches!(too_many, Malformed::Count { found: 9, .. }));
    }

    #[test]
    fn a_judgement_call_is_two_sentences_of_one_line_each() {
        let mut most = values();
        most.judgement_calls = (0..8).map(call).collect();
        most.judgement_calls[0].chosen = "é".repeat(250);
        assert!(ChangeValues::try_from(most).is_ok());
        let too_many = refused(|values| values.judgement_calls = (0..9).map(call).collect());
        assert!(matches!(too_many, Malformed::Count { found: 9, .. }));
        let twice = refused(|values| values.judgement_calls = vec![call(1); 2]);
        assert_eq!(twice.field(), "judgement_calls");
        let no_kind = refused(|values| values.judgement_calls[0].kind = 0);
        assert_eq!(no_kind, Malformed::Unspecified { field: "kind" });
        for text in ["", " \t", "a\nb", "a\tb", "\u{1b}[2J", &"x".repeat(501)] {
            let chosen = refused(|values| values.judgement_calls[0].chosen = text.into());
            assert_eq!(chosen.field(), "chosen", "{text:?}");
            let rejected = refused(|values| values.judgement_calls[0].rejected = text.into());
            assert_eq!(rejected.field(), "rejected", "{text:?}");
        }
    }

    fn declared(change: impl FnOnce(&mut DeclareRequest)) -> Result<NewDeclaration, Malformed> {
        let mut request = DeclareRequest {
            task_id: 7,
            change: "api".into(),
            ..Default::default()
        };
        change(&mut request);
        request.try_into()
    }

    #[test]
    fn a_declaration_adds_at_least_one_value() {
        assert_eq!(declared(|_| ()), Err(Malformed::NothingDeclared));
        let interface = declared(|request| request.touches_interface = true).unwrap();
        assert_eq!(interface.task, TaskId(7));
        assert_eq!(interface.change.as_str(), "api");
        let level = |level| declared(|request| request.risk_level = Some(level));
        assert_eq!(level(3).unwrap().added.risk_level, Some(RiskLevel::High));
        for unknown in [0, 4] {
            assert_eq!(level(unknown).unwrap_err().field(), "risk_level");
        }
        assert!(declared(|request| request.sensitive_areas = vec![1]).is_ok());
        assert!(declared(|request| request.custom_sensitive_areas = names(1)).is_ok());
        assert!(declared(|request| request.judgement_call = Some(call(1))).is_ok());
        let no_key = declared(|request| {
            request.touches_interface = true;
            request.change = String::new();
        });
        assert_eq!(no_key, Err(Malformed::ChangeKey { field: "change" }));
    }

    #[test]
    fn values_are_added_and_never_taken_away() {
        let before = ChangeValues::try_from(values()).unwrap();
        let add = |change: &dyn Fn(&mut DeclareRequest)| {
            before.with(&declared(|request| change(request)).unwrap().added)
        };
        let nothing_new = add(&|request| {
            request.risk_level = Some(2);
            request.sensitive_areas = vec![1];
            request.custom_sensitive_areas = vec!["tax-rules".into()];
            request.judgement_call = Some(call(1));
            request.touches_interface = true;
        });
        assert_eq!(nothing_new.as_ref(), Ok(&before));
        let lowered = add(&|request| request.risk_level = Some(1));
        assert_eq!(lowered, Err(RefusalReason::RiskLowered));

        let after = add(&|request| {
            request.risk_level = Some(3);
            request.sensitive_areas = vec![5];
            request.custom_sensitive_areas = names(7);
            request.judgement_call = Some(call(2));
        });
        let after = after.unwrap();
        assert_eq!(after.risk_level, RiskLevel::High);
        assert_eq!(after.sensitive_areas.len(), 3);
        assert_eq!(after.custom_sensitive_areas.len(), 8);
        assert_eq!(after.judgement_calls.len(), 2);
        assert!(after.touches_interface);
        let too_many = add(&|request| request.custom_sensitive_areas = names(8));
        assert_eq!(too_many, Err(RefusalReason::TooManySensitiveAreas));

        let mut full = before.clone();
        for number in 2..=8 {
            let added = declared(|request| request.judgement_call = Some(call(number)));
            full = full.with(&added.unwrap().added).unwrap();
        }
        let ninth = declared(|request| request.judgement_call = Some(call(9))).unwrap();
        let refused = full.with(&ninth.added);
        assert_eq!(refused, Err(RefusalReason::TooManyJudgementCalls));
    }
}

use brig_proto::worker::{ChangeValues, JudgementCall};

const MOST_OF_A_CHANGE: usize = 8;
const LONGEST_SENTENCE: usize = 500;
const AREAS: std::ops::RangeInclusive<i32> = 1..=12;
const LISTED: [&str; 12] = [
    "access-control",
    "security-controls",
    "money",
    "release-pipeline",
    "deployment",
    "unasked-scripts",
    "new-dependencies",
    "database-schema",
    "messages-to-people",
    "personal-data",
    "agent-rules",
    "weakened-verification",
];

pub fn is_name(text: &str, longest: usize) -> bool {
    let mut characters = text.chars();
    text.len() <= longest
        && characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase())
        && characters.all(|each| each.is_ascii_lowercase() || each.is_ascii_digit() || each == '-')
}

pub fn has_one_twice<T: PartialEq>(all: &[T]) -> bool {
    all.iter()
        .enumerate()
        .any(|(place, one)| all.iter().skip(place + 1).any(|other| other == one))
}

pub fn are_values(sent: &ChangeValues) -> bool {
    let custom = &sent.custom_sensitive_areas;
    (1..=3).contains(&sent.risk_level)
        && sent.sensitive_areas.iter().all(|area| AREAS.contains(area))
        && !has_one_twice(&sent.sensitive_areas)
        && custom.len() <= MOST_OF_A_CHANGE
        && custom
            .iter()
            .all(|name| is_name(name, 48) && !LISTED.contains(&name.as_str()))
        && !has_one_twice(custom)
        && sent.judgement_calls.len() <= MOST_OF_A_CHANGE
        && sent.judgement_calls.iter().all(is_judgement_call)
        && !has_one_twice(&sent.judgement_calls)
}

fn is_judgement_call(call: &JudgementCall) -> bool {
    (1..=2).contains(&call.kind) && is_sentence(&call.chosen) && is_sentence(&call.rejected)
}

fn is_sentence(text: &str) -> bool {
    text.len() <= LONGEST_SENTENCE
        && !text.chars().all(char::is_whitespace)
        && !text.chars().any(char::is_control)
}

pub fn sorted(mut values: ChangeValues) -> ChangeValues {
    values.sensitive_areas.sort_unstable();
    values.custom_sensitive_areas.sort_unstable();
    values
}

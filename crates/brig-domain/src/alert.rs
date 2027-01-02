use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;

use crate::hidden::without_hidden;
use crate::{Cause, ChangeValues, JudgementCallKind, SensitiveArea, WorkerName};

const BETWEEN_PARTS: &str = " · ";
const CUT_OFF: char = '…';
const LONGEST_TITLE_OF_A_TASK: usize = 80;
const LONGEST_BODY: usize = 240;
const BETWEEN_CAUSES: &str = ", ";
const MOST_CAUSES_NAMED: usize = 3;
const NOTIFY_SEND: &str = "notify-send";

/// What an Alert tells the Operator. It holds only what the host side wrote: nothing a Worker said
/// has a place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alert {
    /// A Task waits for the Operator's review.
    ReviewNeeded {
        /// The Worker.
        worker: WorkerName,
        /// The title of the Task it holds.
        task_title: String,
        /// Why the Operator has to review it.
        causes: BTreeSet<NamedCause>,
    },
    /// A Worker says that it is stuck.
    WorkerStuck {
        /// The Worker.
        worker: WorkerName,
        /// The title of the Task it holds.
        task_title: String,
    },
    /// A Worker that holds a Task is silent.
    WorkerSilent {
        /// The Worker.
        worker: WorkerName,
        /// The title of the Task it holds.
        task_title: String,
        /// After how many minutes a Worker counts as silent.
        silent_after_minutes: u32,
    },
    /// A call on a Worker's port came without that Worker's token.
    TokenCheckFailed {
        /// The Worker whose port it is.
        worker: WorkerName,
    },
    /// The sample that the Operator asked for.
    Sample,
}

/// The label of a Watched Path as an Alert shows it. Labels are in the order of their characters
/// without regard to case, and those that differ in case alone have capitals first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShownLabel {
    without_case: String,
    text: String,
}

impl From<&str> for ShownLabel {
    fn from(label: &str) -> Self {
        let label = without_hidden(label);
        let text = match label.trim() {
            "" => "a Watched Path",
            label => label,
        };
        Self {
            without_case: text.to_lowercase(),
            text: text.into(),
        }
    }
}

/// A cause for the Operator's review as an Alert names it. They are in the order an Alert names
/// them in. Only a Watched Path's label is a text, and the Operator wrote it or Brig has it: what a
/// Worker declared is here by its kind alone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum NamedCause {
    /// The Risk Level of a Change is high.
    HighRisk,
    /// A Change touches a Sensitive Area of the fixed list.
    SensitiveArea(SensitiveArea),
    /// A Change touches a Sensitive Area that its repository's own instructions define.
    RepositoryDefinedArea,
    /// A Judgement Call of this kind was made in a Change.
    JudgementCall(JudgementCallKind),
    /// A Change does not meet a criterion it should.
    CriterionNotMet,
    /// A blocking finding on a Change is still open.
    FindingOpen,
    /// A Change used all its rounds.
    RoundsExhausted,
    /// A Watched Path with this label matched a file of a Change.
    WatchedPath(ShownLabel),
    /// The Task was sent back before.
    SentBack,
    /// A later Move dropped an approval of the Task.
    ApprovalDropped,
    /// The base of the lowest Change could not be checked.
    BaseNotChecked,
    /// A Change is not through.
    NotThrough,
}

impl NamedCause {
    /// The causes of one Verdict, each once, from what was declared about every Change of its Task,
    /// the dropped ones too, and the labels of the Watched Paths that matched any of them.
    pub fn all_of(
        causes: impl IntoIterator<Item = Cause>,
        declared: &[ChangeValues],
        labels: &[String],
    ) -> BTreeSet<Self> {
        let mut named = BTreeSet::new();
        for cause in causes {
            match cause {
                Cause::HighRisk => named.extend([Self::HighRisk]),
                Cause::SensitiveArea => {
                    for values in declared {
                        let areas = values.sensitive_areas.iter().copied();
                        named.extend(areas.map(Self::SensitiveArea));
                        if !values.custom_sensitive_areas.is_empty() {
                            named.insert(Self::RepositoryDefinedArea);
                        }
                    }
                }
                Cause::JudgementCall => {
                    let calls = declared.iter().flat_map(|values| &values.judgement_calls);
                    named.extend(calls.map(|call| Self::JudgementCall(call.kind)));
                }
                Cause::CriterionNotMet => named.extend([Self::CriterionNotMet]),
                Cause::FindingOpen => named.extend([Self::FindingOpen]),
                Cause::RoundsExhausted => named.extend([Self::RoundsExhausted]),
                Cause::WatchedPath => {
                    named.extend(
                        labels
                            .iter()
                            .map(|label| Self::WatchedPath(label.as_str().into())),
                    );
                }
                Cause::SentBack => named.extend([Self::SentBack]),
                Cause::ApprovalDropped => named.extend([Self::ApprovalDropped]),
                Cause::NotThrough => named.extend([Self::NotThrough]),
                Cause::BaseNotChecked => named.extend([Self::BaseNotChecked]),
            }
        }
        named
    }

    fn in_words(&self) -> &str {
        match self {
            Self::HighRisk => "a high Risk Level",
            Self::SensitiveArea(area) => area.name(),
            Self::RepositoryDefinedArea => "a repository-defined Sensitive Area",
            Self::JudgementCall(JudgementCallKind::Product) => "a product Judgement Call",
            Self::JudgementCall(JudgementCallKind::Design) => "a design Judgement Call",
            Self::CriterionNotMet => "a criterion not met",
            Self::FindingOpen => "a blocking finding left open",
            Self::RoundsExhausted => "rounds exhausted",
            Self::WatchedPath(label) => &label.text,
            Self::SentBack => "sent back before",
            Self::ApprovalDropped => "an approval was dropped",
            Self::NotThrough => "a Change is not through",
            Self::BaseNotChecked => "a base could not be checked",
        }
    }
}

impl Alert {
    /// Its title, which is never cut.
    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::ReviewNeeded { .. } => "Brig: review needed",
            Self::WorkerStuck { .. } => "Brig: Worker stuck",
            Self::WorkerSilent { .. } => "Brig: Worker silent",
            Self::TokenCheckFailed { .. } => "Brig: token check failed",
            Self::Sample => "Brig: sample Alert",
        }
    }

    /// Its body: one line of at most 240 characters. It never starts with `-`, so no command takes
    /// it for an option. Of the causes for a review it names three, or fewer when three do not fit,
    /// and says how many more there are. Only the label of a Watched Path is cut to make room.
    #[must_use]
    pub fn body(&self) -> String {
        match self {
            Self::ReviewNeeded {
                worker,
                task_title,
                causes,
            } => body_of_a_review(worker, &cut_title(task_title), names_of(causes)),
            Self::WorkerStuck { worker, task_title } => {
                body_of([worker.as_str(), &cut_title(task_title)])
            }
            Self::WorkerSilent {
                worker,
                task_title,
                silent_after_minutes,
            } => {
                let silence = format!("no check-in for {silent_after_minutes} minutes");
                body_of([worker.as_str(), &cut_title(task_title), &silence])
            }
            Self::TokenCheckFailed { worker } => body_of([worker.as_str()]),
            Self::Sample => body_of(["This is how an Alert reaches you"]),
        }
    }

    /// Its body as `program` needs it, for the Operator to read what [`body`](Self::body) gives.
    /// `notify-send` reads escapes that start with a backslash, and the desktop that it tells
    /// reads markup, so both are escaped for it. Any other program gets the body as it is.
    #[must_use]
    pub fn body_for(&self, program: &str) -> String {
        let body = self.body();
        if Path::new(program).file_name() != Some(OsStr::new(NOTIFY_SEND)) {
            return body;
        }
        let mut escaped = String::with_capacity(body.len());
        for letter in body.chars() {
            match letter {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\\' => escaped.push_str(r"\\"),
                _ => escaped.push(letter),
            }
        }
        escaped
    }
}

fn cut_title(title: &str) -> String {
    cut(&without_hidden(title), LONGEST_TITLE_OF_A_TASK)
}

fn names_of(causes: &BTreeSet<NamedCause>) -> Vec<String> {
    let mut names = Vec::with_capacity(causes.len());
    for name in causes.iter().map(NamedCause::in_words) {
        if !names.iter().any(|named| named == name) {
            names.push(name.into());
        }
    }
    names
}

fn body_of_a_review(worker: &WorkerName, title: &str, mut names: Vec<String>) -> String {
    let naming = |names: &[String], most| joined(&[worker.as_str(), title, &first_of(names, most)]);
    for most in (2..=MOST_CAUSES_NAMED).rev() {
        let body = naming(&names, most);
        if body.chars().count() <= LONGEST_BODY {
            return body;
        }
    }
    let length = naming(&names, 1).chars().count();
    if let Some(name) = names.first_mut() {
        let too_many = length.saturating_sub(LONGEST_BODY);
        *name = cut(name, name.chars().count().saturating_sub(too_many));
    }
    naming(&names, 1)
}

fn first_of(names: &[String], most: usize) -> String {
    let (shown, left) = names.split_at(most.min(names.len()));
    let shown = shown.join(BETWEEN_CAUSES);
    if left.is_empty() {
        shown
    } else {
        format!("{shown}{BETWEEN_CAUSES}and {} more", left.len())
    }
}

fn body_of<const PARTS: usize>(parts: [&str; PARTS]) -> String {
    cut(&joined(&parts), LONGEST_BODY)
}

fn joined(parts: &[impl AsRef<str>]) -> String {
    let parts: Vec<_> = parts
        .iter()
        .map(|part| without_hidden(part.as_ref()))
        .collect();
    let parts: Vec<_> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(BETWEEN_PARTS)
}

fn cut(text: &str, longest: usize) -> String {
    if text.chars().count() <= longest {
        return text.into();
    }
    let kept: String = text.chars().take(longest.saturating_sub(1)).collect();
    let mut kept: String = kept.trim_end().into();
    kept.push(CUT_OFF);
    kept
}

#[cfg(test)]
mod tests {
    use proptest::collection::{btree_set, vec};
    use proptest::prelude::*;
    use proptest::sample::select;

    use super::*;
    use crate::{JudgementCall, RiskLevel};

    const EVERY_AREA: [SensitiveArea; 12] = [
        SensitiveArea::AccessControl,
        SensitiveArea::SecurityControls,
        SensitiveArea::Money,
        SensitiveArea::ReleasePipeline,
        SensitiveArea::Deployment,
        SensitiveArea::UnaskedScripts,
        SensitiveArea::NewDependencies,
        SensitiveArea::DatabaseSchema,
        SensitiveArea::MessagesToPeople,
        SensitiveArea::PersonalData,
        SensitiveArea::AgentRules,
        SensitiveArea::WeakenedVerification,
    ];
    const EVERY_CAUSE: [Cause; 11] = [
        Cause::BaseNotChecked,
        Cause::ApprovalDropped,
        Cause::SentBack,
        Cause::NotThrough,
        Cause::WatchedPath,
        Cause::RoundsExhausted,
        Cause::FindingOpen,
        Cause::CriterionNotMet,
        Cause::JudgementCall,
        Cause::SensitiveArea,
        Cause::HighRisk,
    ];

    fn declared(
        sensitive_areas: impl IntoIterator<Item = SensitiveArea>,
        custom: impl IntoIterator<Item = String>,
        calls: impl IntoIterator<Item = (JudgementCallKind, String)>,
    ) -> ChangeValues {
        let calls = calls.into_iter().map(|(kind, text)| JudgementCall {
            kind,
            chosen: text.clone(),
            rejected: text,
        });
        ChangeValues {
            risk_level: RiskLevel::Low,
            sensitive_areas: sensitive_areas.into_iter().collect(),
            custom_sensitive_areas: custom.into_iter().collect(),
            judgement_calls: calls.collect(),
            touches_interface: false,
        }
    }

    fn review(worker: &str, title: &str, causes: BTreeSet<NamedCause>) -> Alert {
        Alert::ReviewNeeded {
            worker: worker.parse().unwrap(),
            task_title: title.into(),
            causes,
        }
    }

    fn of_labels(labels: &[&str]) -> BTreeSet<NamedCause> {
        let labels: Vec<_> = labels.iter().map(|&label| label.into()).collect();
        NamedCause::all_of([Cause::WatchedPath], &[], &labels)
    }

    #[test]
    fn every_cause_is_named_in_the_order_of_the_spec_and_in_no_word_of_the_worker() {
        let call = |kind| (kind, "Mallory".to_owned());
        let values = [
            declared(
                [SensitiveArea::WeakenedVerification, SensitiveArea::Money],
                ["mallory-a".into(), "mallory-b".into()],
                [
                    call(JudgementCallKind::Design),
                    call(JudgementCallKind::Product),
                ],
            ),
            declared(
                [SensitiveArea::AccessControl, SensitiveArea::Money],
                ["mallory-c".into()],
                [call(JudgementCallKind::Design)],
            ),
        ];
        let label = || "Ask Grace".to_owned();
        let labels = [label(), "Money".into(), label(), "\u{200b}".into()];
        let causes = NamedCause::all_of(EVERY_CAUSE, &values, &labels);
        let expected = [
            "a high Risk Level",
            "Access control",
            "Money",
            "Weakened verification",
            "a repository-defined Sensitive Area",
            "a product Judgement Call",
            "a design Judgement Call",
            "a criterion not met",
            "a blocking finding left open",
            "rounds exhausted",
            "a Watched Path",
            "Ask Grace",
            "sent back before",
            "an approval was dropped",
            "a base could not be checked",
            "a Change is not through",
        ];
        assert_eq!(names_of(&causes), expected);
        for cause in EVERY_CAUSE {
            let named = NamedCause::all_of([cause], &values, &labels);
            assert!(!named.is_empty() && named.is_subset(&causes), "{cause:?}");
        }
        assert_eq!(NamedCause::all_of([], &values, &labels), [].into());
    }

    #[test]
    fn three_causes_are_named_and_the_others_counted() {
        for (labels, named) in [
            (&["a"][..], "a"),
            (&["a", "b", "c"], "a, b, c"),
            (&["a", "b", "c", "d"], "a, b, c, and 1 more"),
            (&["e", "d", "c", "b", "a"], "a, b, c, and 2 more"),
            (&["a", "a ", " a", "b", "c"], "a, b, c"),
            (
                &["Zebra", "éclair", "apple", "Banana"],
                "apple, Banana, Zebra, and 1 more",
            ),
            (&["b", "a", "B", "\u{200b}A"], "A, a, B, and 1 more"),
        ] {
            let alert = review("api-2", "Cache the answers", of_labels(labels));
            assert_eq!(alert.title(), "Brig: review needed");
            let body = format!("api-2 · Cache the answers · {named}");
            assert_eq!(alert.body(), body);
        }
        assert_eq!(review("api-2", "Cache", [].into()).body(), "api-2 · Cache");
    }

    #[test]
    fn causes_that_do_not_fit_are_counted_and_the_label_of_the_last_one_is_cut() {
        let (worker, title) = ("w".repeat(48), "t".repeat(81));
        let start = format!("{worker} · {}…", "t".repeat(79));
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|letter| letter.repeat(48));
        let two = review(&worker, &title, of_labels(&[&a, &b, &c]));
        assert_eq!(two.body(), format!("{start} · {a}, and 2 more"));
        let short = review("w", &title, of_labels(&[&a, &b, &c, &d]));
        let short_start = format!("w · {}…", "t".repeat(79));
        assert_eq!(
            short.body(),
            format!("{short_start} · {a}, {b}, and 2 more")
        );
        let long = ["<", "=", ">"].map(|letter| letter.repeat(100));
        let long = review(&worker, &title, of_labels(&long.each_ref().map(|it| &**it)));
        let body = format!("{start} · {}…, and 2 more", "<".repeat(93));
        assert_eq!(long.body(), body);
        assert_eq!(body.chars().count(), LONGEST_BODY);
        let escaped = format!("{start} · {}…, and 2 more", "&lt;".repeat(93));
        assert_eq!(long.body_for("notify-send"), escaped);
    }

    fn stuck(title: &str) -> Alert {
        Alert::WorkerStuck {
            worker: "api-2".parse().unwrap(),
            task_title: title.into(),
        }
    }

    #[test]
    fn each_says_what_the_spec_says() {
        let worker = || "api-2".parse().unwrap();
        let task_title = || "Cache the answers".to_owned();
        let silent = Alert::WorkerSilent {
            worker: worker(),
            task_title: task_title(),
            silent_after_minutes: 20,
        };
        for (alert, title, body) in [
            (
                stuck("Cache the answers"),
                "Brig: Worker stuck",
                "api-2 · Cache the answers",
            ),
            (
                silent,
                "Brig: Worker silent",
                "api-2 · Cache the answers · no check-in for 20 minutes",
            ),
            (
                Alert::TokenCheckFailed { worker: worker() },
                "Brig: token check failed",
                "api-2",
            ),
            (
                Alert::Sample,
                "Brig: sample Alert",
                "This is how an Alert reaches you",
            ),
        ] {
            assert_eq!((alert.title(), alert.body().as_str()), (title, body));
        }
    }

    #[test]
    fn a_title_is_cut_by_characters_and_not_by_bytes() {
        let whole = "é".repeat(80);
        assert_eq!(stuck(&whole).body(), format!("api-2 · {whole}"));
        let long = "é".repeat(81);
        let cut = format!("api-2 · {}…", "é".repeat(79));
        assert_eq!(stuck(&long).body(), cut);
        let hidden = format!("{}\u{200b}\u{7}", "é".repeat(80));
        assert_eq!(stuck(&hidden).body(), format!("api-2 · {whole}"));
    }

    #[test]
    fn what_is_hidden_or_turns_the_text_around_is_taken_out_and_the_rest_stays() {
        let title = "Fix\n \u{202e}<b>\u{200b}{body}\u{1b}[1m \u{26a0}\u{fe0f} $(x) `y` %s\0";
        let body = "api-2 · Fix <b>{body}[1m \u{26a0}\u{fe0f} $(x) `y` %s";
        assert_eq!(stuck(title).body(), body);
        assert_eq!(stuck("\u{200b}\u{2066}").body(), "api-2");
    }

    #[test]
    fn a_body_that_is_too_long_is_cut_as_a_whole() {
        assert_eq!(body_of(["é".repeat(240).as_str()]), "é".repeat(240));
        let body = body_of(["a", "é".repeat(237).as_str()]);
        assert_eq!(body, format!("a · {}…", "é".repeat(235)));
    }

    #[test]
    fn notify_send_gets_what_it_turns_back_into_the_text() {
        let alert = stuck(r"Strip \n & \342\200\256 from Vec<String> &#8238;");
        let escaped = r"api-2 · Strip \\n &amp; \\342\\200\\256 from Vec&lt;String&gt; &amp;#8238;";
        for program in ["notify-send", "/usr/bin/notify-send"] {
            assert_eq!(alert.body_for(program), escaped);
        }
        for program in ["osascript", "/opt/notify-send/tell", "notify-send.sh", ""] {
            assert_eq!(alert.body_for(program), alert.body());
        }
        let long = stuck(&"<".repeat(81)).body_for("notify-send");
        assert_eq!(long, format!("api-2 · {}…", "&lt;".repeat(79)));
    }

    fn read_by_notify_send(body: &str) -> String {
        let mut read = String::new();
        let mut letters = body.chars();
        while let Some(letter) = letters.next() {
            if letter == '\\' {
                assert_eq!(letters.next(), Some('\\'));
            }
            read.push(letter);
        }
        read
    }

    fn read_as_markup(body: &str) -> String {
        assert!(!body.contains(['<', '>']));
        let mut parts = body.split('&');
        let mut read: String = parts.next().unwrap_or_default().into();
        for part in parts {
            let (entity, rest) = part.split_once(';').unwrap();
            read.push(match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                _ => panic!("&{entity};"),
            });
            read.push_str(rest);
        }
        read
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        #[test]
        fn whatever_the_title_the_text_keeps_its_shape(
            worker in "[a-z][a-z0-9-]{0,47}",
            title in prop_oneof![
                any::<String>(),
                r"[-{}a-z\\<>&;#0-9\u{300}\u{1f600}\u{202e}\u{200b} é·…]{0,200}",
                "\\PC{60,120}",
            ],
            silent_after_minutes in 10_u32..,
        ) {
            let name: WorkerName = worker.parse().unwrap();
            let alerts = [
                Alert::WorkerStuck { worker: name.clone(), task_title: title.clone() },
                Alert::WorkerSilent {
                    worker: name.clone(),
                    task_title: title.clone(),
                    silent_after_minutes,
                },
                Alert::TokenCheckFailed { worker: name },
            ];
            for alert in alerts {
                let (heading, body) = (alert.title(), alert.body());
                prop_assert!(heading.starts_with("Brig: "));
                prop_assert!(body.chars().count() <= LONGEST_BODY);
                prop_assert!(!body.contains(char::is_control));
                let sent = alert.body_for("notify-send");
                prop_assert_eq!(&read_as_markup(&read_by_notify_send(&sent)), &body);
                prop_assert_eq!(&alert.body_for("osascript"), &body);
                prop_assert_eq!(&without_hidden(&body), &body);
                let rest = body.strip_prefix(&worker);
                prop_assert!(rest.is_some(), "{}", body);
                let rest = rest.unwrap_or_default();
                let rest = match alert {
                    Alert::WorkerSilent { .. } => {
                        let end = format!(" · no check-in for {silent_after_minutes} minutes");
                        let rest = rest.strip_suffix(&end);
                        prop_assert!(rest.is_some(), "{}", body);
                        rest.unwrap_or_default()
                    }
                    _ => rest,
                };
                if matches!(alert, Alert::TokenCheckFailed { .. }) || rest.is_empty() {
                    prop_assert_eq!(rest, "");
                    continue;
                }
                let shown = rest.strip_prefix(" · ");
                prop_assert!(shown.is_some(), "{}", body);
                let shown = shown.unwrap_or_default();
                prop_assert!(shown.chars().count() <= LONGEST_TITLE_OF_A_TASK);
                let whole = without_hidden(&title);
                let is_whole = shown == whole.trim();
                let is_cut = shown.strip_suffix(CUT_OFF).is_some_and(|start| {
                    whole.chars().count() > LONGEST_TITLE_OF_A_TASK
                        && whole.trim_start().starts_with(start)
                });
                prop_assert!(is_whole || is_cut, "{:?} of {:?}", shown, whole);
            }
        }

        #[test]
        fn whatever_the_causes_an_alert_names_or_counts_each_and_quotes_no_worker(
            worker in "[a-y][a-y0-9-]{0,47}",
            title in r"[-{}a-y\\<>&;#\u{1f600}\u{202e}\u{200b} é·…]{0,120}",
            causes in vec(select(&EVERY_CAUSE[..]), 0..40),
            values in vec(
                (
                    btree_set(select(&EVERY_AREA[..]), 0..12),
                    btree_set("z[a-z0-9-]{0,47}", 0..8),
                    vec((select(vec![JudgementCallKind::Product, JudgementCallKind::Design]),
                        "Z\\PC{0,40}"), 0..8),
                ),
                0..6,
            ),
            labels in vec(
                prop_oneof![
                    r"[a-y\\<>&;,·\u{1f600}\u{202e}\u{200b} é…]{1,100}",
                    select(&EVERY_AREA[..]).prop_map(|area| area.name().into()),
                ],
                0..12,
            ),
        ) {
            let values: Vec<_> = values
                .into_iter()
                .map(|(areas, custom, calls)| declared(areas, custom, calls))
                .collect();
            let causes = NamedCause::all_of(causes, &values, &labels);
            let names = names_of(&causes);
            let alert = review(&worker, &title, causes);
            let body = alert.body();
            prop_assert!(body.chars().count() <= LONGEST_BODY);
            prop_assert!(!body.contains(['z', 'Z']), "{}", body);
            prop_assert_eq!(&without_hidden(&body), &body);
            let sent = alert.body_for("notify-send");
            prop_assert_eq!(&read_as_markup(&read_by_notify_send(&sent)), &body);
            let start = body_of([worker.as_str(), &cut_title(&title)]);
            let shown = body.strip_prefix(&start);
            prop_assert!(shown.is_some(), "{}", body);
            let shown = shown.unwrap_or_default();
            if names.is_empty() {
                prop_assert_eq!(shown, "");
                return Ok(());
            }
            let shown = shown.strip_prefix(BETWEEN_PARTS).unwrap_or_default();
            let most = names.len().min(MOST_CAUSES_NAMED);
            let named = (1..=most).rev().find_map(|count| {
                let left = names.len() - count;
                let end = if left == 0 { String::new() } else { format!(", and {left} more") };
                let named = names[..count].join(", ");
                let shown = shown.strip_suffix(&end)?;
                let is_cut = count == 1
                    && shown.strip_suffix(CUT_OFF).is_some_and(|start| named.starts_with(start));
                (shown == named || is_cut).then_some((count, is_cut && shown != named))
            });
            prop_assert!(named.is_some(), "{:?} of {:?}", shown, names);
            let (count, is_cut) = named.unwrap_or_default();
            if is_cut {
                prop_assert!(body.chars().count() > LONGEST_BODY - 10, "{}", body);
            } else if count < most {
                let next: usize = names[count].chars().count();
                prop_assert!(body.chars().count() + next + 15 > LONGEST_BODY, "{}", body);
            }
        }
    }
}

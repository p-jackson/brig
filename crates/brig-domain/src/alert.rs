use std::ffi::OsStr;
use std::path::Path;

use crate::WorkerName;
use crate::hidden::without_hidden;

const BETWEEN_PARTS: &str = " · ";
const CUT_OFF: char = '…';
const LONGEST_TITLE_OF_A_TASK: usize = 80;
const LONGEST_BODY: usize = 240;
const NOTIFY_SEND: &str = "notify-send";

/// What an Alert tells the Operator. It holds only what the host side wrote: nothing a Worker said
/// has a place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alert {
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

impl Alert {
    /// Its title, which is never cut.
    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::WorkerStuck { .. } => "Brig: Worker stuck",
            Self::WorkerSilent { .. } => "Brig: Worker silent",
            Self::TokenCheckFailed { .. } => "Brig: token check failed",
            Self::Sample => "Brig: sample Alert",
        }
    }

    /// Its body: one line of at most 240 characters. It never starts with `-`, so no command takes
    /// it for an option.
    #[must_use]
    pub fn body(&self) -> String {
        match self {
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

fn body_of<const PARTS: usize>(parts: [&str; PARTS]) -> String {
    let parts = parts.map(without_hidden);
    let parts: Vec<_> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    cut(&parts.join(BETWEEN_PARTS), LONGEST_BODY)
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
    use proptest::prelude::*;

    use super::*;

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
    }
}

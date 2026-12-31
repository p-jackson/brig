use std::fmt;

use brig_proto::host::{AddGuidanceRequest, ListFollowUpsRequest};
use brig_proto::worker::{self, AddAttachmentRequest};
use sha2::{Digest, Sha256};

use crate::text::plain_text;
use crate::words::words;
use crate::{ChangeKey, Malformed, ProjectName, TaskId};

/// The number of an Attachment, which no other Attachment has on any Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AttachmentId(pub i64);

impl fmt::Display for AttachmentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// What kind of document an Attachment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentLabel {
    /// What the Worker means to do.
    Plan,
    /// What a report Task was made for.
    Report,
    /// Further work the Worker noticed.
    FollowUp,
    /// What the host side tells the Task's Worker outside a Decision.
    Guidance,
    /// What shows that a Change meets each criterion.
    Evidence,
    /// What a Worker ran to check a Change, and what came of it.
    Checks,
    /// What one reviewer of a Self-review found.
    SelfReview,
    /// Why a Worker recommends what its Verdict says.
    VerdictReasons,
    /// What the Operator wants revised, given when a Task is sent back.
    Feedback,
}

words!(AttachmentLabel {
    Plan = "plan",
    Report = "report",
    FollowUp = "follow-up",
    Guidance = "guidance",
    Evidence = "evidence",
    Checks = "checks",
    SelfReview = "self-review",
    VerdictReasons = "verdict-reasons",
    Feedback = "feedback",
});

/// An Attachment a Worker adds. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewAttachment {
    /// The Task it is added to.
    pub task: TaskId,
    /// What kind of document it is.
    pub label: AttachmentLabel,
    /// The Change it is about. None when it is about the whole Task.
    pub change: Option<ChangeKey>,
    /// The text, exactly as it was sent.
    pub text: String,
}

impl NewAttachment {
    /// Checks a request against the most bytes a text may hold. Nothing is cut or changed.
    pub fn checked(request: AddAttachmentRequest, most_bytes: u32) -> Result<Self, Malformed> {
        let label = match request.label() {
            worker::AttachmentLabel::Unspecified => {
                return Err(Malformed::Unspecified { field: "label" });
            }
            worker::AttachmentLabel::Plan => AttachmentLabel::Plan,
            worker::AttachmentLabel::Report => AttachmentLabel::Report,
            worker::AttachmentLabel::FollowUp => AttachmentLabel::FollowUp,
            worker::AttachmentLabel::Evidence => AttachmentLabel::Evidence,
            worker::AttachmentLabel::Checks => AttachmentLabel::Checks,
            worker::AttachmentLabel::SelfReview => AttachmentLabel::SelfReview,
            worker::AttachmentLabel::VerdictReasons => AttachmentLabel::VerdictReasons,
            worker::AttachmentLabel::Guidance | worker::AttachmentLabel::Feedback => {
                return Err(Malformed::LabelNotTaken);
            }
        };
        let change = request
            .change
            .map(|key| ChangeKey::from_field("change", key))
            .transpose()?;
        let text = plain_text("text", request.text, most_bytes)?;
        Ok(Self {
            task: TaskId(request.task_id),
            label,
            change,
            text,
        })
    }

    /// The SHA-256 hash of the text, by which the same text is known when it is sent again.
    #[must_use]
    pub fn text_hash(&self) -> [u8; 32] {
        Sha256::digest(&self.text).into()
    }
}

/// Which Follow-ups to list. The default is every one that is not dealt with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FollowUpFilter {
    /// Leaves out the Follow-ups on the Tasks of every other Project.
    pub project: Option<ProjectName>,
    /// Whether the ones that are dealt with are listed too.
    pub includes_dealt_with: bool,
}

impl TryFrom<ListFollowUpsRequest> for FollowUpFilter {
    type Error = Malformed;

    fn try_from(request: ListFollowUpsRequest) -> Result<Self, Malformed> {
        let project = request
            .project
            .map(|name| ProjectName::from_field("project", &name))
            .transpose()?;
        Ok(Self {
            project,
            includes_dealt_with: request.includes_dealt_with,
        })
    }
}

/// An Attachment labelled guidance that the host side adds. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewGuidance {
    /// The Task it is added to.
    pub task: TaskId,
    /// The text, exactly as it was sent.
    pub text: String,
}

impl NewGuidance {
    /// Checks a request against the most bytes a text may hold. Nothing is cut or changed.
    pub fn checked(request: AddGuidanceRequest, most_bytes: u32) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.id),
            text: plain_text("text", request.text, most_bytes)?,
        })
    }

    /// The SHA-256 hash of the text.
    #[must_use]
    pub fn text_hash(&self) -> [u8; 32] {
        Sha256::digest(&self.text).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: u32 = 65_536;

    fn checked(text: &str) -> Result<NewAttachment, Malformed> {
        let request = AddAttachmentRequest {
            task_id: 1,
            label: worker::AttachmentLabel::Report.into(),
            text: text.into(),
            change: None,
        };
        NewAttachment::checked(request, MOST)
    }

    #[test]
    fn a_text_is_kept_as_it_was_sent() {
        let longest = "é".repeat(32_768);
        for text in ["x", " # A\n\n\t- <b>1</b>\n ", &longest] {
            let expected = NewAttachment {
                task: TaskId(1),
                label: AttachmentLabel::Report,
                change: None,
                text: text.into(),
            };
            assert_eq!(checked(text), Ok(expected));
        }
    }

    #[test]
    fn a_text_over_its_cap_is_refused_and_not_cut() {
        for text in ["x".repeat(65_537), "é".repeat(32_769)] {
            let expected = Malformed::TextTooLong {
                field: "text",
                most: MOST,
                found: text.len(),
            };
            assert_eq!(checked(&text), Err(expected));
        }
    }

    #[test]
    fn a_text_is_neither_blank_nor_anything_but_text() {
        let field = "text";
        for text in ["", " ", "\n\t\n"] {
            assert_eq!(
                checked(text),
                Err(Malformed::BlankText { field }),
                "{text:?}"
            );
        }
        let refused = Err(Malformed::ControlCharacter { field });
        for text in ["a\0", "a\r\n", "\u{1b}[2J", "a\u{7f}", "a\u{9b}2J"] {
            assert_eq!(checked(text), refused, "{text:?}");
        }
    }

    #[test]
    fn the_change_it_is_about_is_named_by_a_key() {
        let checked = |change: Option<&str>| {
            let request = AddAttachmentRequest {
                task_id: 1,
                label: worker::AttachmentLabel::Report.into(),
                text: "x".into(),
                change: change.map(Into::into),
            };
            let checked = NewAttachment::checked(request, MOST)?;
            Ok(checked.change.map(|key| key.to_string()))
        };
        for change in [None, Some("api")] {
            assert_eq!(checked(change), Ok(change.map(Into::into)));
        }
        for change in ["", "Api"] {
            let field = "change";
            assert_eq!(checked(Some(change)), Err(Malformed::ChangeKey { field }));
        }
    }

    #[test]
    fn guidance_is_held_to_the_rules_of_any_attachment() {
        let checked = |text: &str| {
            let text = text.into();
            NewGuidance::checked(AddGuidanceRequest { id: 7, text }, MOST)
        };
        let longest = "é".repeat(32_768);
        for text in ["- Use the\n\tsecond one\n", &longest] {
            let expected = NewGuidance {
                task: TaskId(7),
                text: text.into(),
            };
            assert_eq!(checked(text), Ok(expected));
        }
        let field = "text";
        let too_long = Malformed::TextTooLong {
            field,
            most: MOST,
            found: 65_537,
        };
        for (text, refused) in [
            (&*"x".repeat(65_537), too_long),
            (" \n", Malformed::BlankText { field }),
            ("\u{1b}[2J", Malformed::ControlCharacter { field }),
        ] {
            assert_eq!(checked(text), Err(refused));
        }
    }

    #[test]
    fn a_label_is_one_of_the_known_ones() {
        for label in [0, 99] {
            let request = AddAttachmentRequest {
                task_id: 1,
                label,
                text: "x".into(),
                change: None,
            };
            let field = "label";
            assert_eq!(
                NewAttachment::checked(request, MOST),
                Err(Malformed::Unspecified { field })
            );
        }
        for of_the_host_side in [
            worker::AttachmentLabel::Guidance,
            worker::AttachmentLabel::Feedback,
        ] {
            let request = AddAttachmentRequest {
                task_id: 1,
                label: of_the_host_side.into(),
                text: "x".into(),
                change: None,
            };
            let refused = NewAttachment::checked(request, MOST);
            assert_eq!(refused, Err(Malformed::LabelNotTaken));
        }
        for &word in AttachmentLabel::WORDS {
            assert_eq!(word.parse().map(AttachmentLabel::as_str), Ok(word));
        }
    }
}

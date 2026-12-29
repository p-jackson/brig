use std::fmt;

use brig_proto::worker::{self, AddAttachmentRequest};
use sha2::{Digest, Sha256};

use crate::words::words;
use crate::{Malformed, TaskId};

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
}

words!(AttachmentLabel {
    Plan = "plan",
    Report = "report",
});

/// An Attachment a Worker adds. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewAttachment {
    /// The Task it is added to.
    pub task: TaskId,
    /// What kind of document it is.
    pub label: AttachmentLabel,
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
        };
        let text = request.text;
        if u32::try_from(text.len()).map_or(true, |found| found > most_bytes) {
            return Err(Malformed::TextTooLong {
                most: most_bytes,
                found: text.len(),
            });
        }
        if text.trim().is_empty() {
            return Err(Malformed::BlankText);
        }
        if text
            .contains(|character: char| character.is_control() && !matches!(character, '\n' | '\t'))
        {
            return Err(Malformed::ControlCharacter);
        }
        Ok(Self {
            task: TaskId(request.task_id),
            label,
            text,
        })
    }

    /// The SHA-256 hash of the text, by which the same text is known when it is sent again.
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
                text: text.into(),
            };
            assert_eq!(checked(text), Ok(expected));
        }
    }

    #[test]
    fn a_text_over_its_cap_is_refused_and_not_cut() {
        for text in ["x".repeat(65_537), "é".repeat(32_769)] {
            let expected = Malformed::TextTooLong {
                most: MOST,
                found: text.len(),
            };
            assert_eq!(checked(&text), Err(expected));
        }
    }

    #[test]
    fn a_text_is_neither_blank_nor_anything_but_text() {
        for text in ["", " ", "\n\t\n"] {
            assert_eq!(checked(text), Err(Malformed::BlankText), "{text:?}");
        }
        for text in ["a\0", "a\r\n", "\u{1b}[2J", "a\u{7f}", "a\u{9b}2J"] {
            assert_eq!(checked(text), Err(Malformed::ControlCharacter), "{text:?}");
        }
    }

    #[test]
    fn a_label_is_one_of_the_known_ones() {
        for label in [0, 99] {
            let request = AddAttachmentRequest {
                task_id: 1,
                label,
                text: "x".into(),
            };
            let field = "label";
            assert_eq!(
                NewAttachment::checked(request, MOST),
                Err(Malformed::Unspecified { field })
            );
        }
        for &word in AttachmentLabel::WORDS {
            assert_eq!(word.parse().map(AttachmentLabel::as_str), Ok(word));
        }
    }
}

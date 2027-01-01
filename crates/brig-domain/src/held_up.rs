use std::fmt;
use std::str::FromStr;

use crate::ClaimId;

/// What holds a Worker up under a Claim: one time of being stuck, one silence, or both. Two that
/// are equal are the same time, not only the same kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeldUp {
    /// The number of the stuck reason that the time of being stuck began with. None while the
    /// Worker is not stuck.
    pub stuck: Option<i64>,
    /// The last check-in before the silence, in milliseconds since the Unix epoch. None while the
    /// Worker is not silent.
    pub silent_since_ms: Option<i64>,
}

impl HeldUp {
    /// Whether any of this still holds the Worker up.
    #[must_use]
    pub fn still_stands(self, now: Self) -> bool {
        let is_still_stuck = self.stuck.is_some() && self.stuck == now.stuck;
        let is_still_silent =
            self.silent_since_ms.is_some() && self.silent_since_ms == now.silent_since_ms;
        is_still_stuck || is_still_silent
    }

    /// Whether nothing holds the Worker up.
    #[must_use]
    pub fn is_nothing(self) -> bool {
        self == Self::default()
    }
}

/// A Claim together with what held its Worker up, as a page showed them. It is written as three
/// numbers with dots between them, of which the last two may be left empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownClaim {
    /// The Claim.
    pub id: ClaimId,
    /// What held its Worker up.
    pub held_up: HeldUp,
}

impl fmt::Display for ShownClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.id)?;
        for number in [self.held_up.stuck, self.held_up.silent_since_ms] {
            formatter.write_str(".")?;
            if let Some(number) = number {
                write!(formatter, "{number}")?;
            }
        }
        Ok(())
    }
}

/// A text that is no [`ShownClaim`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is not a Claim with what held its Worker up")]
pub struct NotAShownClaim;

impl FromStr for ShownClaim {
    type Err = NotAShownClaim;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let number = |text: &str| text.parse().map_err(|_| NotAShownClaim);
        let optional = |text: &str| (!text.is_empty()).then(|| number(text)).transpose();
        let mut parts = text.splitn(3, '.');
        let (Some(id), Some(stuck), Some(silent)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(NotAShownClaim);
        };
        Ok(Self {
            id: ClaimId(number(id)?),
            held_up: HeldUp {
                stuck: optional(stuck)?,
                silent_since_ms: optional(silent)?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn held_up(stuck: Option<i64>, silent_since_ms: Option<i64>) -> HeldUp {
        HeldUp {
            stuck,
            silent_since_ms,
        }
    }

    #[test]
    fn a_shown_claim_is_read_back_as_it_was_written() {
        for (text, held_up) in [
            ("5..", held_up(None, None)),
            ("5.12.", held_up(Some(12), None)),
            ("5..900000", held_up(None, Some(900_000))),
            ("5.12.-7", held_up(Some(12), Some(-7))),
        ] {
            let shown = ShownClaim {
                id: ClaimId(5),
                held_up,
            };
            assert_eq!(shown.to_string(), text);
            assert_eq!(text.parse(), Ok(shown));
        }
        for text in ["", "5", "5.1", ".1.2", "5.a.", "5.1.2.3", "5. 1."] {
            assert_eq!(text.parse::<ShownClaim>(), Err(NotAShownClaim), "{text}");
        }
    }

    #[test]
    fn what_was_shown_stands_while_one_of_it_does() {
        let both = held_up(Some(1), Some(10));
        for (shown, now, stands) in [
            (both, both, true),
            (both, held_up(Some(1), None), true),
            (both, held_up(None, Some(10)), true),
            (both, held_up(Some(2), Some(11)), false),
            (held_up(Some(1), None), held_up(Some(1), Some(10)), true),
            (held_up(None, Some(10)), held_up(Some(1), None), false),
            (held_up(Some(1), None), HeldUp::default(), false),
            (HeldUp::default(), HeldUp::default(), false),
            (HeldUp::default(), both, false),
        ] {
            assert_eq!(shown.still_stands(now), stands, "{shown:?} {now:?}");
        }
    }
}

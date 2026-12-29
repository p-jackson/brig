use std::fmt::{self, Debug, Formatter};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// The secret a Worker shows with every call. Its `Debug` form does not give it away.
#[derive(Clone)]
pub struct WorkerToken(String);

impl WorkerToken {
    /// The token made of these bits, which must come from the operating system's random source.
    #[must_use]
    pub fn from_random_bits(bits: [u8; 32]) -> Self {
        let digits = bits.iter().flat_map(|byte| [byte >> 4, byte & 0xf]);
        Self(
            digits
                .filter_map(|digit| char::from_digit(digit.into(), 16))
                .collect(),
        )
    }

    /// The token as its Worker holds it: 64 lower-case hex digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What the Coordinator keeps of the token.
    #[must_use]
    pub fn hash(&self) -> TokenHash {
        TokenHash::of(self.0.as_bytes())
    }
}

impl Debug for WorkerToken {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("WorkerToken(..)")
    }
}

/// The SHA-256 hash of a [`WorkerToken`].
#[derive(Debug, Clone)]
pub struct TokenHash([u8; 32]);

impl TokenHash {
    /// A hash that was stored.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The hash as it is stored.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Whether a call with these `authorization` headers shows the token this is the hash of.
    ///
    /// There must be exactly one header: `Bearer`, one space and the token. The compare takes constant time.
    #[must_use]
    pub fn admits<'a>(&self, authorizations: impl IntoIterator<Item = &'a [u8]>) -> bool {
        let mut authorizations = authorizations.into_iter();
        let (Some(authorization), None) = (authorizations.next(), authorizations.next()) else {
            return false;
        };
        authorization
            .strip_prefix(b"Bearer ")
            .is_some_and(|shown| self.matches(shown))
    }

    fn matches(&self, shown: &[u8]) -> bool {
        Self::of(shown).0.ct_eq(&self.0).into()
    }

    fn of(token: &[u8]) -> Self {
        Self(Sha256::digest(token).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_its_bits_in_hex() {
        let mut bits = [0; 32];
        bits[0] = 0xab;
        bits[31] = 1;
        let token = WorkerToken::from_random_bits(bits);
        assert_eq!(token.as_str(), format!("ab{}01", "00".repeat(30)));
    }

    #[test]
    fn the_hash_is_sha_256() {
        let abc = TokenHash::of(b"abc");
        assert_eq!(abc.as_bytes()[..4], [0xba, 0x78, 0x16, 0xbf]);
        assert_eq!(abc.as_bytes()[28..], [0xf2, 0x00, 0x15, 0xad]);
    }

    #[test]
    fn only_the_token_itself_matches_its_stored_hash() {
        let token = WorkerToken::from_random_bits([0xab; 32]);
        let stored = TokenHash::from_bytes(*token.hash().as_bytes());
        assert!(stored.matches(token.as_str().as_bytes()));
        let another = WorkerToken::from_random_bits([8; 32]);
        for shown in [
            &b""[..],
            another.as_str().as_bytes(),
            token.as_str().to_uppercase().as_bytes(),
            &token.as_str().as_bytes()[..63],
            stored.as_bytes(),
        ] {
            assert!(!stored.matches(shown), "{shown:?}");
        }
    }

    #[test]
    fn a_call_is_admitted_by_exactly_one_bearer_header_with_the_token() {
        let token = WorkerToken::from_random_bits([0xab; 32]);
        let digits = token.as_str();
        let right = format!("Bearer {digits}");
        let admits = |authorizations: &[&str]| {
            token
                .hash()
                .admits(authorizations.iter().map(|shown| shown.as_bytes()))
        };
        assert!(admits(&[&right]));
        for authorizations in [
            &[][..],
            &[""],
            &["Bearer "],
            &[digits],
            &[&format!("bearer {digits}")],
            &[&format!("Bearer  {digits}")],
            &[&format!("{right} ")],
            &[&right, &right],
            &[&right, ""],
            &["", &right],
        ] {
            assert!(!admits(authorizations), "{authorizations:?}");
        }
    }

    #[test]
    fn debug_output_does_not_hold_the_token() {
        let token = WorkerToken::from_random_bits([7; 32]);
        assert_eq!(format!("{token:?}"), "WorkerToken(..)");
    }
}

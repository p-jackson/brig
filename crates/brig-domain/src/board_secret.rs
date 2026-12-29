use std::fmt::{self, Debug, Formatter};

use sha2::{Digest, Sha256};

use crate::hex;

/// The secret in a one-time link to the board, or the one a browser shows for its board session.
/// Its `Debug` form does not give it away.
#[derive(Clone)]
pub struct BoardSecret(String);

impl BoardSecret {
    /// The secret made of these bits, which must come from the operating system's random source.
    #[must_use]
    pub fn from_random_bits(bits: [u8; 32]) -> Self {
        Self(hex::digits(bits))
    }

    /// The secret as a browser holds it: 64 lower-case hex digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What the Coordinator keeps of the secret.
    #[must_use]
    pub fn hash(&self) -> BoardSecretHash {
        BoardSecretHash::of(&self.0)
    }
}

impl Debug for BoardSecret {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("BoardSecret(..)")
    }
}

/// The SHA-256 hash of a [`BoardSecret`], or of what a browser showed in place of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardSecretHash([u8; 32]);

impl BoardSecretHash {
    /// The hash of what a browser showed.
    #[must_use]
    pub fn of(shown: &str) -> Self {
        Self(Sha256::digest(shown).into())
    }

    /// The hash as it is stored.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_its_bits_in_hex_and_only_it_has_its_hash() {
        let mut bits = [0; 32];
        bits[0] = 0xab;
        bits[31] = 1;
        let secret = BoardSecret::from_random_bits(bits);
        let digits = format!("ab{}01", "00".repeat(30));
        assert_eq!(secret.as_str(), digits);
        assert_eq!(BoardSecretHash::of(&digits), secret.hash());
        for shown in ["", &digits.to_uppercase(), &digits[..63]] {
            assert_ne!(BoardSecretHash::of(shown), secret.hash(), "{shown}");
        }
    }

    #[test]
    fn debug_output_does_not_hold_the_secret() {
        let secret = BoardSecret::from_random_bits([7; 32]);
        assert_eq!(format!("{secret:?}"), "BoardSecret(..)");
    }
}

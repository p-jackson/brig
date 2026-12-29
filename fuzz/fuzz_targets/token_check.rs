#![no_main]

use brig_domain::WorkerToken;
use libfuzzer_sys::arbitrary::{self, Arbitrary};
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Call<'a> {
    token_bits: [u8; 32],
    authorizations: Vec<Edit<'a>>,
}

#[derive(Debug, Arbitrary)]
struct Edit<'a> {
    start: u8,
    removed: u8,
    inserted: &'a [u8],
}

impl Edit<'_> {
    fn apply(&self, text: &[u8]) -> Vec<u8> {
        let (before, rest) = text.split_at(text.len().min(self.start.into()));
        let (_, after) = rest.split_at(rest.len().min(self.removed.into()));
        [before, self.inserted, after].concat()
    }
}

fuzz_target!(|call: Call| {
    let token = WorkerToken::from_random_bits(call.token_bits);
    let right = format!("Bearer {}", token.as_str()).into_bytes();
    let authorizations: Vec<Vec<u8>> = call
        .authorizations
        .iter()
        .map(|edit| edit.apply(&right))
        .collect();
    let admitted = token
        .hash()
        .admits(authorizations.iter().map(Vec::as_slice));
    assert_eq!(admitted, authorizations == [right]);
});

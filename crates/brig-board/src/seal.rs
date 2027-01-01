use std::fmt::Write;

use brig_domain::{DecisionKind, TaskId, VerdictId};
use sha2::{Digest, Sha256};
use topcoat::context::{Cx, context};

use crate::session::secret_of_the_session;

#[derive(Clone)]
pub struct Seals([u8; 32]);

impl Seals {
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret)?;
        Ok(Self(secret))
    }

    pub fn of(&self, session: &str, kind: DecisionKind, task: TaskId, of: VerdictId) -> String {
        let sealed = format!("{session} {} {task} {of}", kind.as_str());
        let seal = Sha256::new().chain_update(self.0).chain_update(sealed);
        let mut digits = String::new();
        for byte in seal.finalize() {
            let _ = write!(digits, "{byte:02x}");
        }
        digits
    }
}

pub fn seal_of(cx: &Cx, kind: DecisionKind, task: TaskId, verdict: VerdictId) -> String {
    let seals: &Seals = context(cx);
    seals.of(secret_of_the_session(cx), kind, task, verdict)
}

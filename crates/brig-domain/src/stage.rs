use crate::words::words;

/// A step in a Worker's progress through a claimed Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Working out what to do. Every Claim starts here.
    Plan,
    /// Finding out what the report will say.
    Investigate,
    /// Building a Change.
    Implement,
    /// Running the repository's checks on a Change.
    Checks,
    /// Reviewing a Change.
    SelfReview,
    /// Recommending what to do with the Changes, which are all through.
    Verdict,
    /// Opening the pull requests, which the accepted Verdict recommended.
    Open,
}

words!(Stage {
    Plan = "plan",
    Investigate = "investigate",
    Implement = "implement",
    Checks = "checks",
    SelfReview = "self-review",
    Verdict = "verdict",
    Open = "open",
});

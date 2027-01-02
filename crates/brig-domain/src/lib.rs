//! Everything pure that decides: domain types, the checked conversion from wire messages, validators and the markdown renderer. No I/O.

mod alert;
mod attachment;
mod attribution;
mod batch;
mod board_secret;
mod change;
mod commit;
mod decision;
mod duration;
mod edit;
mod held_up;
mod hex;
mod hidden;
mod history;
mod malformed;
mod markdown;
mod marks;
mod matched_files;
mod moves;
mod name;
mod progress;
mod project;
mod pull_request;
mod reason;
mod refusal;
mod repository;
mod review;
mod split;
mod stage;
mod task;
mod text;
mod ticket;
mod usage;
mod usage_in_words;
mod verdict;
mod waiting;
mod watched_path;
mod web_address;
mod words;
mod worker;
mod worker_token;

pub use alert::{Alert, NamedCause, ShownLabel};
pub use attachment::{AttachmentId, AttachmentLabel, FollowUpFilter, NewAttachment, NewGuidance};
pub use attribution::{
    AcceptedMove, ClaimInTime, ClaimsOfWorker, CoordinatorRun, Downtime, MissedUsage,
    ModelAndEffort, ReviewsInUsage, Spent, SpentOn, UsageLine, UsageOfClaim, UsagePlace,
    most_to_name,
};
pub use batch::{NewTasks, TaskKey};
pub use board_secret::{BoardSecret, BoardSecretHash};
pub use change::{
    AddedValues, ChangeKey, ChangeValues, JudgementCall, JudgementCallKind, NewDeclaration,
    PlannedChange, SensitiveArea,
};
pub use commit::{CommitId, NotACommitId};
pub use decision::{DecisionKind, NewApproval, NewRejection, NewSendBack, VerdictId};
pub use duration::in_words;
pub use edit::{NewValue, TaskEdit, TaskFields};
pub use held_up::{HeldUp, NotAShownClaim, ShownClaim};
pub use hidden::with_hidden_shown;
pub use history::HistoryFilter;
pub use malformed::Malformed;
pub use markdown::{RenderedMarkdown, summary_line, unformatted};
pub use marks::{Examination, Outcome};
pub use matched_files::{MOST_FILES_NAMED, MatchedPath, cut_files};
pub use moves::{
    BuiltChange, CheckedChange, Move, MoveValues, NewMove, ReportedWork, ReviewedChange,
};
pub use name::NotAName;
pub use progress::{ChangeProgress, ChecksRound, LastVerdict, Progress, RecordedCommits, Review};
pub use project::{ProjectName, ProjectRename};
pub use pull_request::{
    BranchName, NotABranchName, NotAPullRequestUrl, PullRequest, PullRequestUrl,
};
pub use reason::TaskAndReason;
pub use refusal::{RefusalGroup, RefusalRowKind};
pub use repository::{GitHubRepository, NewRepository, RepositoryEdit, RepositoryName};
pub use review::{ChecksResult, GivenReview, ReviewResult, Reviewer};
pub use split::{DroppedChange, revised_by};
pub use stage::Stage;
pub use task::{
    ClaimId, LONGEST_DESCRIPTION, NewTask, Priority, RiskLevel, TaskEnd, TaskFilter, TaskId,
    TaskKind, TaskState,
};
pub use ticket::{LinearWorkspace, NotALinearWorkspace, NotATicket, Ticket};
pub use usage::{Usage, UsageFilter, UsageRow};
pub use usage_in_words::{
    claim_in_words, in_dollars, missed_usage_in_words, model_in_words, no_usage_in_words,
    rest_in_words, usage_line_in_words, usage_notes, usage_place_in_words,
};
pub use verdict::{
    Cause, CausesOfChange, ChangeInVerdict, ClaimMarks, CoveredCommit, CoveredCommits,
    GivenVerdict, Recommendation,
};
pub use waiting::{NewStuckReason, NewWait};
pub use watched_path::{
    DefaultWatchedPath, MOST_WATCHED_PATHS, NotAPattern, WatchedPath, WatchedPathEdit,
    WatchedPathMatch, WatchedPaths,
};
pub use web_address::WebAddress;
pub use words::NotAWord;
pub use worker::{
    NewWorker, PaneHold, UncheckedBaseWait, WorkStanding, WorkerName, WorkerRemoval, sandbox_name,
};
pub use worker_token::{TokenHash, WorkerToken};

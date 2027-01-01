use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use brig_proto::worker::{self, Refusal, RefusalReason};

use crate::change::CHANGES_OF_A_PLAN;
use crate::repository::is_on_github;
use crate::task::check_count;
use crate::ticket::number_of;
use crate::{ChangeKey, CommitId, CoveredCommits, GitHubRepository, Malformed, WebAddress};

pub const LONGEST_PULL_REQUEST_URL: usize = 300;
pub const LONGEST_BRANCH_NAME: usize = 200;
const BRANCHES: &str = "refs/heads/";

/// The address of a pull request on `github.com`, which has one shape and no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestUrl {
    repository: GitHubRepository,
    number: u32,
}

/// A text that is not the address of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a pull request URL is `https://github.com/<owner>/<repo>/pull/<number>` and nothing more, \
     in at most {LONGEST_PULL_REQUEST_URL} bytes"
)]
pub struct NotAPullRequestUrl;

impl PullRequestUrl {
    /// Whether it is in this Repository. GitHub tells no upper case from lower case in either name.
    #[must_use]
    pub fn is_in(&self, repository: &GitHubRepository) -> bool {
        let GitHubRepository { owner, name } = &self.repository;
        owner.eq_ignore_ascii_case(&repository.owner) && name.eq_ignore_ascii_case(&repository.name)
    }

    /// The pull request as `owner/repo#7`.
    #[must_use]
    pub fn in_short(&self) -> String {
        format!("{}#{}", self.repository, self.number)
    }

    /// Where it is read.
    #[must_use]
    pub fn address(&self) -> WebAddress {
        WebAddress::on_github(&self.repository, "pull", self.number)
    }

    fn is_that_of(&self, other: &Self) -> bool {
        self.number == other.number && self.is_in(&other.repository)
    }
}

impl FromStr for PullRequestUrl {
    type Err = NotAPullRequestUrl;

    fn from_str(text: &str) -> Result<Self, NotAPullRequestUrl> {
        let parts = || {
            let path = text.strip_prefix("https://github.com/")?;
            let (owner, rest) = path.split_once('/')?;
            let (name, number) = rest.split_once("/pull/")?;
            let is_one = text.len() <= LONGEST_PULL_REQUEST_URL && is_on_github(owner, name);
            let repository = GitHubRepository {
                owner: owner.into(),
                name: name.into(),
            };
            is_one.then_some((repository, number_of(number)?))
        };
        let (repository, number) = parts().ok_or(NotAPullRequestUrl)?;
        Ok(Self { repository, number })
    }
}

impl fmt::Display for PullRequestUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.address().as_str())
    }
}

/// The name of a branch, without `refs/heads/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchName(String);

/// Why a text is not the name of a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotABranchName {
    /// Git does not take it as one, or it is too long.
    #[error(
        "a branch name is 1 to {LONGEST_BRANCH_NAME} bytes that git takes as the name of a branch"
    )]
    Shape,
    /// It is the whole name of the branch's ref.
    #[error("a branch name is given without `{BRANCHES}`")]
    WholeRef,
}

impl BranchName {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for BranchName {
    type Err = NotABranchName;

    fn from_str(text: &str) -> Result<Self, NotABranchName> {
        if text.starts_with(BRANCHES) {
            return Err(NotABranchName::WholeRef);
        }
        let is_refused = |character: char| {
            character.is_control()
                || matches!(character, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        };
        let is_one = text.len() <= LONGEST_BRANCH_NAME
            && !matches!(text, "@" | "HEAD")
            && !text.starts_with('-')
            && !text.ends_with('.')
            && !text.contains("..")
            && !text.contains("@{")
            && !text.contains(is_refused)
            && text.split('/').all(is_part_of_a_branch_name);
        is_one
            .then(|| Self(text.into()))
            .ok_or(NotABranchName::Shape)
    }
}

fn is_part_of_a_branch_name(part: &str) -> bool {
    const LOCK: &str = ".lock";
    !part.is_empty() && !part.starts_with('.') && !part.ends_with(LOCK)
}

impl fmt::Display for BranchName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The pull request a Change became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    /// Its address.
    pub url: PullRequestUrl,
    /// The branch it is opened from.
    pub branch: BranchName,
    /// The commit that branch ends at.
    pub head: CommitId,
}

impl TryFrom<worker::OpenedChange> for PullRequest {
    type Error = Malformed;

    fn try_from(sent: worker::OpenedChange) -> Result<Self, Malformed> {
        let url = sent.url.parse();
        let branch = sent.branch.parse();
        Ok(Self {
            url: url.map_err(|NotAPullRequestUrl| Malformed::PullRequestUrl)?,
            branch: branch.map_err(Malformed::BranchName)?,
            head: CommitId::from_field("head", &sent.head)?,
        })
    }
}

pub fn opened_changes(
    sent: Vec<worker::OpenedChange>,
) -> Result<BTreeMap<ChangeKey, PullRequest>, Malformed> {
    let (_, most) = CHANGES_OF_A_PLAN.into_inner();
    check_count("changes", 1..=most, sent.len())?;
    let mut opened: BTreeMap<ChangeKey, PullRequest> = BTreeMap::new();
    for mut change in sent {
        let key = ChangeKey::from_field("change", std::mem::take(&mut change.change))?;
        let refused = |reason: Malformed| Malformed::InChange {
            key: key.clone(),
            reason: Box::new(reason),
        };
        let twice = |field| refused(Malformed::Twice { field });
        let pull_request = PullRequest::try_from(change).map_err(refused)?;
        if opened.contains_key(&key) {
            return Err(twice("change"));
        }
        for other in opened.values() {
            if other.url.is_that_of(&pull_request.url) {
                return Err(twice("url"));
            }
            if other.branch == pull_request.branch {
                return Err(twice("branch"));
            }
        }
        opened.insert(key, pull_request);
    }
    Ok(opened)
}

impl CoveredCommits {
    /// Whether these are the pull requests of its Changes, in this Repository and with its
    /// commits.
    pub fn allows(
        &self,
        opened: &BTreeMap<ChangeKey, PullRequest>,
        repository: &GitHubRepository,
    ) -> Result<(), Box<Refusal>> {
        let is_covered = |key: &&ChangeKey| {
            let mut covered = self.as_slice().iter();
            covered.any(|covered| covered.change == **key)
        };
        if let Some(unknown) = opened.keys().find(|key| !is_covered(key)) {
            let refusal = Refusal::from(RefusalReason::NoSuchChange).naming("change");
            return Err(refusal.of_change(unknown.as_str()).into());
        }
        for covered in self.as_slice() {
            let refused = |reason, field| {
                let refusal = Refusal::from(reason).naming(field);
                Err(refusal.of_change(covered.change.as_str()).into())
            };
            let Some(pull_request) = opened.get(&covered.change) else {
                return refused(RefusalReason::ChangeNotOpened, "changes");
            };
            if !pull_request.url.is_in(repository) {
                return refused(RefusalReason::PullRequestElsewhere, "url");
            }
            if covered.commit != pull_request.head {
                return refused(RefusalReason::HeadNotJudged, "head");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChangeInVerdict;

    const URL: &str = "https://github.com/ada/brig/pull/7";

    #[test]
    fn a_pull_request_url_has_one_shape() {
        let longest = format!(
            "https://github.com/{}/{}/pull/4294967295",
            "a".repeat(39),
            "b".repeat(100)
        );
        for text in [
            URL,
            "https://github.com/Some_Work/.github/pull/1",
            "https://github.com/ada/pull/pull/12",
            &longest,
        ] {
            let url = text.parse::<PullRequestUrl>();
            assert_eq!(url.map(|url| url.to_string()).as_deref(), Ok(text));
        }
        for text in [
            "",
            "https://github.com/ada/brig",
            "https://github.com/ada/brig/pull/",
            "https://github.com/ada/brig/pull/0",
            "https://github.com/ada/brig/pull/07",
            "https://github.com/ada/brig/pull/+7",
            "https://github.com/ada/brig/pull/4294967296",
            "https://github.com/ada/brig/pull/7/",
            "https://github.com/ada/brig/pull/7/files",
            "https://github.com/ada/brig/pull/7?a=b",
            "https://github.com/ada/brig/pull/7#a",
            "https://github.com/ada/brig/pull/7\n",
            " https://github.com/ada/brig/pull/7",
            "https://github.com/ada/brig/pulls/7",
            "https://github.com/ada/brig/issues/7",
            "https://github.com/ada/brig/more/pull/7",
            "https://github.com/ada//pull/7",
            "https://github.com//brig/pull/7",
            "https://github.com/ada/../pull/7",
            "https://github.com/ada/br%69g/pull/7",
            "https://github.com/ada/br\u{1b}[2Jig/pull/7",
            "https://github.com/ada/brig/pull/٧",
            "https://github.com:443/ada/brig/pull/7",
            "https://ada@github.com/ada/brig/pull/7",
            "https://github.com@example.com/ada/brig/pull/7",
            "https://github.com.example.com/ada/brig/pull/7",
            "https://www.github.com/ada/brig/pull/7",
            "https://GitHub.com/ada/brig/pull/7",
            "http://github.com/ada/brig/pull/7",
            "javascript:https://github.com/ada/brig/pull/7",
            "github.com/ada/brig/pull/7",
        ] {
            let url = text.parse::<PullRequestUrl>();
            assert_eq!(url, Err(NotAPullRequestUrl), "{text:?}");
        }
    }

    #[test]
    fn a_pull_request_in_short_says_where_its_address_leads() {
        let url: PullRequestUrl = URL.parse().unwrap();
        assert_eq!(url.in_short(), "ada/brig#7");
        let address = url.address();
        assert_eq!((address.as_str(), address.site()), (URL, "GitHub"));
    }

    #[test]
    fn a_pull_request_is_in_a_repository_in_whichever_case_it_is_written() {
        let of = |owner: &str, name: &str| GitHubRepository {
            owner: owner.into(),
            name: name.into(),
        };
        let url: PullRequestUrl = URL.parse().unwrap();
        for repository in [of("ada", "brig"), of("Ada", "BRIG")] {
            assert!(url.is_in(&repository));
        }
        for repository in [of("ada", "brig2"), of("grace", "brig"), of("brig", "ada")] {
            assert!(!url.is_in(&repository));
        }
    }

    #[test]
    fn a_branch_name_is_one_that_git_takes() {
        let longest = "a".repeat(LONGEST_BRANCH_NAME);
        for text in [
            "main",
            "ada/eng-12.schema",
            "a@b",
            "@a",
            "a/@",
            "a/-b",
            "head",
            "a/HEAD",
            "a.locked",
            "refs/heads",
            "refs/head/a",
            "heads/a",
            "a/refs/heads/b",
            "$(id)",
            "é",
            &longest,
        ] {
            let name = text.parse::<BranchName>();
            assert_eq!(name.as_ref().map(BranchName::as_str), Ok(text));
        }
        let too_long = format!("{longest}a");
        for text in [
            "",
            "@",
            "HEAD",
            "-a",
            "/a",
            "a/",
            "a//b",
            ".a",
            "a/.b",
            "a.",
            "a..b",
            "a.lock",
            "a.lock/b",
            "a@{b",
            "a b",
            "a\tb",
            "a\nb",
            "a\u{7f}",
            "a\u{9b}2J",
            "a\u{1b}[2J",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            &too_long,
        ] {
            let refused = text.parse::<BranchName>();
            assert_eq!(refused, Err(NotABranchName::Shape), "{text:?}");
        }
        for text in ["refs/heads/a", "refs/heads/", "refs/heads/refs/heads/a"] {
            let refused = text.parse::<BranchName>();
            assert_eq!(refused, Err(NotABranchName::WholeRef), "{text:?}");
        }
    }

    fn sent(change: &str, number: u32, branch: &str, digit: &str) -> worker::OpenedChange {
        worker::OpenedChange {
            change: change.into(),
            url: format!("https://github.com/ada/brig/pull/{number}"),
            branch: branch.into(),
            head: digit.repeat(40),
        }
    }

    fn refused(changes: Vec<worker::OpenedChange>) -> (String, Option<String>) {
        let refusal = Refusal::from(&opened_changes(changes).unwrap_err());
        (refusal.field.unwrap_or_default(), refusal.change)
    }

    #[test]
    fn each_change_has_a_pull_request_of_its_own() {
        let schema = sent("schema", 7, "schema", "a");
        let api = sent("api", 8, "api", "b");
        let opened = opened_changes(vec![schema.clone(), api.clone()]).unwrap();
        assert_eq!(opened, opened_changes(vec![api, schema.clone()]).unwrap());
        assert_eq!(refused(vec![]), ("changes".into(), None));
        let many = (1..=13).map(|number| {
            let key = format!("change-{number}");
            sent(&key, number, &key, "a")
        });
        assert_eq!(refused(many.collect()), ("changes".into(), None));

        let mut same_url = sent("api", 7, "api", "b");
        same_url.url = same_url.url.replace("ada", "Ada");
        for (other, field) in [
            (sent("schema", 8, "api", "b"), "change"),
            (same_url, "url"),
            (sent("api", 8, "schema", "b"), "branch"),
        ] {
            let expected = (field.into(), Some(other.change.clone()));
            assert_eq!(refused(vec![schema.clone(), other]), expected);
        }
        for (field, change) in [
            ("url", sent("schema", 0, "schema", "a")),
            ("branch", sent("schema", 7, "sch ema", "a")),
            ("branch", sent("schema", 7, "refs/heads/schema", "a")),
            ("head", sent("schema", 7, "schema", "A")),
        ] {
            let expected = (field.into(), Some("schema".into()));
            assert_eq!(refused(vec![change]), expected);
        }
        let expected = ("change".into(), None);
        assert_eq!(refused(vec![sent("Schema", 7, "schema", "a")]), expected);
    }

    #[test]
    fn a_verdict_allows_the_pull_requests_of_its_changes_with_its_commits() {
        let judged = |digit: &str| ChangeInVerdict {
            commit: Some(digit.repeat(40).parse().unwrap()),
            should_be_read: false,
            files: vec![],
            causes: [].into(),
        };
        let key = |key: &str| ChangeKey::try_from(key.to_owned()).unwrap();
        let mut changes = [(key("schema"), judged("a")), (key("api"), judged("b"))];
        let covered = |changes: &[(ChangeKey, ChangeInVerdict)]| {
            let covered = CoveredCommits::of(changes.iter().map(|(key, said)| (key, said)));
            covered.map_err(ToString::to_string)
        };
        let verdict = covered(&changes).unwrap();
        let repository = GitHubRepository {
            owner: "Ada".into(),
            name: "brig".into(),
        };
        let allows = |verdict: &CoveredCommits, sent: &[worker::OpenedChange]| {
            let opened = opened_changes(sent.to_vec()).unwrap();
            let refusal = verdict.allows(&opened, &repository).err()?;
            Some((refusal.reason(), refusal.change?))
        };
        let schema = sent("schema", 7, "schema", "a");
        let api = sent("api", 8, "api", "b");
        assert_eq!(allows(&verdict, &[api.clone(), schema.clone()]), None);
        let mut elsewhere = api.clone();
        elsewhere.url = elsewhere.url.replace("brig", "brag");
        for (sent, reason, change) in [
            (vec![schema.clone()], RefusalReason::ChangeNotOpened, "api"),
            (
                vec![schema.clone(), api.clone(), sent("web", 9, "web", "c")],
                RefusalReason::NoSuchChange,
                "web",
            ),
            (
                vec![schema.clone(), elsewhere],
                RefusalReason::PullRequestElsewhere,
                "api",
            ),
            (
                vec![schema.clone(), sent("api", 8, "api", "a")],
                RefusalReason::HeadNotJudged,
                "api",
            ),
        ] {
            assert_eq!(allows(&verdict, &sent), Some((reason, change.into())));
        }
        changes[1].1.commit = None;
        assert_eq!(covered(&changes), Err("api".into()));
    }
}

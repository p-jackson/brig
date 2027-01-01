use std::fmt;
use std::str::FromStr;

use crate::repository::is_on_github;
use crate::{GitHubRepository, WebAddress};

const LONGEST_TEAM: usize = 16;
const LONGEST_WORKSPACE: usize = 100;

/// A Ticket's identifier, in one of its two shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket(Tracker);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tracker {
    Linear {
        team: String,
        number: u32,
    },
    GitHub {
        repository: GitHubRepository,
        number: u32,
    },
}

/// A text that is not a Ticket's identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a Ticket identifier is `ENG-123` for Linear or `owner/repo#12` for GitHub")]
pub struct NotATicket;

impl Ticket {
    /// Where it is read. None for one in Linear when the workspace is not known.
    #[must_use]
    pub fn address(&self, workspace: Option<&LinearWorkspace>) -> Option<WebAddress> {
        match &self.0 {
            Tracker::Linear { .. } => {
                let LinearWorkspace(workspace) = workspace?;
                Some(WebAddress::in_linear(workspace, self))
            }
            Tracker::GitHub { repository, number } => {
                Some(WebAddress::on_github(repository, "issues", *number))
            }
        }
    }
}

impl FromStr for Ticket {
    type Err = NotATicket;

    fn from_str(text: &str) -> Result<Self, NotATicket> {
        let tracker = in_linear(text).or_else(|| on_github(text));
        tracker.map(Self).ok_or(NotATicket)
    }
}

impl fmt::Display for Ticket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Tracker::Linear { team, number } => write!(formatter, "{team}-{number}"),
            Tracker::GitHub { repository, number } => write!(formatter, "{repository}#{number}"),
        }
    }
}

fn in_linear(text: &str) -> Option<Tracker> {
    let (team, number) = text.split_once('-')?;
    let is_team = team.len() <= LONGEST_TEAM
        && team.starts_with(|first: char| first.is_ascii_uppercase())
        && team
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    let number = is_team.then(|| number_of(number))??;
    Some(Tracker::Linear {
        team: team.into(),
        number,
    })
}

fn on_github(text: &str) -> Option<Tracker> {
    let (repository, number) = text.split_once('#')?;
    let (owner, name) = repository.split_once('/')?;
    let number = is_on_github(owner, name).then(|| number_of(number))??;
    let repository = GitHubRepository {
        owner: owner.into(),
        name: name.into(),
    };
    Some(Tracker::GitHub { repository, number })
}

pub fn number_of(text: &str) -> Option<u32> {
    let is_written_so = text.starts_with(|first: char| matches!(first, '1'..='9'));
    is_written_so.then(|| text.parse().ok())?
}

/// The name of a Linear workspace, as it stands in `linear.app/<name>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearWorkspace(String);

/// A text that is not the name of a Linear workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "expected the <name> in linear.app/<name>/ and nothing around it: 1 to {LONGEST_WORKSPACE} \
     letters, digits, `-` and `_`"
)]
pub struct NotALinearWorkspace;

impl FromStr for LinearWorkspace {
    type Err = NotALinearWorkspace;

    fn from_str(text: &str) -> Result<Self, NotALinearWorkspace> {
        let is_one = (1..=LONGEST_WORKSPACE).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        is_one.then(|| Self(text.into())).ok_or(NotALinearWorkspace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_is_in_linear_or_on_github() {
        for text in [
            "ENG-123",
            "E-1",
            "W3C-4294967295",
            "owner/repo#12",
            "p-jackson/brig#1",
            "someone_work/.github#7",
            "0a/my_repo.js#30",
        ] {
            let ticket = text.parse::<Ticket>();
            assert_eq!(ticket.map(|it| it.to_string()).as_deref(), Ok(text));
        }
    }

    #[test]
    fn anything_else_is_not_a_ticket() {
        let long_team = format!("{}-1", "E".repeat(17));
        let long_owner = format!("{}/repo#1", "a".repeat(40));
        let long_repository = format!("owner/{}#1", "a".repeat(101));
        for text in [
            "",
            "#12",
            "12",
            "ENG",
            "ENG-",
            "-123",
            "eng-123",
            "3NG-123",
            "ENG-0",
            "ENG-012",
            "ENG-+1",
            "ENG-1-2",
            "ENG-4294967296",
            "ENG-12\n",
            "ENG-12/../../evil",
            "ENG-12?a=b",
            "ENG\u{2011}12",
            "javascript:alert(1)#1",
            "owner/repo%2f..#12",
            "owner/repo?a#12",
            " ENG-12",
            "ÉNG-12",
            "repo#12",
            "/repo#12",
            "owner/#12",
            "owner/repo",
            "owner/repo#",
            "owner/repo#0",
            "owner/repo#x",
            "owner/repo#1#2",
            "owner/repo/more#12",
            "owner/..#12",
            "owner/re po#12",
            "-owner/repo#12",
            "own.er/repo#12",
            "https://github.com/owner/repo/issues/12",
            "https://linear.app/team/issue/ENG-123",
            &long_team,
            &long_owner,
            &long_repository,
        ] {
            assert_eq!(text.parse::<Ticket>(), Err(NotATicket), "{text:?}");
        }
    }

    #[test]
    fn a_ticket_on_github_is_at_its_issue_whatever_the_workspace() {
        let workspace = "acme".parse().unwrap();
        for (text, expected) in [
            ("owner/repo#12", "https://github.com/owner/repo/issues/12"),
            (
                "someone_work/.github#7",
                "https://github.com/someone_work/.github/issues/7",
            ),
            (
                "Ada/a..b#4294967295",
                "https://github.com/Ada/a..b/issues/4294967295",
            ),
        ] {
            let ticket: Ticket = text.parse().unwrap();
            for workspace in [None, Some(&workspace)] {
                let address = ticket.address(workspace).unwrap();
                assert_eq!((address.as_str(), address.site()), (expected, "GitHub"));
            }
        }
    }

    #[test]
    fn a_ticket_in_linear_has_an_address_only_in_a_known_workspace() {
        let ticket: Ticket = "W3C-7".parse().unwrap();
        assert_eq!(ticket.address(None), None);
        let address = ticket.address(Some(&"acme-2".parse().unwrap())).unwrap();
        let expected = "https://linear.app/acme-2/issue/W3C-7";
        assert_eq!((address.as_str(), address.site()), (expected, "Linear"));
    }

    #[test]
    fn a_workspace_is_one_part_of_a_path_that_needs_no_encoding() {
        let longest = "a".repeat(LONGEST_WORKSPACE);
        for text in ["a", "acme", "Acme_2-b", "42", &longest] {
            assert_eq!(text.parse(), Ok(LinearWorkspace(text.into())));
        }
        let too_long = format!("{longest}a");
        for text in [
            "",
            ".",
            "..",
            "acme.",
            "acme/",
            "/acme",
            "acme/team",
            "acme\\team",
            "acme?a",
            "acme#a",
            "acme%2f",
            "acme@b",
            "acme:80",
            " acme",
            "acme\n",
            "acm\u{e9}",
            "linear.app/acme",
            "https://linear.app/acme/",
            &too_long,
        ] {
            let refused = text.parse::<LinearWorkspace>();
            assert_eq!(refused, Err(NotALinearWorkspace), "{text:?}");
        }
    }
}

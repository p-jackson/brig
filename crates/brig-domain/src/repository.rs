use std::fmt;
use std::path::Path;
use std::str::FromStr;

use brig_proto::host::edit_repository_request::{NewGithubTokenCommand, NewSetupScript};
use brig_proto::host::{
    AddRepositoryRequest, CheckRepositoryRequest, EditRepositoryRequest, RemoveRepositoryRequest,
};

use crate::name::{NotAName, checked_name};
use crate::{Malformed, NewValue, WatchedPathEdit};

pub const LONGEST_LINE: usize = 4096;
const LONGEST_OWNER: usize = 39;
const LONGEST_NAME: usize = 100;

/// The short name a Repository is registered under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryName(String);

impl RepositoryName {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for RepositoryName {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        checked_name(text).map(Self)
    }
}

impl fmt::Display for RepositoryName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<CheckRepositoryRequest> for RepositoryName {
    type Error = Malformed;

    fn try_from(request: CheckRepositoryRequest) -> Result<Self, Malformed> {
        Self::from_field("name", &request.name)
    }
}

impl TryFrom<RemoveRepositoryRequest> for RepositoryName {
    type Error = Malformed;

    fn try_from(request: RemoveRepositoryRequest) -> Result<Self, Malformed> {
        Self::from_field("name", &request.name)
    }
}

/// A Repository to register. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewRepository {
    /// The name it gets.
    pub name: RepositoryName,
    /// The absolute path of its checkout.
    pub path: String,
    /// The kits its Workers get, as `sbx` takes them. Nothing here reads them.
    pub kits: Vec<String>,
    /// The absolute path of the host-side program that runs once for each new Worker.
    pub setup_script: Option<String>,
    /// The command that prints its GitHub token. The token itself is never held.
    pub github_token_command: Option<String>,
}

impl TryFrom<AddRepositoryRequest> for NewRepository {
    type Error = Malformed;

    fn try_from(request: AddRepositoryRequest) -> Result<Self, Malformed> {
        Ok(Self {
            name: RepositoryName::from_field("name", &request.name)?,
            path: absolute_path("path", request.path)?,
            kits: kits(request.kits)?,
            setup_script: request
                .setup_script
                .map(|script| absolute_path("setup_script", script))
                .transpose()?,
            github_token_command: request
                .github_token_command
                .map(|command| line("github_token_command", command))
                .transpose()?,
        })
    }
}

/// An edit of a Repository. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RepositoryEdit {
    /// The Repository.
    pub name: RepositoryName,
    /// The absolute path of its checkout, when it is given anew.
    pub path: Option<String>,
    /// The kits its Workers get, when they change.
    pub kits: Option<Vec<String>>,
    /// What becomes of the setup script.
    pub setup_script: NewValue<String>,
    /// What becomes of the command that prints its GitHub token.
    pub github_token_command: NewValue<String>,
    /// What becomes of one of its Watched Paths, when one changes.
    pub watched_path: Option<WatchedPathEdit>,
}

impl TryFrom<EditRepositoryRequest> for RepositoryEdit {
    type Error = Malformed;

    fn try_from(request: EditRepositoryRequest) -> Result<Self, Malformed> {
        Ok(Self {
            name: RepositoryName::from_field("name", &request.name)?,
            path: request
                .path
                .map(|path| absolute_path("path", path))
                .transpose()?,
            kits: request.kits.map(|sent| kits(sent.kits)).transpose()?,
            setup_script: match request.new_setup_script {
                None => NewValue::Unchanged,
                Some(NewSetupScript::NoSetupScript(_)) => NewValue::Nothing,
                Some(NewSetupScript::SetupScript(script)) => {
                    NewValue::Something(absolute_path("setup_script", script)?)
                }
            },
            github_token_command: match request.new_github_token_command {
                None => NewValue::Unchanged,
                Some(NewGithubTokenCommand::NoGithubTokenCommand(_)) => NewValue::Nothing,
                Some(NewGithubTokenCommand::GithubTokenCommand(command)) => {
                    NewValue::Something(line("github_token_command", command)?)
                }
            },
            watched_path: request
                .watched_path_edit
                .map(TryInto::try_into)
                .transpose()?,
        })
    }
}

pub fn kits(sent: Vec<String>) -> Result<Vec<String>, Malformed> {
    sent.into_iter().map(|kit| line("kits", kit)).collect()
}

fn absolute_path(field: &'static str, value: String) -> Result<String, Malformed> {
    let path = line(field, value)?;
    if Path::new(&path).is_absolute() {
        Ok(path)
    } else {
        Err(Malformed::NotAbsolute { field })
    }
}

fn line(field: &'static str, value: String) -> Result<String, Malformed> {
    if value.len() > LONGEST_LINE || value.trim().is_empty() || value.contains(char::is_control) {
        Err(Malformed::Line { field })
    } else {
        Ok(value)
    }
}

/// A repository on `github.com`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepository {
    /// The person or organisation it belongs to.
    pub owner: String,
    /// Its name, without the owner.
    pub name: String,
}

impl GitHubRepository {
    /// Reads the address of a git remote, in its HTTPS form or either SSH form. None when it is not
    /// on `github.com`.
    #[must_use]
    pub fn from_remote(address: &str) -> Option<Self> {
        let path = if let Some(rest) = address.strip_prefix("https://") {
            path_on(rest, &[("github.com", "443")])
        } else if let Some(rest) = address.strip_prefix("ssh://") {
            path_on(rest, &[("github.com", "22"), ("ssh.github.com", "443")])
        } else {
            path_in_short_form(address)
        }?;
        let path = path.strip_suffix('/').unwrap_or(path);
        let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
        is_on_github(owner, name).then(|| Self {
            owner: owner.into(),
            name: name.into(),
        })
    }
}

impl fmt::Display for GitHubRepository {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.owner, self.name)
    }
}

fn path_on<'a>(address: &'a str, servers: &[(&str, &str)]) -> Option<&'a str> {
    let (authority, path) = address.split_once('/')?;
    let server = without_user(authority);
    let (host, port) = server
        .split_once(':')
        .map_or((server, None), |(host, port)| (host, Some(port)));
    servers
        .iter()
        .any(|&(known_host, known_port)| {
            let is_usual_port = known_host == "github.com" && port.is_none();
            host.eq_ignore_ascii_case(known_host) && (is_usual_port || port == Some(known_port))
        })
        .then_some(path)
}

fn path_in_short_form(address: &str) -> Option<&str> {
    let (server, path) = address.split_once(':')?;
    without_user(server)
        .eq_ignore_ascii_case("github.com")
        .then(|| path.strip_prefix('/').unwrap_or(path))
}

fn without_user(server: &str) -> &str {
    server.rsplit_once('@').map_or(server, |(_, host)| host)
}

pub fn is_on_github(owner: &str, name: &str) -> bool {
    owner.len() <= LONGEST_OWNER
        && owner.starts_with(|first: char| first.is_ascii_alphanumeric())
        && owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && (1..=LONGEST_NAME).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

#[cfg(test)]
mod tests {
    use brig_proto::host::Kits;

    use super::*;

    fn request() -> AddRepositoryRequest {
        AddRepositoryRequest {
            name: "brig".into(),
            path: "/srv/brig".into(),
            kits: vec!["ghcr.io/ada/kit:1".into(), "./not read".into()],
            setup_script: Some("/srv/setup".into()),
            github_token_command: Some("pass show github/brig".into()),
        }
    }

    fn refusal(change: impl FnOnce(&mut AddRepositoryRequest)) -> Option<Malformed> {
        let mut request = request();
        change(&mut request);
        NewRepository::try_from(request).err()
    }

    #[test]
    fn a_repository_needs_only_a_name_and_a_path() {
        let full = NewRepository::try_from(request()).unwrap();
        assert_eq!(full.kits, ["ghcr.io/ada/kit:1", "./not read"]);
        let least = AddRepositoryRequest {
            name: "brig".into(),
            path: "/srv/brig".into(),
            ..Default::default()
        };
        let least = NewRepository::try_from(least).unwrap();
        assert_eq!(
            (least.setup_script, least.github_token_command),
            (None, None)
        );
    }

    #[test]
    fn a_refusal_names_the_field_that_failed() {
        let reason = NotAName;
        let field = "name";
        let not_a_name = Some(Malformed::Name { field, reason });
        assert_eq!(refusal(|request| request.name = "Brig".into()), not_a_name);
        for text in ["", " ", "/a\nb", &"/a".repeat(LONGEST_LINE)] {
            let not_a_line = |field| Some(Malformed::Line { field });
            let text = || text.to_owned();
            assert_eq!(refusal(|sent| sent.path = text()), not_a_line("path"));
            assert_eq!(refusal(|sent| sent.kits.push(text())), not_a_line("kits"));
            assert_eq!(
                refusal(|sent| sent.setup_script = Some(text())),
                not_a_line("setup_script")
            );
            assert_eq!(
                refusal(|sent| sent.github_token_command = Some(text())),
                not_a_line("github_token_command")
            );
        }
        let relative = |field| Some(Malformed::NotAbsolute { field });
        assert_eq!(refusal(|sent| sent.path = "a".into()), relative("path"));
        assert_eq!(
            refusal(|sent| sent.setup_script = Some("./a".into())),
            relative("setup_script")
        );
    }

    #[test]
    fn an_edit_keeps_the_rules_of_a_new_repository() {
        let named = || EditRepositoryRequest {
            name: "brig".into(),
            ..Default::default()
        };
        let edit = RepositoryEdit::try_from(named()).unwrap();
        assert_eq!((edit.path, edit.kits), (None, None));
        assert_eq!(edit.setup_script, NewValue::Unchanged);
        assert_eq!(edit.github_token_command, NewValue::Unchanged);
        let not_a_line = |field| Malformed::Line { field };
        let relative = |field| Malformed::NotAbsolute { field };
        let script = |path: &str| Some(NewSetupScript::SetupScript(path.into()));
        for (request, expected) in [
            (
                EditRepositoryRequest {
                    path: Some("a".into()),
                    ..named()
                },
                relative("path"),
            ),
            (
                EditRepositoryRequest {
                    kits: Some(Kits {
                        kits: vec!["a".into(), " ".into()],
                    }),
                    ..named()
                },
                not_a_line("kits"),
            ),
            (
                EditRepositoryRequest {
                    new_setup_script: script("./a"),
                    ..named()
                },
                relative("setup_script"),
            ),
            (
                EditRepositoryRequest {
                    new_github_token_command: Some(NewGithubTokenCommand::GithubTokenCommand(
                        "a\nb".into(),
                    )),
                    ..named()
                },
                not_a_line("github_token_command"),
            ),
        ] {
            assert_eq!(RepositoryEdit::try_from(request), Err(expected));
        }
    }

    #[test]
    fn a_remote_on_github_is_known_in_every_form() {
        for address in [
            "https://github.com/p-jackson/brig",
            "https://github.com/p-jackson/brig.git",
            "https://github.com/p-jackson/brig/",
            "https://GitHub.com:443/p-jackson/brig.git/",
            "https://ada@github.com/p-jackson/brig.git",
            "https://ada:secret@github.com/p-jackson/brig.git",
            "ssh://git@github.com/p-jackson/brig.git",
            "ssh://github.com:22/p-jackson/brig",
            "ssh://git@ssh.github.com:443/p-jackson/brig.git",
            "git@github.com:p-jackson/brig.git",
            "github.com:p-jackson/brig",
            "git@github.com:/p-jackson/brig.git",
        ] {
            let found = GitHubRepository::from_remote(address).unwrap();
            assert_eq!(found.to_string(), "p-jackson/brig", "{address}");
        }
        let dotted = GitHubRepository::from_remote("git@github.com:ada/.github.git").unwrap();
        assert_eq!(dotted.name, ".github");
    }

    #[test]
    fn any_other_remote_is_not_on_github() {
        for address in [
            "",
            "origin",
            "/srv/git/brig.git",
            "../brig",
            "file:///srv/github.com/ada/brig",
            "http://github.com/ada/brig",
            "https://gitlab.com/ada/brig",
            "https://github.com.example/ada/brig",
            "https://example.com/github.com/ada/brig",
            "https://github.com@example.com/ada/brig",
            "https://github.com:8443/ada/brig",
            "https://gist.github.com/ada/brig",
            "https://github.com/ada",
            "https://github.com/ada/",
            "https://github.com/ada/.git",
            "https://github.com/ada/brig/pulls",
            "https://github.com//brig",
            "https://github.com/ada/br ig",
            "ssh://git@ssh.github.com/ada/brig",
            "ssh://git@github.com:443/ada/brig",
            "git@gitlab.com:ada/brig.git",
            "git@github.com.example:ada/brig.git",
            "git@github-work:ada/brig.git",
            "./github.com:ada/brig",
            "git@github.com:brig",
        ] {
            assert_eq!(GitHubRepository::from_remote(address), None, "{address}");
        }
    }
}

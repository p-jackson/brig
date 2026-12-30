use anyhow::Result;
use brig_testkit::{BrigHome, fixture_checkout};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;

fn home_with_repositories(names: &[&str]) -> Result<BrigHome> {
    let home = new_home()?;
    let _coordinator = home.start_coordinator()?;
    for name in names {
        let checkout = home.path().join(name);
        fixture_checkout(&checkout, "git@github.com:p-jackson/brig.git")?;
        home.brig(["repo", "add", name])
            .arg(checkout)
            .assert()
            .code(0);
    }
    Ok(home)
}

fn watched_path(home: &BrigHome, arguments: &[&str]) -> OutputAssert {
    home.brig(["watched-path"]).args(arguments).assert()
}

fn done(home: &BrigHome, arguments: &[&str]) {
    watched_path(home, arguments)
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
}

#[test]
fn a_repository_starts_with_every_default_on_and_nothing_of_its_own() {
    let home = home_with_repositories(&["brig", "site"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    done(&home, &["add", "brig", "docs/**", "--label", "Rules"]);
    done(&home, &["off", "brig", "Procfile"]);
    watched_path(&home, &["list", "site"])
        .code(0)
        .stdout_eq(str![[r#"
Defaults
  on   .github/workflows/**  (CI and release pipeline)
  on   .github/actions/**  (CI and release pipeline)
  on   .gitlab-ci.yml  (CI and release pipeline)
  on   .circleci/**  (CI and release pipeline)
  on   .buildkite/**  (CI and release pipeline)
  on   Jenkinsfile  (CI and release pipeline)
  on   **/Dockerfile*  (Deployment, hosting and infrastructure)
  on   **/compose*.y*ml  (Deployment, hosting and infrastructure)
  on   **/docker-compose*.y*ml  (Deployment, hosting and infrastructure)
  on   **/*.tf  (Deployment, hosting and infrastructure)
  on   **/*.tfvars  (Deployment, hosting and infrastructure)
  on   Procfile  (Deployment, hosting and infrastructure)
  on   fly.toml  (Deployment, hosting and infrastructure)
  on   vercel.json  (Deployment, hosting and infrastructure)
  on   netlify.toml  (Deployment, hosting and infrastructure)
  on   .husky/**  (Scripts that run unasked)
  on   .pre-commit-config.yaml  (Scripts that run unasked)
  on   lefthook.yml  (Scripts that run unasked)
  on   .npmrc  (Scripts that run unasked)
  on   .yarnrc*  (Scripts that run unasked)
  on   .devcontainer/**  (Scripts that run unasked)
  on   .vscode/tasks.json  (Scripts that run unasked)
  on   .vscode/settings.json  (Scripts that run unasked)
  on   .envrc  (Scripts that run unasked)
  on   **/build.rs  (Scripts that run unasked)
  on   .gitmodules  (New dependencies and third-party code)
  on   LICEN[CS]E*  (New dependencies and third-party code)
  on   COPYING*  (New dependencies and third-party code)
  on   **/migrations/**  (Database schema and bulk data changes)
  on   **/db/migrate/**  (Database schema and bulk data changes)
  on   **/alembic/versions/**  (Database schema and bulk data changes)
  on   **/schema.rb  (Database schema and bulk data changes)
  on   **/structure.sql  (Database schema and bulk data changes)
  on   **/schema.prisma  (Database schema and bulk data changes)
  on   **/AGENTS.md  (Agent, review and repository rules)
  on   **/CLAUDE.md  (Agent, review and repository rules)
  on   .claude/**  (Agent, review and repository rules)
  on   .agents/**  (Agent, review and repository rules)
  on   .codex/**  (Agent, review and repository rules)
  on   .cursor/**  (Agent, review and repository rules)
  on   .mcp.json  (Agent, review and repository rules)
  on   **/CODEOWNERS  (Agent, review and repository rules)
  on   .gitattributes  (Agent, review and repository rules)
  on   **/.env  (Secrets, cryptography and security controls)
  on   **/.env.*  (Secrets, cryptography and security controls)
  on   **/*.pem  (Secrets, cryptography and security controls)
  on   **/*.key  (Secrets, cryptography and security controls)
Added to site
  none

"#]])
        .stderr_eq("");
}

#[test]
fn a_repository_gets_patterns_of_its_own_and_loses_defaults() {
    let home = home_with_repositories(&["brig"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let label = "What CLAUDE.md points to";
    done(&home, &["add", "brig", "docs/agents/**", "--label", label]);
    done(&home, &["add", "brig", "*.sql", "--label", "Queries"]);
    done(&home, &["off", "brig", "**/build.rs"]);
    watched_path(&home, &["list", "brig"])
        .code(0)
        .stdout_eq(str![[r#"
Defaults
...
  on   .envrc  (Scripts that run unasked)
  off  **/build.rs  (Scripts that run unasked)
  on   .gitmodules  (New dependencies and third-party code)
...
Added to brig
  docs/agents/**  (What CLAUDE.md points to)
  *.sql  (Queries)

"#]])
        .stderr_eq("");
    watched_path(&home, &["list", "brig", "--json"])
        .code(0)
        .stdout_eq(str![[r#"
{
  "defaults": [
    {
      "pattern": ".github/workflows/**",
      "label": "CI and release pipeline",
      "is_on": true
    },
...
      "pattern": "**/build.rs",
      "label": "Scripts that run unasked",
      "is_on": false
    },
...
  ],
  "own": [
    {
      "pattern": "docs/agents/**",
      "label": "What CLAUDE.md points to"
    },
    {
      "pattern": "*.sql",
      "label": "Queries"
    }
  ]
}

"#]])
        .stderr_eq("");
}

#[test]
fn each_change_is_recorded_once_and_outlives_the_coordinator() {
    let home = home_with_repositories(&["brig"]).unwrap();
    {
        let _coordinator = home.start_coordinator().unwrap();
        done(&home, &["add", "brig", "docs/**", "--label", "Rules"]);
        done(&home, &["add", "brig", "*.sql", "--label", "Queries"]);
        done(&home, &["remove", "brig", "docs/**"]);
        done(&home, &["on", "brig", "Procfile"]);
        for _ in 0..2 {
            done(&home, &["off", "brig", "Procfile"]);
        }
        done(&home, &["off", "brig", "fly.toml"]);
        done(&home, &["on", "brig", "Procfile"]);
    }
    let _coordinator = home.start_coordinator().unwrap();
    watched_path(&home, &["list", "brig"])
        .code(0)
        .stdout_eq(str![[r#"
Defaults
...
  on   Procfile  (Deployment, hosting and infrastructure)
  off  fly.toml  (Deployment, hosting and infrastructure)
...
Added to brig
  *.sql  (Queries)

"#]]);
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  registered Repository brig at [HOME]/brig
[..]  socket  added Watched Path docs/** to Repository brig: Rules
[..]  socket  added Watched Path *.sql to Repository brig: Queries
[..]  socket  removed Watched Path docs/** from Repository brig: Rules
[..]  socket  switched off default Watched Path Procfile for Repository brig
[..]  socket  switched off default Watched Path fly.toml for Repository brig
[..]  socket  switched on default Watched Path Procfile for Repository brig

"#]]);
    home.brig(["coordinator", "history", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
...
      "kind": "watched_path_removed",
      "repository": "brig",
      "pattern": "docs/**",
      "label": "Rules"
    },
...
      "kind": "default_watched_path_switched_off",
      "repository": "brig",
      "pattern": "Procfile"
    },
...
}

"#]]);
}

#[test]
fn a_refused_change_says_why_and_is_not_recorded() {
    let home = home_with_repositories(&["brig"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    done(&home, &["add", "brig", "docs/**", "--label", "Rules"]);
    let refused = |arguments: &[&str]| watched_path(&home, arguments).code(1).stdout_eq("");
    let add = |pattern: &str| refused(&["add", "brig", pattern, "--label", "Mine"]);
    add("docs/**").stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` already has the Watched Path `docs/**`

"#]]);
    add("Procfile").stderr_eq(str![[r#"
error: the Coordinator refused: `pattern` is that of a default Watched Path, which can only be switched off or on

"#]]);
    add("*.{yml,yaml}").stderr_eq(str![[r#"
error: the Coordinator refused: `pattern` is not a file path pattern: a pattern has no control character and none of `{`, `}` and [..]

"#]]);
    add("/docs").stderr_eq(str![[r#"
error: the Coordinator refused: `pattern` is not a file path pattern: a pattern is matched against the path from the Repository's root, so no part of it between `/` is empty, `.` or `..`

"#]]);
    refused(&["add", "brig", "*.sql", "--label", "a\nb"]).stderr_eq(str![[r#"
error: the Coordinator refused: `label` is not a label: a label is one line of 1 to 100 bytes

"#]]);
    refused(&["remove", "brig", "Procfile"]).stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` has no Watched Path `Procfile` of its own

"#]]);
    refused(&["off", "brig", "docs/**"]).stderr_eq(str![[r#"
error: the Coordinator refused: `switch_off` is not the pattern of a default Watched Path

"#]]);
    refused(&["on", "site", "Procfile"]).stderr_eq(str![[r#"
error: the Coordinator refused: there is no Repository named `site`

"#]]);
    refused(&["list", "site"]).stderr_eq(str![[r#"
error: there is no Repository named `site`

"#]]);
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  registered Repository brig at [HOME]/brig
[..]  socket  added Watched Path docs/** to Repository brig: Rules

"#]]);
}

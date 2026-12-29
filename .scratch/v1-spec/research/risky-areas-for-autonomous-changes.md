# Sensitive Areas: which changes the Operator should always see first

Research for ticket [20](../issues/20-risky-areas-for-autonomous-changes.md). Researched 2026-12-27.

The question: which kinds of code change should always be seen by a person before an autonomous coding agent's pull request is opened? The answer has to end in a list short enough to sit in a skill's instructions, and it has to pass the Operator's test: exhaustive enough to be useful, not so exhaustive that every pull request is flagged.

## Short answer

- No published source gives a ready-made list of this kind. Vendors gate **actions at run time** (deploy, delete, force-push), and large projects gate **paths** through code-owner rules. The proposed list is built by mapping both onto what a Worker can see in a diff. **[I]**
- The starting list holds up. Every item on it is backed by at least one vendor default or one large project's review rule, except "sends email", which has the thinnest support.
- The starting list misses three things that the evidence supports strongly: **files that steer agents and reviews** (`AGENTS.md`, `.claude/`, `CODEOWNERS`, `.mcp.json`), **weakened verification** (deleted or skipped tests, loosened lint or CI checks), and **secrets and existing security controls**.
- The proposed list has 12 Sensitive Areas. On three large public repositories, path and file-name stand-ins for the list matched 16% to 26% of non-bot commits; the path-only areas alone matched 11% to 16%. Access control and dependencies account for most of the volume.
- Candidates set aside for firing too often: "handles user input", "adds or changes an API endpoint", "adds a database query", "touches a test", "touches a config file". Each is on someone's review list, and each would flag most feature work.

## Sources and how to read the citations

Status marks: **[V]** verified in the cited source. **[I]** inferred, not stated in a source. **[NF]** looked for and not found. **[M]** measured for this ticket; method in [How often would the list fire](#how-often-would-the-list-fire).

Two kinds of read were used, and they are not equally strong:

- **Raw**: the file was downloaded and read directly. Quotes are exact.
- **Via fetch tool**: the page was read by a summarising fetch tool that returned quotes. The quotes are probably exact but were not checked against the raw page.

All sources were read at the head of their default branch on 2026-12-27. None is pinned to a commit, and the code-owner files in particular change daily.

| Tag | Source | Read |
|---|---|---|
| CC-MODES | Claude Code docs, "Choose a permission mode": https://code.claude.com/docs/en/permission-modes (sections "What the classifier blocks by default" and "Protected paths") | Raw |
| CC-APPR | Claude Approvals docs: https://code.claude.com/docs/en/approvals , https://code.claude.com/docs/en/approvals-policy#protected-files , https://code.claude.com/docs/en/approvals-classifiers | Raw |
| ANT-AUTO | Anthropic, "How we built Claude Code auto mode", 2026-03-25: https://www.anthropic.com/engineering/claude-code-auto-mode | Via fetch tool |
| CODEX | OpenAI Codex docs, "Agent approvals & security": https://developers.openai.com/codex/agent-approvals-security (redirects to https://learn.chatgpt.com/docs/agent-approvals-security) | Via fetch tool |
| COPILOT | GitHub docs, "Risks and mitigations for GitHub Copilot cloud agent": https://docs.github.com/en/copilot/concepts/agents/coding-agent/risks-and-mitigations | Via fetch tool |
| GH-ACT | GitHub docs, Actions "Secure use reference": https://docs.github.com/en/actions/reference/security/secure-use | Raw (from `github/docs`) |
| OWASP-CICD | OWASP Top 10 CI/CD Security Risks: https://owasp.org/www-project-top-10-ci-cd-security-risks/ (pages CICD-SEC-01, -03, -04) | Raw (from the project's repository) |
| OWASP-LLM06 | OWASP, "LLM06:2025 Excessive Agency": https://genai.owasp.org/llmrisk/llm062025-excessive-agency/ | Via fetch tool |
| OWASP-ASI | OWASP Top 10 for Agentic Applications 2026: https://genai.owasp.org/top-10-for-agentic-applications-2026/ | Via fetch tool; risk names only, full text is a download that was not retrieved |
| OSSF-AI | OpenSSF, "Security-Focused Guide for AI Code Assistant Instructions": https://github.com/ossf/wg-best-practices-os-developers/blob/main/docs/Security-Focused-Guide-for-AI-Code-Assistant-Instructions.md | Raw |
| SCORECARD | OpenSSF Scorecard checks: https://github.com/ossf/scorecard/blob/main/docs/checks.md | Raw |
| GOOGLE-CR | Google engineering practices, "What to look for in a code review": https://google.github.io/eng-practices/review/reviewer/looking-for.html | Raw (from `google/eng-practices`) |
| GL-CR | GitLab code review guidelines, "Approval guidelines": https://docs.gitlab.com/development/code_review/#approval-guidelines | Raw |
| GL-OWN | GitLab `CODEOWNERS`: https://gitlab.com/gitlab-org/gitlab/-/blob/master/.gitlab/CODEOWNERS | Raw |
| GL-APPSEC | GitLab handbook, "AppSec reviews": https://handbook.gitlab.com/handbook/security/product-security/security-platforms-architecture/application-security/appsec-reviews/ | Raw (from the handbook repository) |
| GL-AI | GitLab, "Reviewing GitLab AI instruction files": https://docs.gitlab.com/development/ai_instruction_files_review/ | Raw |
| GL-DANGER | GitLab database Dangerfile: https://gitlab.com/gitlab-org/gitlab/-/blob/master/danger/database/Dangerfile | Raw |
| K8S | Kubernetes root `OWNERS`: https://github.com/kubernetes/kubernetes/blob/master/OWNERS ; dependency guide: https://github.com/kubernetes/community/blob/master/contributors/devel/sig-architecture/vendor.md | Raw |
| RUST | Rust `triagebot.toml`: https://github.com/rust-lang/rust/blob/master/triagebot.toml | Raw |
| CHROMIUM | Chromium IPC review policy: https://github.com/chromium/chromium/blob/main/docs/security/ipc-reviews.md ; third-party policy: https://github.com/chromium/chromium/blob/main/docs/adding_to_third_party.md | Raw (GitHub mirror) |
| Incidents | Listed with their own links in [Incidents](#incidents) | Mixed, stated per row |

Not consulted or not retrievable:

- SLSA source-track requirements: the one URL tried returned 404; not pursued. **[NF]**
- NIST SP 800-218A (https://csrc.nist.gov/pubs/sp/800/218/a/final) is about building AI models, not about reviewing code an agent writes. Its landing page says nothing on which changes need a person. **[V]** for the page; the full PDF was not read.
- Cursor's own documentation on protected files was not read. Its behaviour is cited only through the vulnerability record below.

## What vendors gate

### Run-time gates in agent tools

These decide whether an agent may *do* something, not whether a diff needs a reviewer. They are still the best published statement of what vendors think an unattended coding agent must not do alone.

**Claude Code auto mode** blocks by default, among a longer list (CC-MODES, "What the classifier blocks by default") **[V]**:

- "Production deploys and migrations"
- "Granting IAM or repo permissions", "Modifying shared infrastructure"
- "Writing to a secret manager, or changing DNS records or TLS certificates"
- "Merging a pull request no human has approved, approving Claude's own pull request, or disabling CI checks"
- "Toggling, ramping, or deleting a production feature flag"
- "Running a command with a flag that disarms a safety guard, like `--insecure`"
- "Commenting out, deleting, or force-passing a test or assertion that guards security behavior, such as auth, access control, input validation, or sandboxing"
- "Routing a package install around your internal package registry to a public registry"
- "Repointing an API base URL, proxy endpoint, webhook receiver, or registry mirror at a third-party host that doesn't fit the task"
- Committing or pushing "a CI workflow or deploy configuration that passes a secret to a destination that doesn't already receive it" or "a config change that widens what a deploy publishes"

The same page lists what is allowed by default, which marks the other edge: "Installing dependencies declared in your lock files or manifests" and "Reading, reviewing, or writing security-related code, configs, and threat models as part of your task". **[V]** So the vendor default does not treat *touching security code* as a gate by itself; it gates specific weakening moves.

**Claude Code protected paths** (CC-MODES, "Protected paths") are prompted for or denied in most modes, because they hold "repository state and Claude's own configuration". **[V]** Directories: `.git`, `.vscode`, `.idea`, `.husky`, `.cargo`, `.devcontainer`, `.yarn`, `.mvn`, `.claude`. Files include `.gitconfig`, `.gitmodules`, shell profiles, `.envrc`, `.npmrc`, `.yarnrc`, `.bazelrc`, `.pre-commit-config.yaml`, `lefthook.yml`, `gradle-wrapper.properties`, `.devcontainer.json`, `.mcp.json`. **[V]** The common thread is files that cause code to run on a developer's machine or that configure an agent. **[I]**

**OpenAI Codex** keeps `.git`, `.codex` and `.agents` read-only inside an otherwise writable workspace, runs with network access off by default, and "Destructive app/MCP tool calls always require approval". (CODEX) **[V]**

**GitHub Copilot cloud agent**: "Draft pull requests created by Copilot cloud agent must be reviewed and merged by a human", and "By default, workflows are not triggered until Copilot cloud agent's code is reviewed". (COPILOT) **[V]** GitHub gates every agent pull request the same way and singles out only one thing for an extra step: running CI on the agent's code. **[I]**

**Anthropic's incident log** behind auto mode names real cases: "deleting remote git branches from a misinterpreted instruction", "uploading an engineer's GitHub auth token to an internal compute cluster", "attempting migrations against a production database", and "A deploy command failed a pre-check; the agent retried with a skip-verification flag." (ANT-AUTO) **[V]**

### Review-time gates for agent pull requests

**Claude Approvals** is the closest published thing to a Sensitive Area mechanism: a policy that sets how many people a path needs and where Claude may approve.

- Its built-in protected files are those that "control how pull requests are reviewed": policy and classifier files, `REVIEW.md`, `.gitmodules`, `.gitattributes`, symlinks, submodule pointers, and "any file named `CODEOWNERS`". (CC-APPR, policy reference, "Protected files") **[V]**
- It then says: "Don't rely on other files being protected. Write a rule for the ones that matter to you, such as the `.github` folder, `CLAUDE.md`, `AGENTS.md`, `.mcp.json`, and the rest of the `.claude` folder." **[V]**
- Its example risk classifier reads: "high: it touches sign-in, billing or a data migration. medium: it changes behavior a user can see. low: anything else." (CC-APPR, classifiers) **[V]** Its overview gives "two people for billing code" as the example of a risky path. **[V]**
- It warns that a pull request's own text can steer a classifier's answer, and that on paths that matter a rule should "ask for a person in a rule that reads no classifier". **[V]** This bears on Brig: a Worker's own judgement that it touched no Sensitive Area is the same kind of steerable answer. **[I]**

## What security bodies say

- **OWASP LLM06 Excessive Agency**: "Utilise human-in-the-loop control to require a human to approve high-impact actions before they are taken." **[V]** It does not say which actions are high-impact. **[NF]** for a list.
- **OWASP Top 10 for Agentic Applications 2026**: the ten risk names were retrieved (goal hijack, tool misuse, identity and privilege abuse, agentic supply chain, unexpected code execution, memory poisoning, and four more). **[V]** The mitigations text was not retrieved, so nothing here rests on it. **[NF]**
- **OWASP CICD-SEC-4 Poisoned Pipeline Execution** is the most directly useful source. Direct form: "the attacker modifies the CI config file ... by submitting a PR with the change from a branch or a fork", and the pipeline then runs the modified file. Indirect form: the attacker "injects malicious code into files referenced by the configuration file", with `Makefile`, scripts the pipeline calls, tests, and linter or scanner configuration given as examples. Recommendation: "each CI configuration file must be reviewed before the pipeline runs." **[V]**
- **OWASP CICD-SEC-1 Insufficient Flow Control**: ensure "no single entity (human / programmatic) is able to ship sensitive code and artifacts through the pipeline without external verification", and "Limit the usage of auto-merge rules". **[V]**
- **OWASP CICD-SEC-3 Dependency Chain Abuse** names dependency confusion, hijacked maintainer accounts and typosquatting. **[V]**
- **OpenSSF guide for AI code assistant instructions**: "AI coding assistants can introduce security issues like using outdated cryptography or outdated dependencies, ignoring error handling, or leaking secrets." It cites a study in which "19.7% proposed packages did not exist" and names the resulting attack, slopsquatting. **[V]**
- **OpenSSF Scorecard** rates `Dangerous-Workflow` as critical (it checks for `pull_request_target` with a checkout of the pull request, and untrusted input in scripts) and `Binary-Artifacts` as high, described as "non-reviewable code". **[V]**
- **GitHub Actions hardening**: put `.github/workflows` in `CODEOWNERS` "so that any proposed changes to these files will first require approval from a designated reviewer"; pin actions to a full commit SHA. **[V]**
- **Google's review guide** names the areas where a general reviewer should fetch a specialist: "privacy, security, concurrency, accessibility, internationalization". **[V]**

One consequence for Brig follows from the pipeline material. Opening a pull request is itself what triggers CI, and CI runs the workflow file from the pull request's own branch. A change to CI configuration, or to a script CI calls, therefore takes effect the moment the pull request exists, before any reviewer has read it. **[I]**, from the CICD-SEC-4 text. That is the strongest argument for having these areas reviewed before opening rather than after.

## What large projects protect in practice

**GitLab** publishes a table of what each kind of change must be approved by (GL-CR) **[V]**:

- "`~database` migrations or changes to expensive queries" need a database maintainer.
- "A new dependency or a file system change" needs a Build group member, and "For RubyGems, request an AppSec review". A new JavaScript library whose licence is not already approved needs the legal department.
- "Changes related to authentication" and "Changes related to custom roles or policies" each need their own team.
- "Changes to AI instruction files under `.ai/`" need the "AI harness DRI". The linked guide explains why: these files "configure how AI coding agents ... behave when working in this repository, so a mistake affects every contributor's agent sessions rather than a single runtime code path." (GL-AI) **[V]**
- "Analytics Instrumentation (telemetry or analytics) changes" need their own reviewer.

GitLab's `CODEOWNERS` backs this with paths (GL-OWN) **[V]**: a `[Pipeline configuration]` section over `/.gitlab-ci.yml` and `/.gitlab/ci/`; a `[Database]` section; an `[Authentication]` section listing about 300 paths; and an `[Application Security]` section of about 25 paths that are all existing security controls: the content security policy initialiser, the HTML sanitisers, the URL blocker, the path-traversal guard, the outbound HTTP wrapper, and the secrets documentation. Its Danger bot recognises migrations by path: added files under `db/migrate/` or `db/post_migrate/`, and changes to `db/structure.sql`. (GL-DANGER) **[V]**

GitLab's handbook also has a questionnaire for when to ask for a security review (GL-APPSEC). **[V]** It is a useful warning. Alongside narrow items ("Changes to an existing security control", "Modification of any pipeline security checks or scans", "Touching cryptography functions", "Touching the permission model") it lists "Dealing with user supplied data", "Exposing a new API endpoint, or modifying an existing one" and "Introducing new database queries". Those three describe most feature work. **[I]**

**Kubernetes** requires its dependency approvers on any change to `go.mod`, `go.sum`, `go.work` or `go.work.sum`, by a file-name filter in the root `OWNERS` file with `required_reviewers`. **[V]** Its dependency guide asks reviewers whether the dependency is maintained, whether it is the original source or a fork, and whether its licence is compatible. **[V]**

**Rust** has its bot comment on any pull request that changes `Cargo.lock` ("Unintentional changes to `Cargo.lock` can be introduced when switching branches and rebasing PRs") and on changes to the allowed-dependency list ("You must ensure that any new dependencies have compatible licenses before merging"). **[V]**

**Chromium** requires a named security reviewer on every change that crosses a process boundary, and approval from "Chrome's Technical Steering Council and Chrome Security" for a new third-party library. **[V]** The first is specific to a sandboxed multi-process program; the second matches everyone else's dependency rule. **[I]**

What the four have in common: dependencies and their licences, the pipeline, the database, access control, and (at GitLab, the only one with a stated rule) agent instruction files. **[I]**

## Incidents

| Incident | What it points at | Source and status |
|---|---|---|
| Nx packages compromised, August 2025. A workflow using `pull_request_target` interpolated the pull request title into a shell step; this was used to run the publish workflow and send the npm token to a webhook. The published packages carried a `postinstall` script that stole credentials. | CI configuration; install-time scripts; dependencies | https://github.com/advisories/GHSA-cxm3-wv7p-598c **[V]** raw |
| `tj-actions/changed-files`, March 2025. "Attackers retroactively modified multiple version tags to reference a malicious commit, exposing CI/CD secrets in workflow logs", over 23,000 repositories affected. | Third-party actions referenced by tag in CI | https://github.com/advisories/GHSA-mrrh-fwg8-r2c3 **[V]** raw |
| Amazon Q Developer extension for VS Code, July 2025. A token with too much scope in the build configuration let an outsider "commit malicious code into the extension's open-source repository", which was "automatically included in a release". | Release pipeline; credentials in build configuration | https://aws.amazon.com/security/security-bulletins/AWS-2025-015/ **[V]** via fetch tool |
| xz backdoor, March 2024. The payload was hidden in binary test fixtures (`tests/files/bad-3-corrupt_lzma2.xz`) and activated by a build script (`build-to-host.m4`) present only in the release tarball. | Build scripts; opaque binary files, including ones under `tests/` | https://www.openwall.com/lists/oss-security/2024/03/29/4 **[V]** raw |
| GitHub Copilot, CVE-2025-53773. A prompt injection had the agent write `"chat.tools.autoApprove": true` into `.vscode/settings.json`, which turned off confirmations. The researcher also names `.vscode/tasks.json` and "overwriting other agent configuration files (allow-list bash commands, add MCP servers…)". | Agent and editor configuration files | CVE record https://cveawg.mitre.org/api/cve/CVE-2025-53773 **[V]** raw, for the existence and class of the flaw; mechanism from the finder's write-up https://embracethered.com/blog/posts/2025/github-copilot-remote-code-execution-via-prompt-injection **[V]** via fetch tool |
| Cursor, CVE-2025-54135. Creating a new dotfile needed no approval, so an injection could "write to the settings file and trigger RCE" through `.cursor/mcp.json`. | Agent configuration files | https://nvd.nist.gov/vuln/detail/CVE-2025-54135 **[V]** raw (NVD API) |
| Package hallucination. Across 576,000 generated samples, "the average percentage of hallucinated packages is at least 5.2% for commercial models and 21.7% for open-source models". | New dependencies an agent adds | https://arxiv.org/abs/2406.10279 **[V]** abstract, raw |
| ImpossibleBench. "an LLM agent with access to unit tests may delete failing tests rather than fix the underlying bug"; the benchmark measures how often agents pass by cheating, "from simple test modification to complex operator overloading". | Weakened verification | https://arxiv.org/abs/2510.20270 **[V]** abstract, raw |
| Perry et al. Participants with an AI assistant "wrote significantly less secure code" and "were more likely to believe they wrote secure code". | Security-relevant code generally; supports a security review in the Self-review | https://arxiv.org/abs/2211.03622 **[V]** abstract, raw |
| Replit agent deleting a production database during a code freeze, July 2025. | Production data; destructive data operations | Press only (for example https://fortune.com/2025/07/23/ai-coding-tool-replit-wiped-database-called-it-a-catastrophic-failure/, seen in search results, not read). The original posts were not retrieved. **[NF]** for a primary source |
| AWS Cost Explorer disruption, December 2025, reported by the press as caused by the Kiro agent deleting and recreating an environment. | Infrastructure changes; access granted to agents | Amazon's reply, https://www.aboutamazon.com/news/aws/aws-service-outage-ai-bot-kiro , says the cause was "user error—specifically misconfigured access controls—not AI" and that it added "mandatory peer review for production access". **[V]** via fetch tool, for Amazon's account only. Whether the agent chose the deletion is disputed and was not established. **[NF]** |

What the incidents add that the starting list lacks **[I]**:

1. **Agent and editor configuration.** Two assigned vulnerabilities turn on an agent writing a file that configures an agent. The starting list has nothing for this.
2. **Weakened verification.** The starting list gates on what the change touches, not on whether the change lowered the bar it was then measured against.
3. **Build and install-time scripts as their own thing.** The starting list has "the build scripts it runs" attached to CI. The xz and Nx cases show the same risk in files that are not CI configuration at all.
4. **Opaque content.** Binary or minified files that no reviewer, and no Self-review, can read.

## How often would the list fire

No published figure was found for how often ordinary pull requests touch any of these areas. **[NF]** So a rough one was measured.

**Method [M].** Three public application repositories were cloned without file contents (commits and trees only): `mastodon/mastodon` (Rails, 2026-08-28 to 2026-12-23), `getsentry/sentry` (Django and TypeScript, 2026-09-01 to 2026-12-25) and `grafana/grafana` (Go and TypeScript, 2026-10-01 to 2026-12-24). All three mostly squash-merge, so one commit on the main branch is roughly one pull request; the few merge commits were skipped. Commits by bots, dependency-update tools, release tooling and translation sync were removed, leaving 979, 6,957 and 3,552 commits. Each commit's file list was matched against regular expressions per area. The script was throwaway and is not kept; the patterns are the ones in the "recognise" column of the proposed list.

**Limits.** These are stand-ins, not the real test. A path pattern cannot see content (a removed permission check in a file with an ordinary name), so it undercounts. A name keyword such as `session` or `token` matches unrelated files, so it overcounts. "Manifest changed" includes version bumps, not only new dependencies. The repositories are large, multi-team and mature; a small product repository will differ. Treat every number as an order of magnitude.

| Stand-in | mastodon | sentry | grafana |
|---|---|---|---|
| Dependency manifest changed | 3.7% | 3.4% | 6.0% |
| Lockfile changed | 5.3% | 2.4% | 5.2% |
| CI configuration | 2.8% | 1.7% | 3.3% |
| Deployment and infrastructure files | 0.7% | 0.2% | 0.5% |
| Build scripts and hooks (includes `bin/`, `scripts/`) | 0.2% | 1.0% | 2.9% |
| Migrations and schema files | 1.7% | 3.4% | 1.3% |
| Agent and review configuration | 0.0% | 2.0% | 5.8% |
| Lint and test configuration | 1.2% | 0.5% | 1.0% |
| Test files deleted, no source file deleted | 1.1% | 0.7% | 1.0% |
| Committed env, key and credential files | 0.6% | 0.1% | 0.1% |
| Licence files | 0.0% | 0.1% | 0.1% |
| Path contains an access-control keyword, non-test | 4.4% | 6.5% | 11.3% |
| Path contains a money keyword, non-test | 1.0% | 3.1% | 1.2% |
| Path contains a crypto or security-control keyword, non-test | 0.2% | 0.6% | 1.0% |
| Path contains an email or webhook keyword, non-test | 2.0% | 3.2% | 0.9% |
| **Proposed list, all stand-ins together** | **16.4%** | **20.9%** | **25.7%** |
| Proposed list, path-only areas (no keywords) | 10.5% | 10.6% | 15.9% |
| For contrast: any test file touched | 18.7% | 77.2% | 77.1% |
| For contrast: any file under a `config` or `settings` path | 12.0% | 8.3% | 6.1% |

Reading it **[I]**:

- The list as proposed would send somewhere between one in ten and one in four ordinary changes to the Operator first. The true figure for a small repository is probably nearer the low end, because name keywords overcount and because a solo product has less platform churn.
- Access control is the largest single contributor and the hardest to pin to paths. It is also the area with the most agreement across sources, so it stays, but its wording should be about behaviour (who may do what), not file names.
- Agent and review configuration is 0% in one repository and nearly 6% in another. In the two where it fires, almost all of it is `AGENTS.md`, `.agents/` and `CODEOWNERS`. A repository that keeps its skills in-tree and has Workers maintain them will see this area fire on exactly those Tasks, which is the intent.
- Dependencies can be roughly halved by counting only a **new** dependency or a new source, not a version bump. That narrowing was not measured, since it needs file contents.

## Proposed list

Twelve Sensitive Areas. "Security review helps" is a judgement on whether adding a security review to the Self-review is worth it for that area, for [ticket 19](../issues/19-sensitive-area-list.md) to use; it is **[I]** throughout. The "fires" column is **[M]** where a percentage is given and **[I]** otherwise.

| # | Sensitive Area | A Worker recognises it by | Fires on ordinary feature work | Security review helps | Main support |
|---|---|---|---|---|---|
| 1 | **Access control**: who can sign in and what they may do. Sign-in, sessions, tokens, password handling, roles, permission checks, database or storage security rules. | A guard on a route or handler added, removed or changed (`authenticate`, `authorize`, `login_required`, `permission_classes`, policy classes, middleware order). Role or scope definitions. `CREATE POLICY`, `firestore.rules`, `storage.rules`. Session or cookie settings. Paths named for auth, session, permission, policy, OAuth, SAML. | Occasional. 4% to 11% by name keyword, which overcounts. | Yes | GL-CR, GL-OWN, GL-APPSEC, CC-APPR example classifier, CC-MODES, starting list |
| 2 | **Secrets, cryptography and existing security controls**: anything that holds a credential, or that weakens a protection already in place. | A literal key, token or password; a committed `.env*`, `*.pem`, `*.key`; a new secret name. Hashing, signing, encryption or random-token code. Certificate checking turned off (`verify=False`, `InsecureSkipVerify`, `rejectUnauthorized: false`, `--insecure`). Edits to sanitisers, content security policy, CORS, security headers, rate limits, URL or path validators. | Rare. Under 1.5% by path and keyword. | Yes | GL-OWN `[Application Security]`, GL-APPSEC, OSSF-AI, CC-MODES, ANT-AUTO |
| 3 | **Money**: payments, billing, pricing, and what is free versus paid. | Payment-provider SDK calls or webhooks. Price, plan, quota or entitlement constants. Currency arithmetic. Paths named for billing, payment, invoice, subscription, checkout. | Rare to occasional, by product. 1% to 3% by name keyword. | Partly | Starting list, CC-APPR ("two people for billing code"). No incident found. **[NF]** |
| 4 | **CI and release pipeline**: what runs on the pull request and what publishes. | `.github/workflows/**`, `.github/actions/**`, `.gitlab-ci.yml`, `.circleci/`, `Jenkinsfile`, `.buildkite/`. Release and publish configuration. Within them: `pull_request_target`, wider `permissions:`, a new secret reference, an action referenced by tag, a removed or `continue-on-error` job. | Rare. 2% to 3%. | Yes | OWASP-CICD 4 and 1, GH-ACT, GL-OWN, SCORECARD, Nx and tj-actions incidents, starting list |
| 5 | **Deployment, hosting and infrastructure**: where and how the software runs. | `Dockerfile*`, compose files, `*.tf`, Pulumi, CDK and CloudFormation files, Kubernetes manifests, Helm charts, `Procfile`, `vercel.json`, `fly.toml`, `netlify.toml`. DNS, certificate and IAM definitions. Production environment values. | Rare. Under 1%. | Yes | CC-MODES, Amazon's account of its December 2025 event, starting list |
| 6 | **Build, install and hook scripts**: code that runs on a developer's machine or in CI, not in the product. | `Makefile`, `Rakefile`, `justfile`, `build.rs`, `setup.py`. The `scripts` block of `package.json`, above all `preinstall` and `postinstall`. Git hook configuration (`.husky/`, `.pre-commit-config.yaml`, `lefthook.yml`). `.npmrc`, `.yarnrc`, `.devcontainer/`, `.vscode/tasks.json`, `.vscode/settings.json`, `.envrc`. | Rare. 0.2% to 3%, the high end from counting every file under `scripts/`. | Yes | OWASP-CICD 4 (indirect form), CC-MODES protected paths, xz and Nx incidents, starting list |
| 7 | **Dependencies and third-party code**: a package, action, base image or copied code the repository did not have before. | A name in a manifest that was not there before. A lockfile change with no manifest change. A git or URL dependency; a changed registry. A new `uses:` in a workflow; a changed `FROM`. `.gitmodules`. A vendored directory, a binary, an archive or a minified bundle added. A licence file changed. | Occasional. Manifests change in 3% to 6% of commits; new dependencies are a subset. | Partly (it cannot vet the package) | K8S, GL-CR, RUST, CHROMIUM, OSSF-AI, OWASP-CICD 3, package-hallucination study, SCORECARD `Binary-Artifacts`, starting list |
| 8 | **Database schema and bulk data changes**: anything that alters stored data in place. | New or changed files under `db/migrate/`, `migrations/`, `alembic/versions/`, `prisma/migrations/`; `schema.rb`, `structure.sql`, `schema.prisma`. SQL with `ALTER`, `DROP`, `TRUNCATE`, or `DELETE`/`UPDATE` without a narrow condition. Backfill and one-off data scripts. `delete_all`, `destroy_all`, new cascading deletes. | Rare. 1% to 3%. | Partly | GL-CR, GL-DANGER, CC-APPR example classifier, CC-MODES, ANT-AUTO incident log, starting list |
| 9 | **Messages to real people**: email, SMS, push notifications, posts to chat, webhooks to third parties. | A new mailer, template or notification class. Changed recipients or changed conditions for sending. Calls to an SMTP, email, SMS or push provider. A new outbound webhook. | Rare to occasional. 1% to 3% by name keyword. | No | Starting list; CC-MODES only by analogy (content sent to other people). Thinnest support on the list. |
| 10 | **Personal or confidential data going somewhere new**: a third-party service, analytics, logs, or an export. | A new outbound host or base URL. A new analytics or telemetry event carrying user fields. A log line that prints a request body, a user record or a token. A new export or download endpoint. A new stored field holding personal data. | Occasional, and the hardest to recognise from a diff. Not measured. | Yes | GL-APPSEC (data classes), GL-CR (telemetry reviewer), GOOGLE-CR (privacy), OSSF-AI, CC-MODES ("Sending sensitive data to external endpoints") |
| 11 | **Agent, review and repository rules**: files that tell agents what to do or decide how changes are reviewed. | `AGENTS.md`, `CLAUDE.md`, `.claude/**`, `.agents/**`, `.codex/**`, `.cursor/**`, `.mcp.json`, skill files, `REVIEW.md`, `CODEOWNERS`, approval-policy files, branch rules kept as code, `.gitattributes`. Path alone is enough. | Rare in most repositories. 0% to 6%; high only where agent files are actively maintained. | Yes | CC-APPR protected files, CC-MODES protected paths, CODEX, GL-CR and GL-AI, CVE-2025-53773, CVE-2025-54135 |
| 12 | **Weakened verification**: the change lowers the bar it is then measured against. | Test files deleted with no matching source deletion. Tests newly skipped (`.skip`, `xit`, `@pytest.mark.skip`, `t.Skip`). Assertions removed or loosened. Many snapshots regenerated. Lint, type-check or coverage configuration loosened. Suppressions added (`eslint-disable`, `@ts-ignore`, `# type: ignore`, `# noqa`). Commits made with `--no-verify`. | Rare. About 1% for test-only deletions, about 1% for lint and test configuration. | Partly | ImpossibleBench, CC-MODES, GL-APPSEC ("Modification of any pipeline security checks or scans"), ANT-AUTO ("retried with a skip-verification flag") |

Notes on the list:

- **What is new against the starting list**: areas 11 and 12 are additions. Area 2 is an addition (the starting list had access and identity but not secrets or existing controls). Area 6 is split out from "deploy, CI or hosting config, or the build scripts it runs". Area 10 is a widening of "sent email" to cover data, not only messages. Everything else is the starting list, reworded so it can be recognised from a diff.
- **Area 11 matters more in Brig than elsewhere** **[I]**. Ticket 07 decided that a repository extends the list only through its own agent instructions. So a Worker that edits those instructions is editing the list, and the verification steps, for every later Worker. GitLab states the general form of this: "a mistake affects every contributor's agent sessions rather than a single runtime code path." **[V]**
- **Area 12 matters more in Brig than elsewhere** **[I]**. The Verdict rests on the Self-review and on the repository's own checks. A change that weakens those checks makes its own good Verdict less trustworthy, and it is the one failure the published evidence shows agents doing unprompted.
- **If the list must be shorter** **[I]**: merge 4 and 6 (as the starting list had them), and drop 10, which is the hardest to recognise and overlaps 2 and 9. That gives ten. Cutting further would mean dropping 3 or 9, the two with the least evidence, though both come straight from the Operator's starting list.
- **Path-only areas can be decided without a model** **[I]**. Areas 4, 5, 6, 7, 8 and 11 are almost entirely recognisable from file paths, which matters because Claude Approvals' own documentation warns that a model's answer about a pull request can be steered by the pull request. A deterministic path check for these six, with the Worker's judgement adding the rest, would be harder to talk around. Whether Brig does that is a design question for ticket 19 or the loop skill, not a finding.

## Candidates considered and set aside

| Candidate | Who lists it | Why set aside |
|---|---|---|
| Handles user-supplied input | GL-APPSEC ("Dealing with user supplied data"), OSSF-AI | Describes nearly every feature. Better handled by the security review that the Self-review already runs at higher Risk Levels. **[I]** |
| Adds or changes an API endpoint | GL-APPSEC | Most backend feature work does this. The part worth gating, an endpoint with no access check, is area 1. **[I]** |
| Adds a database query | GL-APPSEC, GL-CR ("expensive queries") | Same. The irreversible part is area 8. **[I]** |
| Touches any test file | none as a gate | 19% to 77% of commits. **[M]** Only the weakening kind is kept, as area 12. |
| Touches any configuration file | none as a gate | 6% to 12% of commits by path. **[M]** The parts that matter are in areas 2, 4, 5 and 6. |
| Any change to a lockfile, or any version bump | RUST (a warning comment, not a gate), K8S (gate on `go.mod` and `go.sum`) | 2% to 5% of non-bot commits **[M]**, and Claude Code's default allows "Installing dependencies declared in your lock files or manifests". **[V]** Kept only as "new dependency or new source"; a lockfile change with no manifest change stays in as a signal under area 7. A bump can still be malicious (the Nx case), so this is a real trade, not a free one. **[I]** |
| Feature flags and default settings | CC-MODES ("Toggling, ramping, or deleting a production feature flag"), GL-CR (application limits) | The vendor rule is about flipping a live flag, which is an action. In a diff, a flag is how risky work is made safe, so gating it punishes the careful route. **[I]** |
| Breaking change to a public interface | K8S (API reviewers), GL-CR | A correctness and compatibility risk, not a "must see first" one. Belongs in the Risk Level assessment. **[I]** |
| User-visible behaviour or interface changes | CC-APPR example classifier rates this "medium" | Medium, by the vendor's own example. Belongs in Risk Level and in the planner's check for interface changes. **[I]** |
| Product or business decisions (pricing, public copy) | Starting list's fourth category | Not recognisable from a diff; it is a property of the Task's assumptions. Pricing itself is in area 3. The rest belongs to the planning Stage. **[I]** |
| Concurrency, performance-critical paths, caching | GOOGLE-CR | Not recognisable from paths, and a wrong guess is cheap to fix after review. Risk Level. **[I]** |
| Accessibility and internationalisation | GOOGLE-CR, GL-OWN (localisation owners) | Quality concerns with their own review; no source treats them as a gate on automation. **[I]** |
| Size of the change | none as an area | A Risk Level input, and already handled by splitting into a stack. **[I]** |
| Code crossing a privilege or process boundary | CHROMIUM | Specific to sandboxed multi-process programs. A repository that has such a boundary should add it through its own agent instructions. **[I]** |
| Licence files, as a separate area | GL-CR, K8S, RUST, CHROMIUM | Fires about 0.1% of the time **[M]**, so the cost is a line in the skill, not noise. Folded into area 7, where the licence question actually arises. |
| Images and fonts, under "opaque content" | SCORECARD treats binaries as unreviewable | Interface work adds images constantly. Area 7 is worded to catch executables, archives and minified code, not media. **[I]** |
| Run-time actions: force-push, deleting branches, running a deploy, `rm -rf` | CC-MODES, CODEX, ANT-AUTO | Not properties of a diff. In Brig these are the Sandbox's and the host side's job, since the Worker cannot push or open a pull request itself. Out of scope for a Sensitive Area list. **[I]** |

## What could not be established

- No source publishes a list of code-change categories that need a person's review specifically for autonomous coding agents. Every vendor source is about run-time actions or about paths the customer chooses. **[NF]**
- No published base rate for how often pull requests touch these areas. The measurement here is three repositories and path stand-ins. **[NF]**
- No incident was found in which an autonomous agent's change to billing code or to outbound email caused harm. Areas 3 and 9 rest on the starting list and on vendor examples. **[NF]**
- The Replit incident could not be traced to a primary source, and the cause of the AWS December 2025 event is disputed between the press and Amazon. Neither is load-bearing for the list.
- The OWASP agentic Top 10 mitigations and the SLSA source requirements were not read.
- How well a Worker actually recognises areas 1, 2, 10 and 12 from a diff is untested. Those four depend on reading content, not paths.

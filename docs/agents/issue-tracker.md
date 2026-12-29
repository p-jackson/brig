# Issue tracker: GitHub

New tickets for this repo are GitHub issues in `p-jackson/brig`. Use the `gh` CLI for all operations.

## What stays in `.scratch/`

The tracker was local markdown until build ticket 16, and what was written then stays where it is.

- **The spec** is `.scratch/v1-spec/spec.md`, with its map, research and prototypes beside it. It is not copied into an issue. A ticket links to the sections it builds.
- **Build tickets 01 to 16** are the files in `.scratch/v1-build/issues/`. All sixteen are finished and none is ported. Their `## Comments` hold what each one left for a later ticket, so read the ones a new ticket names.
- **Nothing new is added under `.scratch/`.** A new ticket or spec is a GitHub issue.

## Conventions

- **Create an issue**: `gh issue create --title "..." --body "..."`. Use a heredoc for multi-line bodies.
- **Read an issue**: `gh issue view <number> --json number,title,body,labels,assignees,comments`.
- **List issues**: `gh issue list --state open --json number,title,body,labels,comments --jq '[.[] | {number, title, body, labels: [.labels[].name], comments: [.comments[].body]}]'` with appropriate `--label` and `--state` filters.
- **Make an issue a sub-issue of a parent**: `gh issue create --parent <parent> ...`, or `gh issue edit <parent> --add-sub-issue <child>` afterwards.
- **Blocking**: GitHub's **native issue dependencies**, the canonical, UI-visible representation. Add an edge with `gh issue create --blocked-by <n>,<n> ...` or `gh issue edit <child> --add-blocked-by <blocker>`. A ticket is unblocked when every blocker is closed.
- **Count open blockers**: `gh api repos/p-jackson/brig/issues/<n> --jq .issue_dependencies_summary.blocked_by` (open blockers only; 0 means startable). `gh issue view <n> --json blockedBy` also lists closed blockers, so filter it: `--jq '[.blockedBy.nodes[] | select(.state == "OPEN")] | length'`.
- **Comment on an issue**: `gh issue comment <number> --body "..."`
- **Apply / remove labels**: `gh issue edit <number> --add-label "..."` / `--remove-label "..."`
- **Close**: a pull request that finishes a ticket says `Closes #<number>` in its description, so that merging it closes the ticket and unblocks the ones behind it. To close by hand, post the explanation with `gh issue comment <number> --body "..."`, then `gh issue close <number>`. On an already-closed issue, `gh issue close --comment` drops the comment and still exits 0.
- **What a ticket left for later**: before closing, comment on the issue with what was built differently from what it asked and what a later ticket has to pick up, as the `## Comments` of the local tickets do.

Infer the repo from `git remote -v`; `gh` does this automatically when run inside a clone.

## Picking up a ticket

Several agents work through these tickets in parallel, and an assignee is what tells the others that a ticket is taken. An agent has no GitHub user of its own, so it assigns the ticket to whichever account `gh` is signed in as, which `gh` calls `@me`. Claim a ticket before any other work on it, including reading the code or making a branch, and also when the Operator named the ticket.

1. **Find a free one**, unless you were given one. This lists the open tickets with no assignee and no open blocker, oldest first: `gh issue list --state open --label ready-for-agent --search "no:assignee -is:blocked sort:created-asc" --json number,title --jq '.[] | "#\(.number) \(.title)"'`.
2. **Claim it**, checking the assignee again in the same command, because the list can be out of date: `[ "$(gh issue view <n> --json assignees --jq '.assignees | length')" = 0 ] && gh issue edit <n> --add-assignee @me`.
3. **If it already has an assignee, it is taken.** Pick another, or ask if the Operator named this one. Agents share that account, so a ticket assigned to `@me` is not yours unless this session claimed it or the Operator asked you to carry it on.
4. **If you stop without finishing**, comment with where the work stands, then release it: `gh issue edit <n> --remove-assignee @me`. A ticket whose pull request is waiting to merge is not released.

## Labels

- `ready-for-agent`: fully specified, and an agent can pick it up.
- `ready-for-human`: needs the Operator's own hands, such as a run against the real `sbx` or on a Mac.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests; `/triage` reads this flag.)_

GitHub shares one number space across issues and PRs, so a bare `#42` may be either: resolve with `gh pr view 42` and fall back to `gh issue view 42`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue.

## When a skill says "fetch the relevant ticket"

Read it as in **Read an issue** above. A reference such as `.scratch/v1-build/issues/15-…` or "build ticket 15" is one of the local files.

## Wayfinding operations

Used by `/wayfinder`. The **map** is a single issue with **child** issues as tickets.

- **Map**: a single issue labelled `wayfinder:map`, holding the Notes / Decisions-so-far / Fog body. `gh issue create --label wayfinder:map`.
- **Child ticket**: an issue linked to the map as a GitHub sub-issue (see **Make an issue a sub-issue of a parent**). Labels: `wayfinder:<type>` (`research`/`prototype`/`grilling`/`task`). Once claimed, the ticket is assigned to the driving dev.
- **Blocking**: see **Blocking** under Conventions.
- **Frontier query**: list the map's open sub-issues with no assignee and no open blocker, in map order; the first wins. `gh api --paginate repos/p-jackson/brig/issues/<map>/sub_issues --jq '.[] | select(.state == "open" and (.assignees | length) == 0 and .issue_dependencies_summary.blocked_by == 0) | "#\(.number) \(.title)"'`.
- **Claim**: as in **Picking up a ticket**, the session's first write.
- **Resolve**: `gh issue comment <n> --body "<answer>"`, then `gh issue close <n>`, then add a context pointer (gist + link) under the map's `## Decisions so far` heading.

The v1 spec's own map is the local file `.scratch/v1-spec/map.md`, and it is finished.

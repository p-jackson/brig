# External Tickets

Type: grilling
Status: resolved
Blocked by: 06

## Question

How far does the link between a Task and a Ticket in Linear or GitHub go?

- Whether a Task only stores the identifier, or the Coordinator or Lead also reads the Ticket to fill in the Task.
- Whether anything is ever written back to the Ticket.
- Who holds the credentials for the external trackers.
- Whether this belongs in v1 beyond storing the identifier.

Facts from [the Task model](06-task-model.md) that bear on this:

- A Task carries an optional Ticket identifier. Report Tasks (research, prototyping) are expected to have none.
- Only the host side creates Tasks, and planning is a Lead skill that adds them in bulk, so reading a Ticket to fill in a Task would be the Lead's work.
- The Coordinator does not track merges, so it has no event of its own to write back to a Ticket beyond "pull request opened".

## Answer

Settled with the Operator over three rounds. `GLOSSARY.md`: the Ticket entry now says several Tasks may refer to one Ticket and that a Worker reads it from the tracker. ADR: [a Worker reads its Ticket from the tracker](../../../docs/adr/0005-worker-reads-its-ticket-from-the-tracker.md).

### What a Task stores

- **The identifier only.** An optional Ticket identifier in one of two shapes: `ENG-123` for Linear, `owner/repo#12` for GitHub. The Coordinator refuses anything else, including a bare `#12`, because a Project is not a repository and a Ticket can live in a different repository from the code. The list of shapes is fixed and extended when the Operator wants a third tracker.
- **Any Task Kind.** A report Task may carry a Ticket too. This relaxes the Task model, which expected none.
- **One Ticket per Task, many Tasks per Ticket.** No uniqueness rule across Tasks.
- **"Part of" mark.** A yes/no field on the Task, set by the host side, saying this Task is only part of its Ticket. Off by default.
- **Title and description.** A title is always required. The description is optional when the Task has a Ticket and required when it has none. When the Lead splits a Ticket into several Tasks, each description says which part the Task covers.
- **No wholesale copying.** The Lead does not copy a Ticket into a Task. There is no wider rule about what text may sit in the database: plans, reviews and Verdict reasons that restate a Ticket are fine.

### Who reads the Ticket

- **The Coordinator** makes no calls to a tracker in v1 and holds no tracker credentials. This is not a principle. If it ever needs to, it would shell out to a CLI and still hold no credentials.
- **The Lead** reads Tickets in order to plan: to split them, set dependencies and pick the Repository. It uses whatever the host has. `gh` is logged in on this machine; nothing here reads Linear today, and adding a Linear tool to the Operator's own Claude Code is outside Brig.
- **The Worker** reads the Ticket itself, body and comments, during the plan Stage and again whenever it needs to. The plan Attachment is the record of what it understood.
  - GitHub: with the GitHub credentials it already holds.
  - Linear: with a read-only key limited to the teams the Operator chooses, injected by the sbx proxy so the Worker cannot read the key. The Operator accepted that a Worker can then read every issue in those teams.
- **A Ticket the Worker cannot read** (no credentials for that tracker, no access, Ticket gone): the Worker says it is stuck and waits for the Operator. There is no fallback where the Lead copies the text in.

### Writing back

- Brig writes nothing to a Ticket: no comments, no status changes.
- The Worker's pull request mentions the Ticket, and the tracker's own automation does the rest. This is the mechanism relied on to keep Ticket status current.
  - By default a closing word ("Fixes ENG-123"), so the tracker closes the Ticket on merge.
  - For a "part of" Task, a non-closing word ("Part of ENG-123", "Refs owner/repo#12"), so the first merge does not close a shared Ticket.
- The Repository's own pull request conventions decide the wording. What Brig requires is that the mention is one the tracker picks up.
- A report Task links nothing back, because it has no pull request.

### How Tickets come in

- v1: the Operator names Tickets and the Lead adds Tasks through the host CLI.
- Deferred past v1: Lead skills that watch a tracker and add Tasks automatically. They would drive the same host CLI and need nothing from the Coordinator. The guard against strangers' text belongs in those skills: take only Tickets assigned to or labelled by the Operator.

### Facts looked up

- Linear personal API keys can be created with only the Read permission and limited to specific teams. Nothing narrower (a single issue or project) is documented. https://linear.app/docs/api-and-webhooks
- A key is sent as `Authorization: <key>` to `https://api.linear.app/graphql`. Linear has no official general CLI. https://linear.app/developers/graphql
- Linear's MCP server has a read-only endpoint, `https://mcp.linear.app/mcp/readonly`, and accepts an API key as a bearer token. https://linear.app/docs/mcp
- Linear's GitHub integration links a pull request by a magic word plus the identifier in its title or description. Closing words ("fixes", "closes", "resolves") move the issue to its merge status on merge; "ref", "refs", "part of", "contributes to" link without that. By default an opened pull request moves the issue to In Progress. The documented issue URL needs the workspace name: `https://linear.app/<workspace>/issue/ENG-123`. https://linear.app/docs/github
- sbx can bind a custom secret to one Sandbox and one host, injected by the proxy over HTTPS with no global setting changed (the setting was only needed for plain HTTP). The command is experimental. See [sbx mechanics](01-sbx-mechanics.md) and [sbx trial](15-sbx-trial.md).

### Considered and dropped

- Storing the Ticket's URL: the Operator prefers the identifier, and the two trackers' identifiers are easy to tell apart.
- The Lead copying the Ticket into the description so the Task stands alone: the Operator does not want company Tickets copied wholesale into the database.
- The Worker reading the Ticket only once, at the plan Stage: no reason to limit it.
- Always using a non-closing mention: one Task per Ticket is the common case, and closing on merge is how Ticket status gets updated.
- A hard rule that the Coordinator never contacts a tracker: it has no need to in v1, and that is all.

### Passed to other tickets

- **[Worker provisioning](10-worker-provisioning.md)**: how the Linear key reaches a Sandbox, whether it is one key or one per Worker, and what a Worker with no Linear key looks like.
- **[Getting work out](09-getting-work-out.md)**: the pull request must mention the Ticket, closing or not according to the "part of" mark.
- **[Board](11-board.md)**: linking an `ENG-123` identifier needs the Operator's Linear workspace name from somewhere.
- **[Factory loop](07-factory-loop.md)** (resolved, comment added): there is still no intake Stage, but the plan Stage now begins by reading the Ticket when the Task has one.
- **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)** (resolved, comment added): a Worker may hold read access to Linear teams, and a Ticket's text is one more way a Worker gets steered.
- **The Coordinator's interface** (map, not yet specified): the "part of" mark and the identifier's two shapes join the Task's fields; the description becomes optional when a Ticket is given.
- **The host CLI and the Lead's skills** (map, not yet specified): the planning skill reads Tickets with the host's own tools and does not copy them in.

## Comments

- **From [Worker provisioning](10-worker-provisioning.md).** Linear keys are one per team, not one for all: each is a global sbx secret for `api.linear.app` with the environment variable `LINEAR_API_KEY_<TEAM>`, and the Worker picks by the identifier's prefix. The Operator stores them; Brig does not touch them. The Worker reads a Ticket with a plain GraphQL request; no Linear MCP server is set up in v1. With no key for the team the Worker is stuck, and `brig task add` warns when sbx has no matching secret.

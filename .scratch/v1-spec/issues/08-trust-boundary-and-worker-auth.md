# Trust boundary and Worker auth

Type: grilling
Status: resolved
Blocked by: 01, 06, 15

## Question

What can an untrusted Worker do to the Coordinator, and how is that enforced?

- The threat model: what a misbehaving Worker might try, and what we do and do not defend against.
- How a Worker gets its token, and what ties a token to one Sandbox.
- What a token allows: claiming, editing only what it has claimed, and how much it may read about other Tasks.
- How tokens expire or are revoked.
- Which parts are security-critical enough to fuzz.

Facts from the sbx research that bear on this:

- The Sandbox name and id are visible inside as environment variables, but a process can change its own environment, so they prove nothing to the Coordinator.
- A token can reach a Worker as a creation-time env var (the Worker can read it) or as a proxy-injected secret (the Worker never sees it; experimental).
- Identity could instead come from network policy: allow rules scope to one Sandbox and one port, so one Coordinator port per Worker ties a connection to a Sandbox without any secret.
- Clone mode mounts the whole host repo read-only into the Sandbox, including untracked and ignored files such as `.env`. That belongs in the threat model.
- SSH agent forwarding is on by default and unrestricted, so a Worker can probably push as the Operator even with no GitHub token stored.

Facts from [the sbx trial](15-sbx-trial.md) that bear on this:

- A creation-time env var is readable inside, absent from `sbx inspect`, and stored in clear text in sbx's state directory on the host (owner-only permissions) until the Sandbox is removed.
- The proxy-injected secret works over plain HTTP to the host, but only with the global setting `secret.allowPlaintextHTTP=localhost`, only when bound to `--host localhost`, only on requests that go through the HTTP proxy, and on every `localhost` port the Sandbox may reach. For an existing Sandbox the env var is not populated, so the Worker must be handed the placeholder.
- A network rule for one host port, from the kit or from `sbx policy allow network --sandbox`, is enforced per port and per Sandbox. So a port per Worker does identify the Sandbox to the Coordinator.
- The Coordinator sees `Host: localhost:<port>` on proxied requests and `Host: host.docker.internal:<port>` on requests that bypass the proxy; both arrive.

Facts from [the Task model](06-task-model.md) that bear on this:

- A Worker never creates, edits, cancels or releases a Task. On the Task it has claimed it can add Attachments, give a Verdict, hand in a report, and say it is stuck.
- Attachments are free text written by an untrusted Worker. The trusted Lead reads reports, and a later Worker reads the Attachments left on a released Task and the reports of its dependencies. Both are routes for one Worker to try to steer the Lead or another Worker.
- A Worker is handed its own Task and what its dependencies produced. Whether it may read anything else is this ticket's to decide.
- Only structured values (a Verdict, the Operator's decisions) change a Task's state; an Attachment never does.
- A Worker's Repository is recorded by the host side, never reported by the Worker.
- Attachments are never removed, so their size and number need a limit.

## Answer

Settled with the Operator over three rounds. Term added to `GLOSSARY.md`: Host side. ADRs: [a Worker is identified by a token and its own port together](../../../docs/adr/0002-worker-identified-by-token-and-port.md) and [approve exists only on the board](../../../docs/adr/0003-approve-only-on-the-board.md).

### Threat model

- **The adversary** is a Worker that has been steered or simply misbehaves, acting with everything inside its Sandbox: arbitrary code, its own token, its network allowance. Web content a Worker reads is one of the ways it gets steered.
- **Defended by the Coordinator.** A Worker changing anything outside its claimed Task or doing anything reserved for the host side; passing as another Worker or as the host side; reading beyond what it is allowed; putting text in front of another Worker other than along a dependency; flooding or filling the Coordinator.
- **A leaked or shared token is in scope.** A Worker that obtains another Worker's token must not be able to write into that Worker's Task.
- **Each Worker port is a way out of the Sandbox that Brig adds**, so it is treated as attack surface: kept as small as possible, hardened and fuzzed.
- **Not defended.** Flaws in sbx's own isolation, other processes on the Operator's machine, a malicious Operator or Lead, and whether a Worker's Verdict or report is honest (Factory loop owns that).

### Worker identity

- The host side registers a Worker with the Coordinator, which mints a bearer token for it and gives it a port of its own. The Coordinator stores only a hash of the token.
- A token is accepted only on its Worker's port, and sbx network policy lets only that Worker's Sandbox reach the port. A token alone or a reachable port alone gets nothing.
- The token is readable by the Worker. A proxy-injected secret was set aside: it needs a global sbx setting changed and rests on an experimental feature.
- Tokens never expire, because a Worker may wait days for the Operator, and are never rotated in v1. The host side removes a Worker, which always works at once: the token is revoked, the port closes, and any claim the Worker holds is released in the same act. A Worker whose token is suspect is removed and a new one made.

### What a Worker may do and read

- **Do.** Ask for a Task, check in, and on the Task it has claimed add Attachments, give a Verdict, hand in a report, or say it is stuck. Nothing else, as the Task model set out.
- **Read, while it holds a Task.** For every Task in that Task's Project: what the host side wrote (title, description, Task Kind, Repository, dependencies, priority, Ticket identifier, host-side Attachments) and its state, including which Worker holds it and its pull request and branch once complete.
- **Read, Worker-written text.** Attachments, Verdict reasons and stuck reasons only on its own Task and its direct dependencies. This keeps one Worker's words from reaching another except along a dependency.
- **Never.** Anything from another Project, and anything at all while it holds no Task.

### The host side's doors

- Workers and the host side never share a listener. A Worker port serves Worker operations only.
- The host CLI reaches the Coordinator over a unix socket in the Operator's home directory, owner-only. A Sandbox has no path to it.
- The board's port does not rely on sbx policy alone, because one careless approval of a pending network request would open it to a Worker. It requires a session that only `brig` on the host can start (a one-time link), checks the `Host` and `Origin` headers, and has no route that changes anything on a GET.
- **Approve is board-only.** The host CLI has no approve command, so a Lead steered by Worker text cannot let a change out. Send back, reject, guidance and release stay in the host CLI and are open to the Lead.

### Worker-written text

- **Label, don't filter.** The Coordinator never inspects Attachment content. Every Attachment records who wrote it: which Worker, or the host side.
- **To the Lead.** The host CLI prints Worker-written text raw, inside marked blocks that name the Worker, and the Lead's skills say to treat it as data.
- **On the board.** Markdown is rendered to HTML on the server. Raw HTML in it is escaped and shown as text. Links are not clickable: the link text and the full URL are shown as plain text. Images load, over `https` only, so a Worker cannot point the Operator's browser at `http://localhost` or the local network. A content security policy backs this up: no inline scripts, nothing but `https` images from other origins.

### Hardening the Worker ports

- Bound to `127.0.0.1`. No TLS.
- A small fixed set of operations, defined by a schema. Malformed input is refused.
- Hard caps on everything a Worker supplies, enforced before a message is decoded where the protocol allows it. Defaults, changeable in configuration: 1 MiB per Attachment, 200 Attachments per Task, a cap on any request body, and a request rate limit per Worker.
- Every refusal (bad token, token on the wrong port, over a limit) is recorded and shown to the Operator.

### Protocol requirements

The Operator wants gRPC or something equally typed, not hand-written JSON, with the choice resting on crate quality. This ticket sets the requirements; [Engineering baseline](14-engineering-baseline.md) chooses, using [Typed wire protocol](17-typed-wire-protocol.md).

- Defined by a schema that the Coordinator and both CLIs are generated from or share.
- Typed at both ends, with malformed input refused.
- Size caps enforced before decoding.
- Proven to get from a Sandbox to the host by the route sbx allows.
- Decoders that can be fuzzed directly.
- Protobuf tolerates unknown fields by design. If a protobuf design wins, the rule becomes: unknown fields are never stored or acted on, and every message passes a checked conversion into domain types.

### Fuzz targets

- Every decoder for a Worker request, and the token check.
- A stateful test that sends random sequences of Worker calls and asserts that nothing outside the caller's claimed Task ever changes and no host-side transition ever happens.

### Sandbox rules

- **A clean checkout.** A Sandbox is created from a checkout Brig keeps for each Repository, never from the Operator's working directory, because clone mode mounts the whole source directory into the Sandbox, ignored files such as `.env` included. If the Operator runs sbx by hand on a working directory, Brig cannot stop it.
- **No SSH agent.** A Worker is never created with a forwarded SSH agent, which would hand it every key the Operator has loaded. The stored GitHub token is its only route to GitHub.

### Considered and dropped

- One Worker port sorted by credential, shared with the host side: one bug in the sorting would give a Worker host-side powers.
- A Worker reading only its own Task and its dependencies' output: the Operator wants Workers to have the Project's plan as context.
- A Worker reading every Attachment in its Project: a steered Worker's text would reach every Worker that browses.
- Scanning or sanitising Attachment text: a deterministic service cannot do it reliably.
- Worker text as plain text only on the board: the Operator wants it rendered.
- Images never loaded on the board: the Operator trusts the browser with untrusted image files. The `https`-only rule and no state change on GET cover what is left.

### Passed to other tickets

- **Worker provisioning**: registering a Worker (which mints the token and assigns the port), delivering the token, adding the per-Sandbox network rule for that port, the clean checkout, creating without an SSH agent, and removing a Worker.
- **Getting work out**: with no SSH agent, the stored GitHub token is the only credential to scope. A pull request URL reported by a Worker is the Worker's claim; whether the Coordinator checks it is that ticket's to decide. Approve reaches the Worker from the board.
- **Board**: it must let the Operator approve, needs a host-started session, shows refusals and silent Workers, and renders Worker markdown under the rules above.
- **Engineering baseline**: the protocol choice, the markdown renderer and sanitiser, the fuzzing tools, and where the limits are configured.
- **The Coordinator's interface** (map, not yet specified): the Worker operations and read scope above are its Worker half.
- **The host CLI and the Lead's skills** (map, not yet specified): no approve command; Worker-written text in marked blocks.

## Comments

- **From [External Tickets](13-external-tickets.md).** A Worker may hold a second credential beside GitHub's: a read-only Linear key limited to chosen teams, injected by the sbx proxy ([ADR](../../../docs/adr/0005-worker-reads-its-ticket-from-the-tracker.md)). It can read every issue in those teams, which the Operator accepted. A Ticket's body and comments are one more kind of outside text that can steer a Worker. A Task's fields gain a "part of" mark, which a Worker may read like the rest of what the host side wrote.
- **From [Worker provisioning](10-worker-provisioning.md).** Two changes to what this ticket assumed. The clean checkout is made by the Operator and checked by Brig, which refuses one with modified, untracked or ignored files before every Sandbox it creates. A Repository may have a host-side setup script that deliberately copies chosen files into a new Sandbox; it must live outside every registered checkout so a Worker cannot change it. The no-SSH-agent rule is kept by removing `SSH_AUTH_SOCK` from the environment `sbx` runs in, and a self-check inside the new Sandbox confirms no agent is present.
- **From [Getting work out](09-getting-work-out.md).** Clone mode, which this ticket assumed, is now a decision ([ADR](../../../docs/adr/0008-workers-run-in-clone-mode.md)). A Worker's GitHub token has write access, and is a fine-grained one limited to its one Repository, because Workers push and open their own pull requests ([ADR](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md)). So approve on the board guards against a steered Lead and not against a steered Worker, which can push without it; the approve ADR's wording was corrected. The Coordinator checks a reported pull request for shape only and makes no call to GitHub. It does read Worker-written commits, by fetching them into the Repository's registered checkout, and git's fetch is the supported way to read an untrusted repository.
- **From [Board](11-board.md).** The board can create a Task from a Follow-up. That turns Worker-written text into a host-written description, which every Worker on the Project may read, so the form shows the text for editing and says so. Ticket and pull request links on the board are clickable, because Brig builds or checks their addresses; links inside Worker-written text stay plain text.
- **From [Engineering baseline](14-engineering-baseline.md).** The protocol is gRPC on tonic and prost ([ADR](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md)), so Worker ports speak HTTP/2, with limits set by us because tonic's defaults are weak for an untrusted caller. Unknown fields are refused, not just dropped: a codec of our own re-encodes each decoded request and refuses it when the bytes differ. The token check sits ahead of all routing, since one placed on a single service tells a caller without a token which paths exist. Two fuzz targets join the three fixed here: the markdown renderer, and the validators for Worker-reported commit ids and pull request URLs. The tools are `cargo-fuzz` for the byte-level targets and `proptest-state-machine` for the stateful one.
- **From [Telling the Operator](25-telling-the-operator.md).** An Alert is a new place Worker-influenced events reach the Operator, so two limits were set. An Alert never carries a Worker's own words: not its stuck reason, and not the name of a Sensitive Area that a repository's own instructions define. And each Worker gets one Alert of each kind every 10 minutes, because saying "stuck" and resuming is an event a Worker can fire at will. A failed token check is the only refusal that raises an Alert, at most once an hour per Worker.
- **From [Usage accounting](29-usage-accounting.md).** A Worker may do one more thing: send its Usage, which is Claude Code's own export of each request's token counts ([ADR](../../../docs/adr/0011-usage-arrives-as-claude-codes-export-on-the-worker-port.md)). It arrives on the Worker's own port with the Worker's token, so "a token alone or a reachable port alone gets nothing" still holds, and a Worker may send it while it holds no Task. It is the one place a Worker port accepts a schema that is not Brig's, read leniently: a decoder of its own takes a fixed list of fields and ignores the rest, and joins the fuzz targets. The export also carries the Operator's email and account ids, prompts and tool calls, none of which is stored or logged. Usage is Worker-written and the Coordinator never acts on it. Its label fields are limited to 64 characters from a narrow set, which is why they are shown without marked blocks. A refused export is recorded like any other refusal. Rests on [Usage export trial](30-usage-export-trial.md).
- **From [Usage export trial](30-usage-export-trial.md).** The token in `OTEL_EXPORTER_OTLP_HEADERS` arrives as the same `authorization` header as any Worker call and passes the same check, ahead of routing. Three things for the limits:
  - A stale or wrong token is refused once per batch, up to one every 5 seconds, and a Worker that switches the metrics exporter on is refused once a minute and holds a second connection. So the recorded refusals repeat and want folding.
  - Any refusal of an export loses that Usage for good, a rate limit included. The request rate limit of a Worker port has to leave exports alone or sit well above one every 5 seconds.
  - The exporter reaches the port through sbx's forward proxy and `brig-worker`'s kind of client on the transparent path. Both arrive from `127.0.0.1` with the same `:authority`, so the port and the token remain the only identity.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** What a Worker may do is now a fixed list of nineteen calls beside the Usage export. The read scope set here is unchanged and is served by three calls. Three additions: `Declare` adds values to a Change of the claimed Task and removes nothing; `Hello` answers the Worker's own name and Repository with no Task held; and on its own Task a Worker reads what an earlier Claim left, marked with that Worker's name. The Coordinator fetches a commit inside the implement and report Moves, so those are the calls that make it run git on a Worker's say. The `brig-worker` version and kit hash are the host side's record and never the Worker's report. Check-ins are made by a hook in the Sandbox's Claude settings; a Worker can switch it off and then reads as silent.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** Four things on the host side's doors. The link that starts a board session never crosses the socket: the Coordinator opens the Operator's browser itself, so the Lead is never handed it; a Lead that edits the database file is not guarded against. Beside approve, two more functions exist only on the board: marking refusals seen and redeeming the link. Every host-side change is recorded with its door, board or socket. Guidance is a host call that adds an Attachment labelled `guidance`, open to the Lead like send back, reject and release.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). Three changes to the caps this ticket set. The 200 Attachments are counted for each Claim, not each Task, so a Task released and taken again starts with a full allowance. The "cap on any request body" setting is dropped: the Worker service takes 64 KiB, the Attachment upload takes the Attachment cap plus 16 KiB, and the Usage export 1 MiB. And the request rate limit is two buckets for each Worker: 60 calls at once and then one a second on Brig's own services, and 20 at once and then one a second for Usage exports. A request with a bad token is not rate-limited. "Recorded and shown to the Operator" now means one folded row for each Worker and kind of Refusal, which never holds a byte the Worker sent. A call that names a Task or Attachment the Worker may not read gets the same answer whether or not it exists.

### 2026-12-29: from Account reach into Workers

From [Account reach into Workers](38-account-reach-into-workers.md). A Worker's reach has one more entry, and it is the widest: the Operator's Claude account. A Session is signed in as the Operator, and sbx signs every request a Sandbox sends to Anthropic, `curl` included, so "everything inside its Sandbox" takes in the account's skills, connectors, artifacts, cloud scheduled tasks and profile ([Account reach trial](37-account-reach-trial.md)). The Operator accepted this and Brig neither narrows nor checks it. It is not on the list of what the Coordinator defends, and nothing in the protocol requirements or the fuzz targets changes. The Sandbox rules gain nothing: no rule for an Anthropic host, and the agent user keeps `sudo`.

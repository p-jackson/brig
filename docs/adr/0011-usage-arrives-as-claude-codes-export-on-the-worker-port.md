# Usage arrives as Claude Code's own export on the Worker's port

Every **Worker** runs on the **Operator**'s one Claude subscription, and the **Operator** wants to see which **Task** and which **Stage** spent the tokens, so as to try other models and effort levels. Brig counts nothing itself. Claude Code's own OpenTelemetry export is switched on in each **Sandbox**, with the request events only, and it is sent as OpenTelemetry's standard logs service to the **Worker**'s own **Coordinator** port with the **Worker**'s token. The **Coordinator** keeps one row for each request and ties it to a **Task** and a **Stage** by the **Worker** and the request's time. A trial had shown that the export agrees with the transcripts to the token, that it is the only source with both a time for each request and Claude Code's own background requests, and that it is a documented interface where the transcripts are not.

## Considered Options

- **A second port for each Worker, taking the export over plain HTTP with no token.** Already proven across the **Sandbox** boundary. Dropped because it would be the first door where a reachable port alone gets something, against [a Worker is identified by a token and its own port together](0002-worker-identified-by-token-and-port.md), and because it doubles the network rules. It stays the fallback.
- **Reading the transcripts inside the Sandbox**, from the **host side** or by `brig-worker` at each **Stage** report. No new door at all. Dropped because the format is undocumented and the transcripts lack the background requests, which were a third of the cache reads in the trial.
- **The export's counters.** One figure for each 60-second window, which cannot be tied to a **Stage**.
- **A separate collector the Coordinator knows nothing of.** It could not see the **Stage** reports that a request is tied to.

## Consequences

- A **Worker** port, which otherwise speaks only Brig's own schema through a codec that refuses unknown fields, accepts someone else's schema here and reads it leniently. The strict codec cannot apply: the messages come from another encoder and carry kinds of event Brig does not read. The service therefore has its own size cap and its own decoder, which takes a fixed list of fields from request events and ignores the rest, and it is fuzzed like every other decoder for a **Worker** request.
- The export also carries the **Operator**'s email and account ids, prompts and tool calls. None of it is stored or logged.
- **Usage** is the **Worker**'s own account. A **Worker** can stop or falsify it by editing a file in its **Sandbox**, so the **Coordinator** never acts on it.
- An arriving export is not a check-in and never counts against silence.
- When this was decided the export had crossed the **Sandbox** boundary only over plain HTTP, to a plain listener, with no token. A trial then showed that the gRPC export reaches the hardened listener with the **Worker**'s token and every limit switched on, so the fallback above was not taken.
- The same trial showed that the exporter never sends an export a second time. Whatever the **Coordinator** refuses, or misses while it is down, is lost, and nothing in the **Session** shows it. This is why the **Coordinator** answers every export it could decode with success, whatever rows it then drops.

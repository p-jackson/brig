# Telling the Operator

Type: grilling
Status: resolved
Blocked by: 11, 12

## Question

How does the Operator learn that something needs them when they are not looking at the board?

- Which events are worth interrupting for: a "review first" Verdict, a stuck Worker, a Task approved while its Worker is not checking in, a Worker gone silent, a request refused from a Worker, an "open the pull request" Verdict the Coordinator refused.
- By what route: nothing beyond the board, a browser notification from an open board page, a desktop notification, or a herdr toast with no pane.
- Who sends it. The Coordinator never knows herdr exists.

Facts that bear on this:

- [Board](11-board.md): every view shows how many Tasks wait for the Operator. Silence is shown after 15 minutes and raises no alert on the board. Refusals have their own view.
- [herdr integration](12-herdr-integration.md): herdr's agents list carries no signal for a waiting Task; a Worker waiting on a decision reads as "working". `herdr notification show` raises a toast tied to no pane, limited to one a second and dropped when no client is attached.
- The Operator works inside herdr, and answers a stuck Worker in its pane.

## Answer

Settled with the Operator over two rounds. Term added to `GLOSSARY.md`: Alert. No ADR: nothing here is hard to reverse.

### The rule

- **An Alert is for a moment when a Task cannot move until the Operator acts.** It is sent once, when that starts, and never repeated while it lasts. The board's count of waiting Tasks is the standing reminder.
- **One exception.** A failed token check raises an Alert although no Task is held up by it, because it is never an honest slip.

### What raises an Alert

- **A "review first" Verdict.** The Worker sits in a blocking call and reads as "working" in herdr, possibly for hours.
- **A Worker that says it is stuck.** herdr's own "needs attention" toast may also fire, but it says "claude" and only fires when the tab is in the background.
- **A silent Worker that holds a Task.** No check-in for 15 minutes (the board's setting). A Worker with no Task never counts, and neither does one whose Task waits for the Operator.
- **A failed token check** on a Worker's port, at most once an hour per Worker.

### What does not

- **Finished work.** A pull request opened unattended and a report handed in are never announced. The Operator: the whole point is to review good pull requests in their own time.
- **Every other refused request** (a skipped Stage, a limit, a malformed request). These only add to a count the board shows.
- **A refused "open the pull request" Verdict.** The Worker then gives "review first", which raises its own Alert.
- **"Approved, not yet opened."** The Operator is at the board when they approve, so the board says there that no Session is listening and shows `brig worker open <worker>`.
- **herdr's own toasts are left as they are**, including the "finished" toast a Session ended in loop mode can raise ([herdr integration](12-herdr-integration.md): Brig changes nothing in the Operator's herdr config).

### The route

- **A desktop notification, raised by a command.** One setting in Brig's configuration names the command. The default is `notify-send` on Linux and `osascript` on macOS. The Operator may point it at `herdr notification show` instead.
- **The Coordinator runs the command itself**, when it records the event. It knows only "a command from my configuration", so it still knows nothing of herdr or the desktop. It must therefore be started inside the Operator's desktop session, or the command cannot reach the notification daemon.
- **One setting, no switch per kind.** Leaving the command empty turns Alerts off.
- **Normal urgency by default**, so an Alert fades as any notification does. The Operator changes the command (for example `--urgency=critical`) to make it stay.
- **Clicking does nothing in v1.** The Alert says enough to find the Task on the board.

### The words

- **Fixed words and host-written text only**: the event, the Worker's name, the Task's title and the named causes. Never the Worker's own words, so a stuck Worker's reason is read on the board, where it is labelled.
- **Causes.** The twelve fixed Sensitive Area names, Watched Path labels and the Judgement Call kind are shown. A Sensitive Area that a repository's own instructions define is Worker-supplied text, so the Alert says "a repository-defined Sensitive Area".
- **No shell.** The setting is a list of arguments with `{title}` and `{body}` placeholders, each filled in as plain text inside its argument. Text is cut to a fixed length and control characters are removed.

| Event | Title | Body |
| --- | --- | --- |
| "Review first" Verdict | Brig: review needed | `api-2` · Task title · the named causes |
| Stuck Worker | Brig: Worker stuck | `api-2` · Task title |
| Silent Worker | Brig: Worker silent | `api-2` · Task title · no check-in for 15 minutes |
| Failed token check | Brig: token check failed | `api-2` |

The exact wording is the spec's to fix; the table shows what each may contain.

### Episodes and limits

- **A new episode raises a new Alert**: sent back and waiting again, stuck again after resuming, silent again after checking in.
- **A Worker cannot flood.** Each Worker gets one Alert of each kind every 10 minutes. Saying "stuck" and resuming in a loop is the only event a Worker can fire at will.
- **A restart repeats nothing.** A Task that was already waiting before the Coordinator restarted is not announced again.
- **A fresh 15 minutes after a restart or a wake.** No Worker counts as silent until 15 minutes after the Coordinator started or the machine woke, on the board too. Otherwise opening the laptop announces every Worker at once.
- **Several at once** go out one at a time, a second apart, which is herdr's limit.
- **No suppression when the board is open.** The Coordinator cannot know the Operator is looking at it.
- **Nothing is sent to the Lead.**

### When the command fails

- A failed or missing command is logged and shown as a line on the board. It is never retried and never holds anything up.
- The host CLI has a command that sends a sample Alert (`brig alert test` suggested), the only way to know the route reaches the screen.

### Details that follow

Not put to the Operator one by one.

- **An Alert held back by the 10-minute limit is sent when the limit ends, if its cause still holds.** Otherwise a Worker that resumes and is stuck again three minutes later on a new question would never be announced.
- **Silence is counted from the later of the last check-in and the moment the Task stopped waiting for the Operator.** So approving a Task whose Worker left hours ago raises nothing at once, and a "Worker silent" Alert follows only if nothing has picked the Task up 15 minutes later.
- **The Coordinator records each Alert it sent with the episode it belongs to**, which is what makes "once" survive a restart.
- The macOS default has to pass the text as arguments to a script (`on run argv`), not paste it into the script's source.

### Facts looked up

- On this machine `notify-send` is installed and a notification daemon (noctalia 5.8.0, on niri) answers on the session bus. No notification was sent.
- `herdr notification show <title>` takes `--body` and `--sound none|done|request`. herdr's config sets toast delivery to `terminal`.
- GitHub does not, by default, notify an account of its own activity, and Brig's pull requests are opened with the Operator's own token. The Operator chose not to be told about them all the same.
- Not checked: how noctalia renders markup or angle brackets in a body, and the macOS default, which was not run.

### Considered and dropped

- **A browser notification from the board page.** It needs an open tab and a permission, and stops when the tab closes.
- **A herdr toast as the built-in route.** It is dropped when no client is attached, and herdr answers "shown" even when nothing reached the terminal. It stays available through the command setting.
- **A separate watcher process that follows the board's stream.** When it is down the Operator hears nothing and cannot tell.
- **Announcing finished work, reminders, a switch per kind, and a click that opens the board.**

### Passed to other tickets

- **[Board](11-board.md)** (resolved, comment added): a count of refused requests, the line for a failing Alert command, what approve says when no Session is listening, and the fresh 15 minutes.
- **[Engineering baseline](14-engineering-baseline.md)** (resolved, comment added): the setting, the Coordinator running a command, and what to test.
- **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)** (resolved, comment added): no Worker-written text in an Alert, and the flood limit.
- **The Coordinator's interface** and **the host CLI and the Lead's skills** (map, not yet specified): see there.

## Comments

- **From [herdr trial](24-herdr-trial.md)**, run on 2026-12-28. Facts that bear on the herdr route. herdr's own toasts for a Worker pane fire as for any Claude pane ("claude finished: <workspace> · <n> · <tab>", "claude needs attention: …") and always say "claude", never the Worker's name. A Worker waiting in a blocking call reads as working, as expected. A Session that `brig` ends mid-turn shows as "done" and raises a "finished" toast when its tab is in the background, so loop mode can add toasts of its own. `herdr notification show <title> --body <text>` was run and reached the client's terminal as one notification reading `<title>: <body>`; herdr answered "shown" even for a client whose terminal was sent nothing, so that answer does not prove the Operator saw it.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** A check-in is any accepted call on Brig's own two services, and a hook makes one on a tool call at most every 5 minutes, so a long Stage with no Move does not read as silent. One gap stays: a single tool call longer than 15 minutes. A stuck Worker sits in the same `Wait` call as one that awaits a Decision. Rests on [Hook trial](36-hook-trial.md).

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The words are fixed. The four titles are final. The body's parts are joined with ` · `, the causes with `, `; the Task title is cut to 80 characters, at most three causes are named before "and N more", and the whole body is cut to 240 characters. The settings are `alert_command` and `silent_after_minutes`.

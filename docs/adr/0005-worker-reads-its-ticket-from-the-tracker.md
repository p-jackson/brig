# A Worker reads its Ticket from the tracker

A **Task** stores a **Ticket**'s identifier and nothing else from the tracker. The **Worker** that claims the **Task** reads the **Ticket** itself, with credentials it holds inside its **Sandbox**. The **Operator** did not want the **Lead** copying company **Tickets** wholesale into **Tasks**, and a **Worker** that reads the tracker sees the **Ticket** as it stands, comments included, each time it looks.

## Considered Options

- **The Lead copies the Ticket into the Task's description.** The **Task** would stand alone and a **Worker** would need no tracker access. Dropped because it duplicates company **Tickets** into the **Coordinator**'s database, and the copy goes stale when the **Ticket** changes.
- **The Coordinator fetches the Ticket and serves it to the Worker.** Keeps tracker credentials on the **Host side**, but gives a deterministic local service outbound calls and credentials it otherwise has no need for.

## Consequences

- An untrusted **Worker** holds read access to a tracker. Linear offers nothing narrower than a read-only key limited to chosen teams, so a **Worker** can read every issue in those teams, and it has network access to send that text elsewhere. The **Operator** accepted this.
- A **Task** with a **Ticket** does not stand alone. A **Worker** that cannot read its **Ticket** is stuck and waits for the **Operator**.
- What a **Worker** was told is not frozen with the **Task**: a **Ticket** can change while the **Task** is claimed, and the plan the **Worker** hands in is the only record of what it read.
- Every **Sandbox** that works **Tasks** with Linear **Tickets** needs a Linear credential delivered to it.

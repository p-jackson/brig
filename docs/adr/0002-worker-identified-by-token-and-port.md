# A Worker is identified by a token and its own port together

The **Coordinator** gives every **Worker** its own listening port and its own bearer token, and accepts the token only on that port. The sandbox tool's network policy lets only that **Worker**'s **Sandbox** reach the port. We chose two factors because each fails in a different way: a **Worker** can read its token and could leak it to another **Worker**, and a network rule can be widened by one mistaken approval of a pending request. With both, a leaked token does nothing from another **Sandbox**, and a policy mistake does nothing without the token.

## Considered Options

- **A token on one shared Worker port.** Simplest, but a token passed from one **Worker** to another would let the second write into the first one's **Task**, which is a way to pollute another **Worker**'s context.
- **A port per Worker and no token.** No secret to leak, but identity would rest entirely on the sandbox tool's policy staying correct.
- **A secret injected by the sandbox tool's proxy, never seen by the Worker.** The **Worker** cannot leak what it does not hold, but it needs a global setting changed for every **Sandbox** on the machine and leans on an experimental feature.

## Consequences

- The **Coordinator** opens and closes listeners as the **Host side** adds and removes **Workers**.
- No **Worker** port ever serves anything the **Host side** uses. The host CLI reaches the **Coordinator** over a unix socket, which a **Sandbox** has no path to.
- A token never expires and is never rotated. A **Worker** whose token is suspect is removed, which closes its port and releases its claim, and a new **Worker** is made.

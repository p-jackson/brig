# The Coordinator's interface is gRPC, carried by tonic and prost

The **Coordinator**'s interface is written as `.proto` files with two services, one for **Workers** and one for the **host side**, and is carried as gRPC by tonic and prost: unary calls only, cleartext HTTP/2, and a long poll for the wait on the **Operator**. The research had recommended the Connect protocol through connectrpc and buffa, because it was the only schema-first option that fitted plain HTTP/1.1, the one transport then proven to cross from a **Sandbox** to the host. A trial later showed cleartext HTTP/2 crosses too, so transport stopped sorting the candidates and the **Operator**'s stated test, crate quality, decided it. tonic is the only gRPC crate on blessed.rs and now sits in the official gRPC organisation, and prost is fuzzed continuously. connectrpc is nine months old with a breaking release about monthly, has no public way to refuse unknown fields, cannot switch off gRPC framing or HTTP/2 without serving code of our own, and is pinned to a buffa release that lacks the newer one's hardening for untrusted input. Topcoat already brings one fast-changing pre-1.0 crate that the project cannot avoid; a second was not wanted on the port that faces **Workers**.

## Considered Options

- **connectrpc with buffa (the Connect protocol).** Prototyped across the **Sandbox** boundary and working, with per-method size limits built in and HTTP/1.1 on **Worker** ports. Dropped for its age and churn on the untrusted side, and because its hardening rested on functions hidden from its documentation. It stays the fallback, from the same `.proto` files.
- **serde types in a shared crate over plain HTTP.** The strictest decoder and the fewest dependencies, but no schema language, and the **Operator** wants a typed contract and not hand-written JSON.
- **tarpc, a JSON-RPC crate.** Not HTTP, or still JSON with the most dependencies.

## Consequences

- **Worker** ports speak HTTP/2, a larger protocol than HTTP/1.1 to put in front of an untrusted caller. tonic's defaults are weak there, so the limits are ours to set: a cap on resets after protocol errors, on concurrent streams and on connections, a check of content type and method, and smaller flow-control windows.
- prost drops unknown fields silently. A codec of our own re-encodes each decoded request and refuses it when the bytes differ, for every method at once. That puts two rules on the schema: a `map` field is generated as an ordered map, and a `oneof` never has field numbers that straddle another field.
- A size cap is per service in tonic, so the **Attachment** upload gets its own instance of the service with its own cap.
- The token check sits in front of all routing, because a check placed on one service lets a caller without a token learn which paths exist.
- tonic drains calls in flight with no deadline, so shutdown needs one of our own or a held call delays it.
- When this was decided no gRPC call had crossed the **Sandbox** boundary. A trial then showed that it does, with these limits switched on and a call held for 10 minutes, so the fallback above was not taken.

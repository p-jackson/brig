// Our own script, loaded through asset!. Proves an external same-origin
// script runs under `script-src 'self'`.
document.documentElement.dataset.boardJs = "ran";

// The runtime exposes no connection state. This is the issue #637 workaround:
// a classic (non-module, non-deferred) script runs before the runtime module,
// so it can wrap the WebSocket constructor the runtime will later call.
const NativeWebSocket = window.WebSocket;
window.WebSocket = class extends NativeWebSocket {
  constructor(url, protocols) {
    super(url, protocols);
    if (protocols === "topcoat-runtime" || protocols?.includes?.("topcoat-runtime")) {
      this.addEventListener("open", () => { document.documentElement.dataset.probeConn = "up"; });
      this.addEventListener("close", () => { document.documentElement.dataset.probeConn = "down"; });
    }
  }
};

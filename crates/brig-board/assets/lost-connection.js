{
  const stopped = [];
  let isLost = false;
  let isShown = false;
  let current = null;
  let left = null;
  let hasTravelled = false;

  const lose = () => {
    isLost = true;
    if (isShown) return;
    isShown = true;
    const now = new Date();
    const banner = document.getElementById("lost-connection");
    const time = banner.querySelector("time");
    time.dateTime = now.toISOString();
    time.textContent = now.toLocaleString();
    banner.hidden = false;
    document.documentElement.classList.add("lost");
    for (const button of document.querySelectorAll("button:enabled")) {
      if (button.form?.method !== "post") continue;
      button.disabled = true;
      stopped.push(button);
    }
  };

  const regain = () => {
    if (!isLost) return;
    isLost = false;
    isShown = false;
    document.getElementById("lost-connection").hidden = true;
    document.documentElement.classList.remove("lost");
    for (const button of stopped.splice(0)) button.disabled = false;
    if (!hasTravelled) return;
    hasTravelled = false;
    dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
  };

  const end = ({ target }) => {
    if (target !== left) lose();
    left = null;
  };

  const reconnect = () => {
    if (isLost || current === null) return;
    isLost = true;
    left = current;
    current.close();
  };

  const stay = (event) => {
    if (isLost && event.target.closest("a[data-topcoat-link]")) event.preventDefault();
  };

  const wait = (event) => {
    if (!isLost) return;
    hasTravelled = true;
    event.stopImmediatePropagation();
  };

  const receive = (event) => {
    if (event.target === left) return;
    const { frame } = JSON.parse(event.data);
    if (frame.t === "snapshot" || frame.t === "swap") regain();
  };

  document.addEventListener("click", stay, { capture: true });
  addEventListener("popstate", wait, { capture: true });
  addEventListener("brig-reconnect", reconnect);

  window.WebSocket = class extends WebSocket {
    constructor(url, protocols) {
      super(url, protocols);
      if (protocols !== "topcoat-runtime") return;
      this.addEventListener("message", receive);
      this.addEventListener("close", end);
      current = this;
    }
  };
}

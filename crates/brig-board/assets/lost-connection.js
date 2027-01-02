{
  const stopped = [];
  let isLost = false;
  let isShown = false;
  let current = null;
  let left = null;
  let hasTravelled = false;
  let isLeftTooEarly = false;

  const pageOf = ({ pathname, search }) => `${pathname}${search}`;
  const isElsewhere = () => pageOf(location) !== document.body.dataset.address;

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

  const ofWhatIsShown = (message) => {
    const asked = JSON.parse(message);
    if (asked.path !== pageOf(location)) return message;
    return JSON.stringify({ ...asked, path: document.body.dataset.address });
  };

  const stay = (event) => {
    if (isLost && event.target.closest("a[data-topcoat-link]")) event.preventDefault();
  };

  const start = () => {
    const [{ name }] = performance.getEntriesByType("navigation");
    if (!isElsewhere() || pageOf(location) === pageOf(new URL(name))) return;
    isLeftTooEarly = true;
    location.reload();
  };

  const wait = (event) => {
    if (isLeftTooEarly) location.reload();
    else if (isLost) hasTravelled = true;
    else return;
    event.stopImmediatePropagation();
    if (isElsewhere()) dispatchEvent(new Event("brig-left"));
  };

  const receive = (event) => {
    if (event.target === left) return;
    const { frame } = JSON.parse(event.data);
    const isDrawn = frame.t === "snapshot" || frame.t === "swap";
    const isPassedOver = !isDrawn && hasTravelled && isElsewhere();
    if (isPassedOver) event.stopImmediatePropagation();
    if (isDrawn || isPassedOver) regain();
  };

  document.addEventListener("DOMContentLoaded", start);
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

    send(message) {
      super.send(this === current ? ofWhatIsShown(message) : message);
    }
  };
}

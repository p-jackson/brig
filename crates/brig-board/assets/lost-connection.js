{
  const stopped = [];
  let isLost = false;

  const lose = () => {
    if (isLost) return;
    isLost = true;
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
    document.getElementById("lost-connection").hidden = true;
    document.documentElement.classList.remove("lost");
    for (const button of stopped.splice(0)) button.disabled = false;
  };

  const stay = (event) => {
    if (isLost && event.target.closest("a[data-topcoat-link]")) event.preventDefault();
  };

  const receive = (event) => {
    const { frame } = JSON.parse(event.data);
    if (frame.t === "snapshot" || frame.t === "swap") regain();
  };

  document.addEventListener("click", stay, { capture: true });

  window.WebSocket = class extends WebSocket {
    constructor(url, protocols) {
      super(url, protocols);
      if (protocols !== "topcoat-runtime") return;
      this.addEventListener("message", receive);
      this.addEventListener("close", lose);
    }
  };
}

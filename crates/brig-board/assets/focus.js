{
  let focused = null;
  let id = "";
  let project = "";
  let isInPanel = false;
  let scrolled = 0;

  const remember = ({ target }) => {
    focused = target.closest("main, aside") === null ? null : target;
    isInPanel = target.closest("aside") !== null;
    id = target.id;
    project = target.closest(".project")?.id ?? "";
  };

  const forget = ({ target }) => {
    setTimeout(() => {
      if (focused === target && document.activeElement !== target) focused = null;
    });
  };

  const isMoved = ({ removedNodes }) => [...removedNodes].some((node) => node.contains(focused));

  const place = () => {
    if (id === "" && focused.isConnected) return focused;
    if (isInPanel) {
      const said = document.getElementById("answered") ?? document.getElementById("panel");
      return document.getElementById(id) ?? said;
    }
    const list = document.querySelector("main");
    return (
      document.getElementById(id) ??
      document.getElementById(project)?.querySelector("h2") ??
      list
    );
  };

  addEventListener("focusin", remember);
  addEventListener("focusout", forget);
  addEventListener(
    "scroll",
    ({ target }) => {
      if (target instanceof Element && target.matches("main")) scrolled = target.scrollTop;
    },
    true,
  );

  new MutationObserver((changes) => {
    if (focused === null || (focused.id === id && !changes.some(isMoved))) return;
    if (![document.body, focused].includes(document.activeElement)) return;
    const next = place();
    if (next === null) return;
    if (next !== document.activeElement) next.focus({ preventScroll: true });
    if (!isInPanel) document.querySelector("main").scrollTop = scrolled;
  }).observe(document, { attributeFilter: ["id"], childList: true, subtree: true });
}

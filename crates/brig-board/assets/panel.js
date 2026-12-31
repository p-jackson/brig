new MutationObserver(() => {
  const panel = document.getElementById("panel");
  panel.scrollTop = 0;
  const named = document.getElementById(location.hash.slice(1));
  if (named !== panel && panel.contains(named)) named.scrollIntoView({ block: "nearest" });
}).observe(document, { attributeFilter: ["data-shown"], subtree: true });

new MutationObserver(() => {
  document.getElementById("panel").scrollTop = 0;
}).observe(document, { attributeFilter: ["data-shown"], subtree: true });

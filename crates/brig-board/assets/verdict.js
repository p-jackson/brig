{
  const drafts = new WeakMap();
  let isSending = false;

  const page = () => `${location.pathname}${location.search}`;
  let spoken = { on: page(), words: "" };

  const repeat = () => {
    if (spoken.on !== page()) return;
    const said = document.getElementById("said");
    if (said !== null && said.textContent !== spoken.words) said.textContent = spoken.words;
  };

  const say = (words) => {
    spoken = { on: page(), words };
    repeat();
  };

  const kept = {
    read: (name) => {
      try {
        return sessionStorage.getItem(name) ?? "";
      } catch {
        return "";
      }
    },
    write: (name, words) => {
      try {
        if (words === "") sessionStorage.removeItem(name);
        else sessionStorage.setItem(name, words);
      } catch {
        return;
      }
    },
  };

  const draftOf = (form) => `written in ${form.id}`;

  const restore = () => {
    for (const box of document.querySelectorAll("form[data-decision] textarea")) {
      const name = draftOf(box.form);
      if (drafts.get(box) === name) continue;
      const isNew = !drafts.has(box);
      drafts.set(box, name);
      if (isNew && box.value !== "") kept.write(name, box.value);
      else box.value = kept.read(name);
    }
  };

  const keep = ({ target }) => {
    if (!target.matches("form[data-decision] textarea")) return;
    drafts.set(target, draftOf(target.form));
    kept.write(draftOf(target.form), target.value);
  };

  const go = (address) => {
    const link = document.createElement("a");
    link.href = address;
    link.dataset.topcoatLink = "never";
    link.hidden = true;
    document.body.append(link);
    link.click();
    link.remove();
  };

  const send = async (event) => {
    const form = event.target;
    if (!form.matches("form[data-decision]")) return;
    event.preventDefault();
    if (isSending) return;
    const name = draftOf(form);
    const from = location.href;
    const body = new URLSearchParams(new FormData(form));
    isSending = true;
    say("Sending\u2026");
    try {
      const answer = await fetch(form.action, { method: "POST", body });
      if (!answer.redirected) {
        const isWords = answer.headers.get("content-type")?.startsWith("text/plain");
        const words = isWords && answer.status === 400 ? await answer.text() : "";
        say(words || "The Coordinator could not take this. What you wrote is still here.");
        return;
      }
      const to = new URL(answer.url);
      const isDecided = to.searchParams.has("decided") || to.searchParams.has("decided-unheard");
      if (!isDecided) {
        say("Not sent. The box says why.");
        return;
      }
      kept.write(name, "");
      const box = document.getElementById(form.id)?.querySelector("textarea");
      if (box) box.value = "";
      say(`Your Decision on Task ${body.get("task")} is recorded.`);
      if (location.href === from) go(`${to.pathname}${to.search}#decided`);
    } catch {
      say(
        "The answer was lost, so it is not known whether your Decision was recorded. What you " +
          "wrote is still here. Once the Coordinator answers, this page says how the Task stands. " +
          "While it still waits for you, send it again: a Verdict takes one Decision only.",
      );
    } finally {
      isSending = false;
    }
  };

  const select = (element) => {
    const range = document.createRange();
    range.selectNodeContents(element);
    const selection = getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  };

  const copy = async ({ target }) => {
    const button = target.closest("button[data-copies]");
    if (button === null) return;
    const source = document.getElementById(button.dataset.copies);
    const words = source.textContent;
    say("");
    try {
      await navigator.clipboard.writeText(words);
      say(`Copied: ${words}`);
    } catch {
      select(source);
      say(
        document.execCommand("copy")
          ? `Copied: ${words}`
          : "The browser does not let this page copy. The command is selected: copy it by hand.",
      );
    }
  };

  document.addEventListener("submit", send);
  document.addEventListener("input", keep);
  document.addEventListener("click", copy);
  new MutationObserver(() => {
    restore();
    repeat();
  }).observe(document, {
    attributeFilter: ["id"],
    childList: true,
    subtree: true,
  });
}

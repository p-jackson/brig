{
  const FORM = "form[data-decision]";
  const drafts = new WeakMap();
  const underWay = new Map();
  const untold = new Map();

  const page = () => `${location.pathname}${location.search}`;
  let spoken = { on: page(), words: "" };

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
  const nameOf = (form) => `${form.id} for Verdict ${form.elements.verdict.value}`;
  const formOf = (send) => {
    const form = document.querySelector(FORM);
    return form !== null && nameOf(form) === send.name ? form : null;
  };

  const isAbout = (send) => {
    if (new URLSearchParams(location.search).get("task") !== send.task) return false;
    return document.querySelector(FORM) === null || formOf(send) !== null;
  };

  const speak = () => {
    if (spoken.on !== page()) spoken = { on: page(), words: "" };
    for (const [send, words] of untold) {
      if (!isAbout(send)) continue;
      spoken.words = words;
      untold.delete(send);
    }
    const isSending = [...underWay.values()].some(isAbout);
    const words = spoken.words || (isSending ? "Sending\u2026" : "");
    const said = document.getElementById("said");
    if (said !== null && said.textContent !== words) said.textContent = words;
  };

  const say = (words) => {
    spoken = { on: page(), words };
    speak();
  };

  const tell = (send, words) => {
    untold.set(send, words);
    speak();
  };

  const restore = () => {
    for (const box of document.querySelectorAll(`${FORM} textarea`)) {
      const name = draftOf(box.form);
      if (drafts.get(box) !== name) {
        const isNew = !drafts.has(box);
        drafts.set(box, name);
        if (isNew && box.value !== "") kept.write(name, box.value);
        else box.value = kept.read(name);
      }
      const isSending = underWay.has(nameOf(box.form));
      if (box.readOnly !== isSending) box.readOnly = isSending;
    }
  };

  const keep = ({ target }) => {
    if (!target.matches(`${FORM} textarea`)) return;
    drafts.set(target, draftOf(target.form));
    kept.write(draftOf(target.form), target.value);
  };

  const forget = (send) => {
    const form = formOf(send);
    if (form === null && document.getElementById(send.form) !== null) return;
    if (kept.read(send.draft) === send.text) kept.write(send.draft, "");
    const box = form?.elements.text;
    if (box !== undefined && box.value === send.text) box.value = "";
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

  const outcomeOf = async (send, action, body) => {
    const of = `your Decision on Task ${send.task}`;
    const isKept = send.text === undefined ? "" : " What you wrote is kept.";
    try {
      const answer = await fetch(action, { method: "POST", body });
      if (answer.redirected) {
        const to = new URL(answer.url);
        const names = to.searchParams;
        if (names.has("decided") || names.has("decided-unheard")) {
          return { words: `Y${of.slice(1)} is recorded.`, to: `${to.pathname}${to.search}#decided` };
        }
        const why = `Verdict ${send.verdict} does not wait for you any more`;
        return { words: `Y${of.slice(1)} was not recorded: ${why}.${isKept}` };
      }
      const isWords = answer.headers.get("content-type")?.startsWith("text/plain");
      const words = isWords && answer.status === 400 ? await answer.text() : "";
      return { words: words || `The Coordinator could not take ${of}.${isKept}` };
    } catch {
      return {
        words:
          `The answer was lost, so it is not known whether ${of} was recorded.${isKept} Once the ` +
          "Coordinator answers, this page says how the Task stands. While it still waits for you, " +
          "send it again: a Verdict takes one Decision only.",
      };
    }
  };

  const submit = async (event) => {
    const form = event.target;
    if (!form.matches(FORM)) return;
    event.preventDefault();
    const { task, verdict, text } = form.elements;
    const send = {
      name: nameOf(form),
      form: form.id,
      draft: draftOf(form),
      task: task.value,
      verdict: verdict.value,
      text: text?.value,
    };
    if (underWay.has(send.name)) return;
    const body = new URLSearchParams(new FormData(form));
    underWay.set(send.name, send);
    restore();
    say("");
    const { words, to } = await outcomeOf(send, form.action, body);
    underWay.delete(send.name);
    if (to !== undefined && send.text !== undefined) forget(send);
    restore();
    const isHere = formOf(send) !== null;
    tell(send, words);
    if (to !== undefined && isHere) go(to);
  };

  const once = (event) => {
    if (event.detail > 1 && event.target.closest(`${FORM} button`) !== null) event.preventDefault();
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

  document.addEventListener("submit", submit);
  document.addEventListener("input", keep);
  document.addEventListener("click", once);
  document.addEventListener("click", copy);
  new MutationObserver(() => {
    restore();
    speak();
  }).observe(document, {
    attributeFilter: ["id", "readonly", "value"],
    childList: true,
    subtree: true,
  });
}

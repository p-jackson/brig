{
  const FORM = "form[data-box]";
  const WRITTEN = `${FORM} :is(textarea, select, input:not([type="hidden"]))`;
  const MARK = "form[data-mark]";
  const SEEN = "form[data-seen]";
  const SENDS = `:is(${FORM}, ${SEEN}) button[data-sends]`;
  const FOLLOW_UPS = "/follow-ups";
  const REFUSALS = "/refusals";
  const SETTLING = 500;
  const APART = 500;
  const CATCHING_UP = 8000;
  const NOT_OPENED =
    "Nothing was sent: this box was not opened by a press in this page. Press Back and open it again.";
  const TOO_EARLY =
    "Not sent: the button had only just come into its place. It is ready in a moment.";
  const READY = "Not sent: the button was not ready. It is ready now: press it once.";
  const TOO_QUICK =
    "Not sent: that was one of several quick clicks. Wait a moment, and then press the button once.";
  const MOVED_UNDER =
    "Nothing more was done: that was the second of two quick clicks, and another button had moved under it.";
  const NOT_KEPT =
    "The browser cannot keep this text for later: it is lost when this page is reloaded or closed.";
  const BY_HAND =
    "The browser does not let this page copy. The text is selected: copy it by hand.";
  const opened = new Set();
  const seen = new WeakSet();
  const marking = new Set();
  const underWay = new Map();
  const untold = new Map();
  const places = new Map();
  let pressed = null;
  let pressedAt = null;
  let isByKey = false;
  let settling = 0;
  let resizing = 0;
  let isResized = false;
  let missed = null;
  let isMarkingSeen = false;
  let clicked = null;

  const page = () => `${location.pathname}${location.search}`;
  let here = page();
  let spoken = { on: page(), words: "" };

  const writing = new Map();
  const kept = {
    read: (name) => {
      if (writing.has(name)) return writing.get(name);
      try {
        return sessionStorage.getItem(name);
      } catch {
        return null;
      }
    },
    write: (name, words) => {
      writing.set(name, words);
      try {
        if (words === null) sessionStorage.removeItem(name);
        else sessionStorage.setItem(name, words);
        return true;
      } catch {
        return false;
      }
    },
  };

  const pause = (time) => new Promise((resolve) => setTimeout(resolve, time));

  const draftIn = (id, field) => `written in ${id}: ${field}`;
  const draftOf = (field) => draftIn(field.form.id, field.name);
  const DRAFTED = ["text", "title", "description", "kind", "priority", "project", "repository"];
  const isKept = (id) => DRAFTED.some((field) => kept.read(draftIn(id, field)) !== null);
  const givenIn = (field) => {
    if (!(field instanceof HTMLSelectElement)) return field.defaultValue;
    const options = [...field.options];
    return (options.find((option) => option.defaultSelected) ?? options[0]).value;
  };
  const writtenIn = (form) => {
    const fields = [...form.elements].filter((field) => field.matches(WRITTEN));
    return new Map(fields.map((field) => [draftOf(field), field.value]));
  };
  const keepWhat = (field) =>
    kept.write(draftOf(field), field.value === givenIn(field) ? null : field.value);
  const nameOf = (form) => form.dataset.box ?? form.dataset.seen;
  const kindOf = (form) => (form.matches(SEEN) ? SEEN : FORM);
  const formOf = (send) => {
    const form = document.querySelector(FORM);
    return form !== null && nameOf(form) === send.name ? form : null;
  };

  const isAbout = (send) => {
    if (send.view !== undefined) return location.pathname === send.view;
    if (send.act === "add") {
      if (location.pathname !== FOLLOW_UPS) return false;
      return document.querySelector(FORM) === null || formOf(send) !== null;
    }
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
    for (const field of document.querySelectorAll(WRITTEN)) {
      const given = givenIn(field);
      if (!seen.has(field)) {
        seen.add(field);
        if (field.value !== given) keepWhat(field);
      }
      const wanted = kept.read(draftOf(field)) ?? given;
      if (field.value !== wanted) field.value = wanted;
      const isSending = underWay.has(nameOf(field.form));
      if (field instanceof HTMLSelectElement) {
        if (field.inert !== isSending) field.inert = isSending;
      } else if (field.readOnly !== isSending) field.readOnly = isSending;
    }
    for (const note of document.querySelectorAll("a[data-opens] .kept")) {
      const [id] = note.closest("a").dataset.opens.split(" ");
      const isEmpty = !isKept(id);
      if (note.hidden !== isEmpty) note.hidden = isEmpty;
    }
  };

  const keep = ({ target }) => {
    if (!target.matches(WRITTEN)) return;
    seen.add(target);
    if (!keepWhat(target)) say(NOT_KEPT);
  };

  const forget = (send) => {
    const form = formOf(send);
    if (form === null && document.getElementById(send.form) !== null) return;
    for (const [draft, words] of send.written) {
      if (kept.read(draft) === words) kept.write(draft, null);
    }
    restore();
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

  const catchUp = async (find, seal) => {
    dispatchEvent(new Event("brig-reconnect"));
    const until = performance.now() + CATCHING_UP;
    while (performance.now() < until) {
      const form = find();
      if (form === null) return false;
      if (form.elements.seal.value !== seal) return true;
      await pause(50);
    }
    return false;
  };

  const WORDINGS = {
    add: ({ followUp }) => ({
      of: `the Task from Follow-up ${followUp}`,
      done: "added",
      recorded: `Follow-up ${followUp} became a Task, and is dealt with.`,
      refused: `No Task was added: Follow-up ${followUp} was dealt with since you opened this box.`,
      stands: "the Follow-up",
      again: "While it is still to be dealt with, press again: that adds one Task only.",
    }),
    release: (send) => ({
      of: `the release of Task ${send.task}`,
      done: "released",
      recorded: `Task ${send.task} is released.`,
      refused:
        `Task ${send.task} was not released: it does not stand any more as it did when you ` +
        "opened this box.",
      stands: "the Task",
      again: "If it can still be released, press again: a Claim is released only once.",
    }),
    decide: (send) => ({
      of: `your Decision on Task ${send.task}`,
      done: "decided",
      recorded: `Your Decision on Task ${send.task} is recorded.`,
      refused:
        `Your Decision on Task ${send.task} was not recorded: Verdict ${send.verdict} does ` +
        "not wait for you any more.",
      stands: "the Task",
      again: "While it still waits for you, send it again: a Verdict takes one Decision only.",
    }),
  };

  const outcomeOf = async (send, action, body) => {
    const { of, done, recorded, refused, stands, again } = WORDINGS[send.act](send);
    const isKept = send.written.size === 0 ? "" : " What you wrote is kept.";
    try {
      const answer = await fetch(action, { method: "POST", body });
      if (answer.redirected) {
        const to = new URL(answer.url);
        if (to.searchParams.has(done)) {
          return { words: recorded, to: `${to.pathname}${to.search}#${done}` };
        }
        return { words: `${refused}${isKept}` };
      }
      if (answer.status === 409) {
        const why = "Nothing was recorded: you signed in to the board again after this page was opened.";
        const next = (await catchUp(() => formOf(send), body.get("seal")))
          ? "The page has caught up: press the button once more."
          : "Reload this page, and then open the box again.";
        return { words: `${why} ${next}${isKept}` };
      }
      const isWords = answer.headers.get("content-type")?.startsWith("text/plain");
      const words = isWords && answer.status === 400 ? await answer.text() : "";
      return { words: words || `The Coordinator could not take ${of}.${isKept}` };
    } catch {
      return {
        words:
          `The answer was lost, so it is not known whether ${of} was recorded.${isKept} Once the ` +
          `Coordinator answers, this page says how ${stands} stands. ${again}`,
      };
    }
  };

  const submit = async (event) => {
    const form = event.target;
    if (!form.matches(FORM)) return;
    event.preventDefault();
    if (pressed !== form) return;
    pressed = null;
    const { task, verdict, claim, follow_up: followUp } = form.elements;
    const send = {
      name: nameOf(form),
      form: form.id,
      act: followUp !== undefined ? "add" : claim !== undefined ? "release" : "decide",
      task: task?.value,
      verdict: verdict?.value,
      followUp: followUp?.value,
      written: writtenIn(form),
    };
    if (underWay.has(send.name)) return;
    const body = new URLSearchParams(new FormData(form));
    underWay.set(send.name, send);
    restore();
    say("");
    const { words, to } = await outcomeOf(send, form.action, body);
    underWay.delete(send.name);
    if (to !== undefined) forget(send);
    restore();
    const isHere = formOf(send) !== null;
    tell(send, words);
    if (to !== undefined && isHere) go(to);
  };

  const mark = async (event) => {
    const form = event.target;
    if (!form.matches(MARK)) return;
    event.preventDefault();
    const followUp = form.dataset.mark;
    if (marking.has(followUp)) return;
    marking.add(followUp);
    say("");
    const body = new URLSearchParams(new FormData(form));
    const isDealtWith = body.get("is_dealt_with") === "true";
    let words;
    try {
      const answer = await fetch(form.action, { method: "POST", body });
      if (answer.redirected) {
        words = isDealtWith
          ? `Follow-up ${followUp} is dealt with. Undo that in the list below, or with brig follow-up undo ${followUp}.`
          : `Follow-up ${followUp} is to be dealt with again.`;
      } else {
        words =
          answer.status === 400
            ? await answer.text()
            : `The Coordinator could not change Follow-up ${followUp}.`;
      }
    } catch {
      words =
        `The answer was lost, so it is not known whether Follow-up ${followUp} was changed. Once ` +
        "the Coordinator answers, this page says how it stands.";
    }
    marking.delete(followUp);
    tell({ view: FOLLOW_UPS }, words);
  };

  const markSeen = async (event) => {
    const form = event.target;
    if (!form.matches(SEEN)) return;
    event.preventDefault();
    if (pressed !== form) return;
    pressed = null;
    if (isMarkingSeen) return;
    isMarkingSeen = true;
    say("");
    const body = new URLSearchParams(new FormData(form));
    let words;
    try {
      const answer = await fetch(form.action, { method: "POST", body });
      if (answer.redirected) {
        words = "What was shown is marked as seen. A row counts again when there is a new Refusal in it.";
      } else if (answer.status === 409) {
        const hasCaughtUp = await catchUp(() => document.querySelector(SEEN), body.get("seal"));
        words =
          "Nothing was marked: you signed in to the board again after this page was opened. " +
          (hasCaughtUp
            ? "The page has caught up: press the button once more."
            : "Reload this page, and then press the button again.");
      } else words = "The Coordinator could not mark them as seen.";
    } catch {
      words =
        "The answer was lost, so it is not known whether they were marked as seen. Once the " +
        "Coordinator answers, this page says how they stand.";
    }
    isMarkingSeen = false;
    tell({ view: REFUSALS }, words);
  };

  const write = (element, name, value) => {
    if (element.getAttribute(name) !== value) element.setAttribute(name, value);
  };

  const sizes = new ResizeObserver(() => settle());
  const watched = new WeakSet();
  const watch = (form) => {
    for (const element of [form, form.closest("#panel, .follow-ups")]) {
      if (element === null || watched.has(element)) continue;
      watched.add(element);
      sizes.observe(element);
    }
  };

  const expectAThrow = () => {
    isResized = true;
    cancelAnimationFrame(resizing);
    resizing = requestAnimationFrame(() => {
      resizing = requestAnimationFrame(() => (isResized = false));
    });
  };

  const settleOne = (kind, isDrawn) => {
    const button = document.querySelector(`${kind} button[data-sends]`);
    const before = places.get(kind);
    if (button === null) {
      places.delete(kind);
      return Infinity;
    }
    const name = nameOf(button.form);
    const isOpened = kind === SEEN || opened.has(name);
    if (kind === FORM) button.form.toggleAttribute("data-opened", isOpened);
    watch(button.form);
    const place = button.getBoundingClientRect();
    const scroller = button.closest("#panel, main");
    const { left, top: seenAt } = place;
    const top = seenAt + scrollY + scroller.scrollTop;
    const size = `${scroller.scrollHeight} ${scroller.clientHeight}`;
    const now = performance.now();
    if (before !== undefined && before.size !== size) expectAThrow();
    const isThrown =
      (isDrawn || isResized) &&
      before !== undefined &&
      Math.abs(before.seenAt - seenAt) >= 1;
    const isThere =
      before !== undefined &&
      before.button === button &&
      before.name === name &&
      !isThrown &&
      Math.abs(before.left - left) < 1 &&
      Math.abs(before.top - top) < 1;
    const since = isThere ? before.since : now;
    places.set(kind, { button, name, left, top, seenAt, size, since });
    const wait = since + SETTLING - now;
    const isReady = isOpened && wait <= 0;
    write(button, "aria-disabled", String(!isReady));
    write(button, "type", isReady ? "submit" : "button");
    if (isReady && missed?.kind === kind) {
      const isAboutThis = missed.name === name;
      missed = null;
      if (isAboutThis) say(READY);
    }
    return isOpened && wait > 0 ? wait : Infinity;
  };

  const settle = ({ isDrawn = false } = {}) => {
    clearTimeout(settling);
    const wait = Math.min(...[FORM, SEEN].map((kind) => settleOne(kind, isDrawn)));
    if (wait < Infinity) settling = setTimeout(settle, wait);
  };

  const isOfAPress = (event) => !(event instanceof KeyboardEvent) || ["Enter", " "].includes(event.key);

  const begin = (event) => {
    if (!isOfAPress(event)) return;
    const isPressed = `${FORM} button, a[data-opens], ${MARK} button, ${SEEN} button`;
    if (event.repeat && event.target.closest(isPressed) !== null) event.preventDefault();
    if (event.key === "Enter" && event.target.matches(`${FORM} input`)) event.preventDefault();
    if (event.repeat) return;
    pressedAt = performance.now();
    isByKey = event instanceof KeyboardEvent;
  };

  const end = (event) => {
    if (isOfAPress(event)) setTimeout(() => (pressedAt = null));
  };

  const letGo = () => {
    if (isByKey) pressedAt = null;
  };

  const press = (event) => {
    const now = performance.now();
    const began = pressedAt ?? now;
    const before = clicked;
    const control = event.target.closest("a, button");
    const button = control?.matches(SENDS) ? control : null;
    const link = event.target.closest("a[data-opens]");
    const named = control?.textContent;
    if (event.isTrusted) clicked = { control, named, at: now, isTaken: false };
    const isSame = before?.control === control && before?.named === named;
    const isMovedUnder = event.detail > 1 && !isSame;
    if (isMovedUnder && button === null && control?.closest(".follow-ups")) {
      event.preventDefault();
      event.stopPropagation();
      say(MOVED_UNDER);
      return;
    }
    if (link !== null && event.isTrusted) opened.add(link.dataset.opens);
    if (button === null) return;
    const isQuick = event.detail > 1 && (isMovedUnder || now - before.at < APART);
    settle();
    const name = nameOf(button.form);
    const kind = kindOf(button.form);
    const { since } = places.get(kind);
    const isReady =
      button.getAttribute("aria-disabled") === "false" && began >= since + SETTLING;
    if (event.isTrusted && isReady && !isQuick) {
      missed = null;
      clicked.isTaken = true;
      pressed = button.form;
      return;
    }
    event.preventDefault();
    if (!event.isTrusted || underWay.has(name)) return;
    if (isQuick && before?.isTaken) {
      clicked.isTaken = true;
      return;
    }
    if (kind === FORM && !opened.has(name)) say(NOT_OPENED);
    else if (isReady) say(TOO_QUICK);
    else {
      say(TOO_EARLY);
      missed = { kind, name };
      settle();
    }
  };

  const closeEvery = () => {
    opened.clear();
    settle();
  };

  const travel = () => {
    if (page() === here) return;
    here = page();
    closeEvery();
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

  const copyByHand = (words) => {
    const dialog = document.createElement("dialog");
    dialog.className = "by-hand";
    const label = document.createElement("p");
    const box = document.createElement("pre");
    const close = document.createElement("button");
    label.id = "copied-by-hand";
    box.tabIndex = 0;
    box.textContent = words;
    box.setAttribute("role", "region");
    box.setAttribute("aria-labelledby", label.id);
    label.textContent = BY_HAND;
    close.type = "button";
    close.textContent = "Close";
    close.addEventListener("click", () => dialog.close());
    dialog.addEventListener("close", () => dialog.remove());
    dialog.append(label, box, close);
    document.body.append(dialog);
    dialog.showModal();
    box.focus();
    select(box);
    const isCopied = document.execCommand("copy");
    if (isCopied) dialog.close();
    return isCopied;
  };

  const copyFollowUp = async ({ target }) => {
    const button = target.closest("button[data-follow-up]");
    if (button === null) return;
    const { followUp } = button.dataset;
    say("");
    const asked = fetch(`/follow-up-text?id=${followUp}`).then((answer) => {
      if (!answer.ok || answer.redirected) throw new Error("there is no text");
      return answer.text();
    });
    const words = asked.catch(() => null);
    let isCopied;
    try {
      const plain = asked.then((text) => new Blob([text], { type: "text/plain" }));
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": plain })]);
      isCopied = true;
    } catch {
      const text = await words;
      if (text === null) {
        say(`Nothing was copied: the Coordinator did not give the text of Follow-up ${followUp}.`);
        return;
      }
      isCopied = copyByHand(text);
    }
    say(isCopied ? `Copied Follow-up ${followUp}, with its Task and pull requests.` : BY_HAND);
  };

  document.addEventListener("submit", submit);
  document.addEventListener("submit", mark);
  document.addEventListener("submit", markSeen);
  document.addEventListener("input", keep);
  document.addEventListener("keydown", begin, { capture: true });
  document.addEventListener("pointerdown", begin, { capture: true });
  document.addEventListener("keyup", end, { capture: true });
  document.addEventListener("pointerup", end, { capture: true });
  document.addEventListener("pointercancel", end, { capture: true });
  document.addEventListener("click", press, { capture: true });
  document.addEventListener("scroll", settle, { capture: true, passive: true });
  addEventListener("resize", settle);
  addEventListener("popstate", travel);
  addEventListener("blur", letGo);
  addEventListener("pagehide", closeEvery);
  document.addEventListener("click", copy);
  document.addEventListener("click", copyFollowUp);
  new MutationObserver(() => {
    here = page();
    restore();
    settle({ isDrawn: true });
    speak();
  }).observe(document, {
    attributeFilter: ["aria-disabled", "data-box", "data-seen", "data-opened", "hidden", "id", "readonly", "selected", "type", "value"],
    characterData: true,
    childList: true,
    subtree: true,
  });
}

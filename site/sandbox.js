// The sandbox page: an editor, a Run button, and a small terminal that
// shows what the program prints and takes what it reads. The work happens
// in sandbox-worker.js.
"use strict";
(function () {
  const $ = (id) => document.getElementById(id);
  const code = $("sb-code"), term = $("sb-out"), status = $("sb-status");
  const runBtn = $("sb-run"), stopBtn = $("sb-stop"), picker = $("sb-examples"), linkBtn = $("sb-link");
  const examples = JSON.parse($("sb-data").textContent);
  let worker = null, ready = false, running = false, waiting = null, compileNote = "";

  // ---------- the display ----------
  // A program that draws (the corgame module) gets a canvas: the worker
  // draws on it, this page sends it the keys and the mouse. Two tabs then
  // choose between what the program prints and what it draws.
  const tabs = $("sb-tabs"), tabOut = $("sb-tab-out"), tabShow = $("sb-tab-show"), show = $("sb-show"), stage = $("sb-stage"), fullBtn = $("sb-full");
  let canvas = null, drawing = false;
  function tab(which) {
    const pic = which === "show";
    show.hidden = !pic;
    term.hidden = pic;
    tabOut.setAttribute("aria-selected", pic ? "false" : "true");
    tabShow.setAttribute("aria-selected", pic ? "true" : "false");
    if (pic && canvas) canvas.focus();
  }
  tabOut.onclick = () => tab("out");
  tabShow.onclick = () => tab("show");
  fullBtn.onclick = () => {
    if (!canvas) return;
    if (document.fullscreenElement) { document.exitFullscreen(); return; }
    const go = canvas.requestFullscreen || canvas.webkitRequestFullscreen;
    if (go) { const p = go.call(canvas); if (p && p.catch) p.catch(() => {}); }
    canvas.focus();
  };
  // a fresh canvas for each run (one can be handed to a worker only once)
  function newCanvas() {
    drawing = false;
    tabs.hidden = true;
    tab("out");
    stage.textContent = "";
    canvas = document.createElement("canvas");
    if (!canvas.transferControlToOffscreen) { canvas = null; return null; }
    canvas.tabIndex = 0;
    canvas.setAttribute("aria-label", "What the program draws; click it, then use the keys");
    const mine = canvas;
    const send = (name, e) => {
      if (!running || mine !== canvas) return;
      const r = mine.getBoundingClientRect();
      worker.postMessage({ type: "ev", name, e: { key: e.key, ctrlKey: !!e.ctrlKey, metaKey: !!e.metaKey, clientX: e.clientX, clientY: e.clientY }, rect: { left: r.left, top: r.top, width: r.width, height: r.height } });
    };
    canvas.addEventListener("keydown", (e) => {
      if (e.metaKey || (e.ctrlKey && e.key !== "Control") || e.key === "F11" || e.key === "F12") return;
      // (Esc leaves full screen first; the game gets it otherwise)
      if (!(e.key === "Escape" && document.fullscreenElement)) e.preventDefault();
      send("keydown", e);
    });
    for (const name of ["keyup", "blur", "pointermove", "pointerup", "pointerleave"]) canvas.addEventListener(name, (e) => send(name, e));
    canvas.addEventListener("pointerdown", (e) => { mine.focus(); send("pointerdown", e); });
    stage.appendChild(canvas);
    return canvas.transferControlToOffscreen();
  }

  // ---------- the terminal ----------
  // Text streams in, as in a terminal. A program that clears the screen or
  // moves the cursor (clear(), cursor(x, y)) gets a screen of rows instead.
  const COLS = 80, ROWS = 24;
  let style = { fg: "", bg: "", bold: false }, grid = null, row = 0, col = 0, cursorShown = true, pending = "", box = null, wantsKeys = false;

  const cls = () => (style.fg ? " f" + style.fg : "") + (style.bg ? " b" + style.bg : "") + (style.bold ? " bold" : "");
  // (text is added as a new piece each time: growing one long piece
  // copies all of it on every print, which froze the page on long output)
  let shown = 0;
  const KEEP = 400000;
  function stream(kind, text) {
    const c = kind + cls();
    const last = box ? box.previousSibling : term.lastChild;
    if (last && last.nodeType === 1 && last.className === c) last.appendChild(document.createTextNode(text));
    else { const s = document.createElement("span"); s.className = c; s.textContent = text; term.insertBefore(s, box); }
    shown += text.length;
  }
  // a program that prints without end: only the last part is kept
  function trim() {
    let cut = false;
    const old = term.firstChild && term.firstChild.className === "typed cut" ? term.firstChild : null;
    while (shown > KEEP) {
      const first = old ? old.nextSibling : term.firstChild;
      if (!first || first === box) break;
      const piece = first.nodeType === 1 && first.childNodes.length > 1 ? first.firstChild : first;
      const size = piece.textContent.length;
      if (shown - size < KEEP / 2) {
        // the last big piece: its end stays (from the start of a line)
        const text = piece.textContent;
        let from = size - Math.floor(KEEP / 2);
        const nl = text.indexOf("\n", from);
        if (nl >= 0) from = nl + 1;
        piece.textContent = text.slice(from);
        shown -= from;
        cut = true;
        break;
      }
      shown -= size;
      piece.remove();
      cut = true;
    }
    if (cut && !old) {
      const note = document.createElement("span");
      note.className = "typed cut";
      note.textContent = "(earlier output isn't shown)\n";
      term.insertBefore(note, term.firstChild);
    }
  }
  function toScreen() {
    if (grid) return;
    grid = [];
    for (let r = 0; r < ROWS; r++) grid.push(blankRow());
    row = 0; col = 0;
    term.textContent = "";
    term.classList.add("screen");
    for (let r = 0; r < ROWS; r++) term.appendChild(document.createElement("div"));
  }
  const blankRow = () => { const a = []; for (let c = 0; c < COLS; c++) a.push({ ch: " ", cls: "" }); return a; };
  // (only as wide as what's been drawn, so a small game needs no scrolling)
  let dirty = new Set(), used = 1;
  function paint() {
    if (!grid) return;
    for (const r of dirty) {
      const line = term.children[r];
      line.textContent = "";
      let run = "", runCls = null;
      const push = () => { if (run === "") return; const s = document.createElement("span"); if (runCls) s.className = runCls.trim(); s.textContent = run; line.appendChild(s); run = ""; };
      for (let c = 0; c < used; c++) {
        const cell = grid[r][c];
        const k = cell.cls + (cursorShown && r === row && c === col && running ? " cursor" : "");
        if (k !== runCls) { push(); runCls = k; }
        run += cell.ch;
      }
      push();
    }
    dirty = new Set();
  }
  function sgr(codes) {
    for (const n of codes) {
      if (n === 0) style = { fg: "", bg: "", bold: false };
      else if (n === 1) style.bold = true;
      else if ((n >= 30 && n <= 37) || (n >= 90 && n <= 97)) style.fg = String(n);
      else if (n === 39) style.fg = "";
      else if ((n >= 40 && n <= 47) || (n >= 100 && n <= 107)) style.bg = String(n);
      else if (n === 49) style.bg = "";
    }
  }
  function write(kind, text) {
    text = pending + text;
    pending = "";
    let i = 0, plain = "";
    const flushPlain = () => {
      if (plain === "") return;
      if (!grid) { stream(kind, plain); plain = ""; return; }
      for (const ch of plain) {
        if (ch === "\n") { dirty.add(row); row = Math.min(ROWS - 1, row + 1); col = 0; }
        else if (ch === "\r") col = 0;
        else if (ch === "\b") col = Math.max(0, col - 1);
        else if (col < COLS) {
          grid[row][col] = { ch, cls: cls() + (kind === "err" ? " err" : "") };
          dirty.add(row);
          col++;
          if (col > used) { used = col; for (let r = 0; r < ROWS; r++) dirty.add(r); }
        }
      }
      dirty.add(row);
      plain = "";
    };
    while (i < text.length) {
      const ch = text[i];
      if (ch !== "\x1b") { plain += ch; i++; continue; }
      const m = /^\x1b\[(\??[0-9;]*)([A-Za-z])/.exec(text.slice(i, i + 24));
      if (!m) {
        // the rest of the sequence may come with the next piece
        if (text.length - i < 12) { pending = text.slice(i); break; }
        i++;
        continue;
      }
      flushPlain();
      i += m[0].length;
      const args = m[1].replace("?", "").split(";").map((n) => n === "" ? 0 : parseInt(n, 10));
      if (m[2] === "m") sgr(args.length ? args : [0]);
      else if (m[2] === "J") { toScreen(); for (let r = 0; r < ROWS; r++) { grid[r] = blankRow(); dirty.add(r); } }
      else if (m[2] === "H") { toScreen(); dirty.add(row); row = Math.min(ROWS - 1, Math.max(0, (args[0] || 1) - 1)); col = Math.min(COLS - 1, Math.max(0, (args[1] || 1) - 1)); dirty.add(row); }
      else if (m[2] === "K" && grid) { for (let c = col; c < COLS; c++) grid[row][c] = { ch: " ", cls: "" }; dirty.add(row); }
      else if (m[1] === "?25" && (m[2] === "l" || m[2] === "h")) { cursorShown = m[2] === "h"; dirty.add(row); }
    }
    flushPlain();
  }
  // What the program printed since the page last drew: put on the page
  // once per frame, however many prints it was.
  let waitingOut = [], drawing_out = false;
  function drawOut() {
    drawing_out = false;
    if (!waitingOut.length) return;
    const parts = waitingOut;
    waitingOut = [];
    // prints of the same kind in a row go in as one
    let kind = parts[0][0], text = "";
    for (const [k, t] of parts) {
      if (k !== kind) { write(kind, text); kind = k; text = ""; }
      text += t;
    }
    write(kind, text);
    paint();
    if (!grid) { trim(); term.scrollTop = term.scrollHeight; }
  }
  // text from the page itself (an error, "stopped"): shown at once
  function writeNow(kind, text) {
    drawOut();
    write(kind, text);
    paint();
    if (!grid) term.scrollTop = term.scrollHeight;
  }
  function queueOut(kind, text) {
    waitingOut.push([kind, text]);
    if (!drawing_out) { drawing_out = true; requestAnimationFrame(drawOut); }
  }
  function resetTerm() {
    term.textContent = "";
    term.classList.remove("screen");
    grid = null; box = null; pending = ""; wantsKeys = false; cursorShown = true; used = 1; shown = 0; waitingOut = [];
    style = { fg: "", bg: "", bold: false };
    term.classList.remove("keys");
  }
  // the program wants a line: a place to type appears where the text ends
  function askLine(secret) {
    if (box) return;
    box = document.createElement("input");
    box.type = secret ? "password" : "text";
    box.className = "sb-line";
    box.setAttribute("aria-label", "what the program asks for");
    box.autocomplete = "off";
    box.spellcheck = false;
    box.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        const text = box.value, wasSecret = box.type === "password";
        term.removeChild(box);
        box = null;
        if (grid) { /* a screen program: nothing more to show */ } else stream("typed", (wasSecret ? "" : text) + "\n");
        worker.postMessage({ type: "line", text });
      } else if (e.key === "d" && e.ctrlKey && box.value === "") {
        // Ctrl+D on an empty line: the end of the input
        e.preventDefault();
        term.removeChild(box);
        box = null;
        worker.postMessage({ type: "end" });
      }
    });
    term.appendChild(box);
    box.focus();
  }
  const KEYS = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Enter: "enter", Escape: "esc", Backspace: "backspace", Tab: "tab", Delete: "delete", Insert: "insert", Home: "home", End: "end", PageUp: "pageup", PageDown: "pagedown" };
  term.addEventListener("keydown", (e) => {
    if (!running || !wantsKeys || e.target === box) return;
    let name = KEYS[e.key];
    if (!name && e.ctrlKey && /^[a-z]$/i.test(e.key)) name = "ctrl+" + e.key.toLowerCase();
    if (!name && e.key.length >= 1 && Array.from(e.key).length === 1 && !e.metaKey && !e.altKey) name = e.key;
    if (!name) return;
    e.preventDefault();
    worker.postMessage({ type: "key", name });
  });

  // ---------- running ----------
  const say = (text) => { status.textContent = text; };
  const ms = (n) => n < 10 ? n.toFixed(1) + " ms" : n < 1000 ? Math.round(n) + " ms" : (n / 1000).toFixed(2) + " s";
  const setRunning = (on) => { running = on; stopBtn.disabled = !on; runBtn.textContent = on ? "Running…" : "Run"; runBtn.disabled = on; if (!on) { if (box) { term.removeChild(box); box = null; } term.classList.remove("keys"); dirty.add(row); paint(); } };

  function start() {
    ready = false;
    worker = new Worker("sandbox-worker.js");
    worker.onmessage = (e) => {
      const m = e.data;
      // (anything else comes after the output before it is on the page)
      if (m.type !== "out") drawOut();
      if (m.type === "ready") {
        ready = true;
        if (waiting) { const w = waiting; waiting = null; post(w); } else if (!running) say("Ready. Ctrl+Enter runs.");
      } else if (m.type === "errors") {
        writeNow("err", m.text);
        say("Didn't compile.");
        setRunning(false);
      } else if (m.type === "compiled") {
        compileNote = "Compiled in " + ms(m.compileMs) + " to " + m.size + " bytes of WebAssembly";
        say(compileNote + ", running…");
      } else if (m.type === "out") {
        for (const [fd, text] of m.parts) queueOut(fd === 2 ? "err" : "out", text);
      } else if (m.type === "want") {
        if (m.what === "line") { say(compileNote + ". It's waiting for you to type a line (Enter sends it)."); askLine(m.secret); }
        else { wantsKeys = true; term.classList.add("keys"); term.focus(); say(compileNote + ". It reads keys: click the output and press them."); }
      } else if (m.type === "display") {
        drawing = true;
        canvas.style.width = (m.width * m.zoom) + "px";
        canvas.style.aspectRatio = m.width + " / " + m.height;
        tabs.hidden = false;
        tab("show");
        say(compileNote + ". It draws: click the picture, then use the keys.");
      } else if (m.type === "built") {
        if (m.error) {
          if (!running) { resetTerm(); tabs.hidden = true; tab("out"); writeNow("err", m.error); }
          say("Didn't compile, so there's no file to save.");
        } else {
          const kind = SAVES[m.target];
          save(new Blob([m.bytes], { type: "application/octet-stream" }), kind.file);
          say("Saved " + kind.file + " (" + m.bytes.length + " bytes). " + kind.note);
        }
      } else if (m.type === "done") {
        if (drawing && m.code) tab("out");
        say(compileNote + ", ran for " + ms(m.runMs) + (m.code ? ", exit code " + m.code : "") + ".");
        setRunning(false);
      } else if (m.type === "broken") {
        say("The sandbox couldn't load: " + m.text);
        setRunning(false);
      }
    };
    worker.onerror = () => { say("The sandbox couldn't load (this browser may be too old for it)."); setRunning(false); };
  }

  // (the canvas goes over to the worker with the message)
  const post = (msg) => worker.postMessage(msg, msg.canvas ? [msg.canvas] : []);

  function run() {
    if (running) return;
    resetTerm();
    setRunning(true);
    const msg = { type: "run", source: code.value.replace(/\r\n/g, "\n") + "\n", args: [] };
    const off = newCanvas();
    if (off) msg.canvas = off;
    try { localStorage.setItem("corfli-sandbox", code.value); } catch (e) { /* no storage: fine */ }
    if (ready) { say("Compiling…"); post(msg); } else { say("Loading the compiler…"); waiting = msg; }
  }

  function stop() {
    if (!running) return;
    worker.terminate();
    waiting = null;
    if (!grid) writeNow("err", "\n(stopped)\n");
    say("Stopped.");
    setRunning(false);
    start();
  }

  // ---------- saving ----------
  // The code as a file, or built into a program: for the web (.wasm), for
  // Linux, or for Windows (.exe). The compiler in the page makes them all.
  const SAVES = [
    { file: "main.wasm", note: "Run it with the runtime that corfli build --wasm writes next to it (see WebAssembly in the docs)." },
    { file: "main", note: "A Linux program: chmod +x main, then ./main" },
    { file: "main.exe", note: "A Windows program. Windows may ask before running a file it hasn't seen." },
  ];
  function save(blob, name) {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 10000);
  }
  $("sb-save-cfl").onclick = () => {
    save(new Blob([code.value.replace(/\r\n/g, "\n")], { type: "text/plain" }), "main.cfl");
    say("Saved main.cfl.");
  };
  const building = (target) => () => {
    const msg = { type: "build", source: code.value.replace(/\r\n/g, "\n") + "\n", target };
    if (!ready) { say("The compiler is still loading: try again in a moment."); return; }
    say("Building " + SAVES[target].file + "…");
    worker.postMessage(msg);
  };
  $("sb-save-wasm").onclick = building(0);
  $("sb-save-linux").onclick = building(1);
  $("sb-save-exe").onclick = building(2);

  // a link that holds the code: #c=<the text, base64url>
  const pack = (text) => { let s = ""; for (const b of new TextEncoder().encode(text)) s += String.fromCharCode(b); return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""); };
  const unpack = (b) => new TextDecoder().decode(Uint8Array.from(atob(b.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0)));

  function pick(i) {
    code.value = examples[i].code;
    code.scrollTop = 0;
    resetTerm();
    tabs.hidden = true;
    tab("out");
  }

  for (let i = 0; i < examples.length; i++) {
    const o = document.createElement("option");
    o.value = i;
    o.textContent = examples[i].name;
    picker.appendChild(o);
  }
  picker.onchange = () => { if (running) stop(); pick(+picker.value); run(); };
  runBtn.onclick = run;
  stopBtn.onclick = stop;
  linkBtn.onclick = () => {
    const url = location.origin + location.pathname + "#c=" + pack(code.value);
    history.replaceState(null, "", url);
    if (navigator.clipboard) navigator.clipboard.writeText(url).then(() => say("Link copied: it holds this code."), () => say("The link is in the address bar."));
    else say("The link is in the address bar.");
  };
  code.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); run(); return; }
    if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      const a = code.selectionStart, b = code.selectionEnd;
      code.setRangeText("    ", a, b, "end");
    }
    // Enter keeps the line's indent (one more after a {)
    if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      const a = code.selectionStart;
      const line = code.value.slice(code.value.lastIndexOf("\n", a - 1) + 1, a);
      let indent = line.match(/^[ \t]*/)[0];
      if (/\{\s*$/.test(line)) indent += "    ";
      if (indent) { e.preventDefault(); code.setRangeText("\n" + indent, a, code.selectionEnd, "end"); }
    }
  });

  let first = null;
  if (location.hash.startsWith("#c=")) { try { first = unpack(location.hash.slice(3)); } catch (e) { first = null; } }
  if (first === null) { try { first = localStorage.getItem("corfli-sandbox"); } catch (e) { first = null; } }
  if (first !== null && first.trim() !== "") { code.value = first; } else { pick(0); }
  say("Loading the compiler…");
  start();
})();

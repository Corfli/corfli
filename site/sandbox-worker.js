// The sandbox's worker: the corfli compiler (corfli.wasm, the real one:
// compiler/web.cfl, built for the browser by corfli itself) and the runtime
// for the programs it makes, which also runs the compiler. The page sends
// source text; this compiles it to WebAssembly and runs that, sending back
// what the program prints and asking for what it reads. Nothing leaves the
// browser.
"use strict";
importScripts("runtime.js");

let compiler = null;
// files a program writes stay for the next run (until the page is closed)
const files = corfliMemoryFiles();
// what the person typed and pressed, until the program reads it
let lines = [], keys = [], ended = false, wake = null, asked = "";
// the canvas of a program that draws (corgame), as the runtime wants one:
// the page keeps the real one and sends its keys and clicks here
let screen = null;

function display(off) {
  const handlers = {};
  let rect = { left: 0, top: 0, width: 0, height: 0 };
  return {
    get width() { return off.width; }, set width(v) { off.width = v; },
    get height() { return off.height; }, set height(v) { off.height = v; },
    style: {}, tabIndex: 0, title: "",
    getContext: (kind) => off.getContext(kind),
    addEventListener: (name, f) => { handlers[name] = f; },
    getBoundingClientRect: () => rect,
    focus: () => {},
    fire: (name, e, r) => { if (r) rect = r; e.preventDefault = () => {}; if (handlers[name]) handlers[name](e); },
  };
}

async function load() {
  const res = await fetch("corfli.wasm");
  compiler = await WebAssembly.compile(await res.arrayBuffer());
  postMessage({ type: "ready" });
}

// Builds the source for a target (0 wasm, 1 Linux, 2 Windows): the compiler
// runs as a program of its own, with the source in its memory files, and
// hands back the file's bytes or the errors as text.
async function compile(source, target) {
  let result = null, printed = "";
  const host = {
    args: ["/main.cfl", String(target)],
    write: (fd, text) => { printed += text; },
    readLine: () => null,
    readKey: () => null,
    idle: () => Promise.resolve(),
    now: () => performance.now(),
    files: corfliMemoryFiles({ "/": "", "/main.cfl": source }),
    web: (name, args) => { if (name === "corfli_done") result = args; return 0; },
  };
  try {
    await corfliRun(compiler, host);
  } catch (e) {
    printed += e.message;
  }
  if (!result) return { ok: false, text: "the compiler itself stopped (" + printed.trim() + "): that's a bug in corfli, not in your program\n" };
  if (!result[0]) return { ok: false, text: result[1] };
  return { ok: true, bytes: Uint8Array.from(result[1]) };
}

async function run(msg) {
  const t0 = performance.now();
  const r = await compile(msg.source, 0);
  const compileMs = performance.now() - t0;
  if (!r.ok) {
    postMessage({ type: "errors", text: r.text, compileMs });
    return;
  }
  const out = r.bytes;
  postMessage({ type: "compiled", size: out.length, compileMs });

  // what the program prints goes to the page in batches
  let buffer = [], pending = 0, last = performance.now(), total = 0, cut = false;
  const flush = () => { if (buffer.length) { postMessage({ type: "out", parts: buffer }); buffer = []; pending = 0; } last = performance.now(); };
  const want = (what, secret) => { flush(); if (asked !== what) { asked = what; postMessage({ type: "want", what, secret: !!secret }); } };
  lines = []; keys = []; ended = false; asked = "";
  const host = {
    args: msg.args || [],
    write: (fd, text) => {
      if (cut) return;
      total += text.length;
      if (total > 20000000) { cut = true; buffer.push([2, "\n(the output got too long: the rest isn't shown)\n"]); flush(); throw new Error("too much output"); }
      buffer.push([fd, text]);
      pending += text.length;
      if (pending > 8192 || performance.now() - last > 30) flush();
    },
    readLine: (secret) => {
      if (lines.length) { asked = ""; return lines.shift(); }
      if (ended) return null;
      want("line", secret);
      return undefined;
    },
    readKey: () => {
      if (keys.length) return keys.shift();
      if (ended) return null;
      if (asked !== "key") want("key");
      return undefined;
    },
    // nothing to do for a while: until the time is up, or the page sends
    // a line or a key
    idle: (ms) => new Promise((resolve) => {
      flush();
      let timer = null;
      const done = () => { if (timer !== null) clearTimeout(timer); wake = null; resolve(); };
      wake = done;
      if (ms !== null) timer = setTimeout(done, Math.max(0, ms));
    }),
    now: () => performance.now(),
    files,
  };
  screen = null;
  if (msg.canvas) {
    screen = display(msg.canvas);
    const web = corfliCanvas(screen);
    host.web = (name, args) => {
      const v = web(name, args);
      // the program opened a picture: the page shows it
      if (name === "cg.open") { flush(); postMessage({ type: "display", width: args[0], height: args[1], title: args[2], zoom: args[3] }); }
      return v;
    };
    host.pause = web.pause;
  }
  const t1 = performance.now();
  let code = 1;
  try {
    code = await corfliRun(out, host);
  } catch (e) {
    if (!cut) buffer.push([2, "error: the program couldn't start: " + e.message + "\n"]);
  }
  flush();
  postMessage({ type: "done", code, runMs: performance.now() - t1 });
}

// Builds the source for a target (0 wasm, 1 Linux, 2 Windows) and hands
// the file's bytes to the page, to save. Nothing is run.
async function build(msg) {
  const r = await compile(msg.source, msg.target);
  if (!r.ok) { postMessage({ type: "built", target: msg.target, error: r.text }); return; }
  postMessage({ type: "built", target: msg.target, bytes: r.bytes }, [r.bytes.buffer]);
}

onmessage = (e) => {
  const m = e.data;
  if (m.type === "run") { run(m); return; }
  if (m.type === "build") { build(m); return; }
  if (m.type === "line") lines.push(m.text);
  else if (m.type === "key") keys.push(m.name);
  else if (m.type === "end") ended = true;
  else if (m.type === "ev") { if (screen) screen.fire(m.name, m.e, m.rect); return; }
  if (wake) wake();
};
load().catch((e) => postMessage({ type: "broken", text: String(e && e.message ? e.message : e) }));

// The runtime for Corfli programs built with `corfli build --wasm`.
//
// A program's .wasm does its own arithmetic and control flow, and calls
// in here for everything else: strings (JavaScript strings), lists and
// structs (arrays), printing, input, files, random numbers, errors, and
// tasks: the scheduler that decides which task runs is here.
//
//   corfliRun(wasmBytes, host) -> a promise of the program's exit code
//
// host says where the program's world is:
//   write(fd, text)        1: output, 2: errors
//   readLine(secret)       the next line of input; null at the end of the
//                          input; undefined if none has come yet
//   readKey()              the next key ("a", "left", "enter"...); null at
//                          the end of the input; undefined if none yet
//   idle(ms, input)        a promise: resolves after ms milliseconds (null:
//                          no limit), or sooner when input or a key comes
//   args                   the program's arguments (a list of strings)
//   files                  { read(path), write(path, text), append(path, text),
//                            exists(path), remove(path) }; each throws
//                          1 (no such file), 2 (no permission) or 3 (a folder)
//   now()                  milliseconds, for clock() and wait()
//   run(command, capture)  (optional) runs a shell command: { code, output }
//
// How pausing works: wasm can't stop in the middle of a function. A
// function that can pause is a state machine (see src/wasm.rs): when the
// runtime sets the program's `mode` to 1, every function on the way out
// saves its variables here (sv_*) and returns; to go on, the runtime sets
// mode 2 and calls the task again from the top, each function takes its
// variables back (rs_*) and jumps to where it was.
"use strict";

// The NaN x86 makes from numbers that aren't NaN (its sign bit is set).
const X86_NAN = new Float64Array(new BigUint64Array([0xFFF8000000000000n]).buffer)[0];

async function corfliRun(wasmBytes, host) {
  class Exit { constructor(code) { this.code = code; } }
  class Fail { constructor(text) { this.text = text; } }
  let mem = null, exports = null, mode = null;
  const RUN = 0, PAUSE = 1, RESUME = 2;
  // tasks: the program's own code is the first; `cur` is the one running
  const main = { main: true, frames: [], started: false, done: false, waiter: null };
  let cur = main, live = 0, order = 0, termCode = 0;
  const ready = [], sleepers = [], waiting = [];
  let pendingText = null, pendingExit = null, lastError = "";
  const structs = {}, enums = {};
  let overflowText = "error: stack overflow: the program went too deep (does a function that calls itself stop?)\n";
  const started = host.now();
  const decoder = new TextDecoder("utf-8");

  const fail = (text) => { pendingText = text; pendingExit = null; throw new Fail(text); };
  const num = (v) => typeof v === "bigint" ? Number(v) : v;
  const copy = (v) => Array.isArray(v) ? v.map(copy) : v;
  const eq = (a, b) => {
    if (Array.isArray(a)) {
      if (!Array.isArray(b) || a.length !== b.length) return false;
      for (let i = 0; i < a.length; i++) if (!eq(a[i], b[i])) return false;
      return true;
    }
    return a === b;
  };
  // equality that knows the type: a map's hash table (field 2) doesn't count
  const eqT = (a, b, t) => {
    switch (t.k) {
      case "L": case "O":
        if (a.length !== b.length) return false;
        for (let i = 0; i < a.length; i++) if (!eqT(a[i], b[i], t.of)) return false;
        return true;
      case "S": {
        if (a === null || b === null) return a === b;
        const def = structs[t.id];
        for (let i = 0; i < def.fields.length; i++) {
          if (def.map && i === 2) continue;
          if (!eqT(a[i], b[i], def.fields[i].type)) return false;
        }
        return true;
      }
    }
    return eq(a, b);
  };
  const points = (s) => Array.from(s, (c) => c.codePointAt(0));
  const isPlain = (s) => !/[\uD800-\uDFFF]/.test(s);
  const letters = (s) => isPlain(s) ? s.length : Array.from(s).length;
  // letter index -> index in the JavaScript string
  const unitAt = (s, i) => {
    if (isPlain(s)) return i;
    let u = 0;
    for (let k = 0; k < i && u < s.length; k++) u += s.codePointAt(u) > 0xFFFF ? 2 : 1;
    return u;
  };
  const cmpStr = (a, b) => {
    if (a === b) return 0;
    if (isPlain(a) && isPlain(b)) return a < b ? -1 : 1;
    const x = points(a), y = points(b);
    for (let i = 0; i < x.length && i < y.length; i++) if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
    return x.length < y.length ? -1 : 1;
  };
  const cmp = (a, b) => {
    if (typeof a === "string") return cmpStr(a, b);
    if (typeof a === "number") {
      // nan goes last
      if (a !== a) return b !== b ? 0 : 1;
      if (b !== b) return -1;
    }
    return a < b ? -1 : a > b ? 1 : 0;
  };

  // a double the way Corfli shows it: up to 15 digits (C's %.15g)
  // round(|x| * 10^f), from the exact product like the native runtime
  // (see m_FmtFixed): x >= 0
  const fixedScaled = (x, f) => {
    const dv = new DataView(new ArrayBuffer(8)); dv.setFloat64(0, x);
    const bits = dv.getBigUint64(0);
    let e = Number((bits >> 52n) & 0x7FFn), m = bits & ((1n << 52n) - 1n);
    if (e === 0) e = 1; else m |= 1n << 52n;
    e -= 1075;
    let p = m * 10n ** BigInt(f);
    if (p === 0n) return 0n;
    const near = (v, sh) => { const q = v >> sh, rem = v - (q << sh), half = 1n << (sh - 1n); return rem > half || (rem === half && (q & 1n)) ? q + 1n : q; };
    if (e >= 0) return p << BigInt(e);
    return near(p, BigInt(-e));
  };
  // toExponential(14)'s text with a tie rounded to even, as the native
  // runtime and C do (JavaScript rounds it up): only an odd last digit
  // can come from one, and then x is exactly half a step below it
  const evenTie = (x, t) => {
    const at = t.indexOf("e"), neg = t[0] === "-" ? "-" : "";
    const n = BigInt(t.slice(neg.length, at).replace(".", ""));
    if (!(n & 1n)) return t;
    const k = 14 - parseInt(t.slice(at + 1), 10);
    const dv = new DataView(new ArrayBuffer(8)); dv.setFloat64(0, Math.abs(x));
    const bits = dv.getBigUint64(0);
    let e = Number((bits >> 52n) & 0x7FFn), a = bits & ((1n << 52n) - 1n), b = 1n;
    if (e === 0) e = 1; else a |= 1n << 52n;
    e -= 1074;
    if (k >= 0) a *= 10n ** BigInt(k); else b *= 10n ** BigInt(-k);
    if (e >= 0) a <<= BigInt(e); else b <<= BigInt(-e);
    if (a !== (2n * n - 1n) * b) return t;
    const d = (n - 1n).toString();
    return neg + d[0] + "." + d.slice(1) + t.slice(at);
  };
  const showDouble = (x) => {
    if (x !== x) return "nan";
    if (x === Infinity) return "inf";
    if (x === -Infinity) return "-inf";
    if (x === 0) return "0";
    const e = evenTie(x, x.toExponential(14));
    const at = e.indexOf("e");
    const exp = parseInt(e.slice(at + 1), 10);
    const strip = (t) => t.indexOf(".") < 0 ? t : t.replace(/0+$/, "").replace(/\.$/, "");
    if (exp < -5 || exp >= 15) {
      const a = Math.abs(exp);
      return strip(e.slice(0, at)) + "e" + (exp < 0 ? "-" : "+") + (a < 10 ? "0" + a : a);
    }
    // the same 15 digits, the point moved
    const neg = e[0] === "-" ? "-" : "";
    const d = e.slice(neg.length, at).replace(".", "");
    if (exp < 0) return neg + strip("0." + "0".repeat(-exp - 1) + d);
    return neg + strip(d.slice(0, exp + 1) + "." + d.slice(exp + 1));
  };

  // what a type description says, as a tree (kept: they repeat)
  const descs = new Map();
  const parseDesc = (d) => {
    let t = descs.get(d);
    if (t) return t;
    let i = 0;
    const one = () => {
      const c = d[i++];
      if (c === "L" || c === "O") return { k: c, of: one() };
      if (c === "S" || c === "E") {
        const end = d.indexOf(";", i);
        const id = d.slice(i, end);
        i = end + 1;
        return { k: c, id };
      }
      return { k: c };
    };
    t = one();
    descs.set(d, t);
    return t;
  };
  const quote = (s) => '"' + s.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/\n/g, "\\n").replace(/\t/g, "\\t").replace(/\r/g, "\\r") + '"';
  const showChar = (c) => {
    if (c === 10) return "'\\n'";
    if (c === 9) return "'\\t'";
    if (c === 13) return "'\\r'";
    if (c === 0) return "'\\0'";
    if (c === 39) return "'\\''";
    if (c === 92) return "'\\\\'";
    return "'" + String.fromCodePoint(c) + "'";
  };
  const show = (v, t, inside) => {
    switch (t.k) {
      case "i": case "l": return String(v);
      case "b": return v ? "true" : "false";
      case "c": return inside ? showChar(v) : String.fromCodePoint(v);
      case "s": return inside ? quote(v) : v;
      case "d": return showDouble(v);
      case "a": return "0x" + BigInt.asUintN(64, BigInt(v)).toString(16);
      case "E": return enums[t.id].members[v];
      case "O": return v.length ? show(v[0], t.of, inside) : "none";
      case "L": return "[" + v.map((x) => show(x, t.of, true)).join(", ") + "]";
      case "S": {
        const def = structs[t.id];
        if (def.map) return "{" + v[0].map((k, i) => (v[4] > 0 && v[3][i]) ? null : show(k, def.fields[0].type.of, true) + ": " + show(v[1][i], def.fields[1].type.of, true)).filter((x) => x !== null).join(", ") + "}";
        if (def.tuple) return "(" + def.fields.map((f, i) => show(v[i], f.type, true)).join(", ") + ")";
        if (def.variants) {
            const [name, ...at] = def.variants[v[0]];
            return name + (at.length ? "(" + at.map((i) => show(v[i], def.fields[i].type, true)).join(", ") + ")" : "");
        }
        return def.name + "(" + def.fields.map((f, i) => f.name + " = " + show(v[i], f.type, true)).join(", ") + ")";
      }
    }
    return String(v);
  };

  // random numbers: splitmix64, the same as the native runtime
  const M64 = (1n << 64n) - 1n;
  let randState = 0n, seeded = false;
  const randNext = () => {
    if (!seeded) {
      randState = BigInt(Math.floor(Math.random() * 2 ** 32)) << 32n | BigInt(Math.floor(Math.random() * 2 ** 32));
      seeded = true;
    }
    randState = (randState + 0x9E3779B97F4A7C15n) & M64;
    let x = randState;
    x = ((x ^ (x >> 30n)) * 0xBF58476D1CE4E5B9n) & M64;
    x = ((x ^ (x >> 27n)) * 0x94D049BB133111EBn) & M64;
    return x ^ (x >> 31n);
  };
  const randRange = (a, b) => {
    const count = (b - a + 1n) & M64;
    const r = randNext();
    return BigInt.asIntN(64, (count === 0n ? r : (r * count) >> 64n) + a);
  };

  const fileError = (verb, e, place, writing) => {
    const why = e === 1 ? (writing ? "the folder it goes in doesn't exist" : "there's no such file") : e === 2 ? "no permission" : e === 3 ? "it's a folder" : "";
    fail("error: can't " + verb + " the file" + (why ? ": " + why : "") + "\n" + place);
  };
  const outside = (i, n, place) => fail("error: index " + i + " is outside the list (" + (n ? "length " + n + ": indexes go 0 to " + (n - 1) : "it's empty") + ")\n" + place);
  const isWhole = (s) => /^[ \t]*[+-]?[0-9]+[ \t]*$/.test(s);
  const isNumber = (s) => /^[ \t]*[+-]?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?[ \t]*$/.test(s);
  const sliceEnds = (from, to, n) => {
    let a = num(from), b = num(to);
    if (a < 0) a = 0;
    if (b > n) b = n;
    if (b < a) b = a;
    return [a, b];
  };

  const rt = {
    nothing: () => null,
    lit: (ptr, len) => decoder.decode(new Uint8Array(mem.buffer, ptr, len)),
    types: (text) => {
      for (const line of text.split("\n")) {
        if (!line) continue;
        const parts = line.split("|");
        if (line[0] === "S") {
          structs[parts[0].slice(1)] = { name: parts[1], fields: parts.slice(2).map((f) => { const at = f.indexOf("="); return { name: f.slice(0, at), desc: f.slice(at + 1) }; }) };
        } else if (line[0] === "T") {
          structs[parts[0].slice(1)].tuple = true;
        } else if (line[0] === "M") {
          structs[parts[0].slice(1)].map = true;
        } else if (line[0] === "V") {
          structs[parts[0].slice(1)].variants = parts.slice(1).map((p) => p.split(":").map((x, i) => i ? +x : x));
        } else {
          enums[parts[0].slice(1)] = { name: parts[1], members: parts.slice(2) };
        }
      }
      for (const id in structs) for (const f of structs[id].fields) f.type = parseDesc(f.desc);
    },
    overflow: (text) => { overflowText = text; },
    box_i: (v) => v, box_u: (v) => v >>> 0, box_b: (v) => v !== 0, box_l: (v) => v, box_ul: (v) => BigInt.asUintN(64, v), box_d: (v) => v,
    unbox_i: (v) => Number(v) | 0, unbox_l: (v) => BigInt(v), unbox_d: (v) => v,
    copy, list_new: () => [], push: (l, v) => { l.push(v); }, len: (l) => l.length,
    // (a mut self method worked on a copy: it goes back unless the variable was replaced meanwhile)
    self_back: (cur, orig, copy) => cur === orig ? copy : cur,
    get: (l, i) => l[i], set: (l, i, v) => { l[i] = v; },
    at: (l, i, place) => { const k = num(i); if (k < 0 || k >= l.length) outside(i, l.length, place); return l[k]; },
    // (lists of plain numbers, with a plain index: see plain_item in wasm.rs)
    at_i: (l, i, place) => { if (i < 0 || i >= l.length) outside(i, l.length, place); return l[i]; },
    at_d: (l, i, place) => { if (i < 0 || i >= l.length) outside(i, l.length, place); return l[i]; },
    set_i: (l, i, v, place) => { if (i < 0 || i >= l.length) outside(i, l.length, place); l[i] = v; },
    set_d: (l, i, v, place) => { if (i < 0 || i >= l.length) outside(i, l.length, place); l[i] = v; },
    set_at: (l, i, v, place) => { const k = num(i); if (k < 0 || k >= l.length) outside(i, l.length, place); l[k] = v; },
    insert: (l, i, v, place) => { const k = num(i); if (k < 0 || k > l.length) outside(i, l.length, place); l.splice(k, 0, v); },
    pop: (l, text) => { if (!l.length) fail(text); return l.pop(); },
    remove: (l, i, place) => { const k = num(i); if (k < 0 || k >= l.length) outside(i, l.length, place); return l.splice(k, 1)[0]; },
    clear: (l) => { l.length = 0; },
    eq: (a, b) => eq(a, b) ? 1 : 0,
    eq_t: (a, b, d) => eqT(a, b, parseDesc(d)) ? 1 : 0,
    find: (l, v) => { for (let i = 0; i < l.length; i++) if (eq(l[i], v)) return i; return -1; },
    sort: (l) => { l.sort(cmp); },
    sort_by: (l, f) => { const withPlace = l.map((v, i) => [v, i]); withPlace.sort((a, b) => cmp(a[0][f], b[0][f]) || a[1] - b[1]); for (let i = 0; i < l.length; i++) l[i] = withPlace[i][0]; },
    reverse: (l) => { l.reverse(); },
    shuffle: (l) => { for (let k = l.length - 1; k >= 1; k--) { const j = Number(randRange(0n, BigInt(k))); const t = l[j]; l[j] = l[k]; l[k] = t; } },
    // ---------- tasks ----------
    sv_i: (v) => { cur.frames.push(v); }, sv_l: (v) => { cur.frames.push(v); }, sv_d: (v) => { cur.frames.push(v); }, sv_r: (v) => { cur.frames.push(v); },
    rs_i: () => cur.frames.pop(), rs_l: () => cur.frames.pop(), rs_d: () => cur.frames.pop(), rs_r: () => cur.frames.pop(),
    // starts a function as a task (or thread) right away; the caller goes
    // on as soon as it pauses or ends
    spawn: (fn, args) => { const t = { fn, args, frames: [], started: false, done: false, result: null, waiter: null }; live++; runTask(t); return t; },
    task_done: (t) => t === null || t.done ? 1 : 0,
    await: (t, gone) => {
      if (mode.value === RESUME) mode.value = RUN;
      if (t === null) fail(gone);
      if (t.done) return t.result === undefined ? null : t.result;
      t.waiter = cur;
      mode.value = PAUSE;
      return null;
    },
    await_all: (l) => {
      if (mode.value === RESUME) mode.value = RUN;
      for (const t of l) if (!t.done) { t.waiter = cur; mode.value = PAUSE; return null; }
      return l.map((t) => t.result === undefined ? null : t.result);
    },
    opt_value: (o, text) => { if (!o.length) fail(text); return o[0]; },
    show: (v, d) => show(v, parseDesc(d), false),
    cat: (a, b) => a + b,
    print: (s) => { host.write(1, s); },
    fail,
    exit: (code) => { pendingExit = new Exit(code); throw pendingExit; },
    caught: () => {
      if (pendingExit) throw pendingExit;
      let t = pendingText || "";
      pendingText = null;
      if (t.startsWith("error: ")) t = t.slice(7);
      const nl = t.indexOf("\n");
      lastError = nl < 0 ? t : t.slice(0, nl);
    },
    m_LastError: () => lastError,
    args: () => host.args.slice(),
    clock: () => BigInt(Math.round((host.now() - started) * 1e6)),
    wait: (ms) => {
      if (mode.value === RESUME) { mode.value = RUN; return; }
      cur.deadline = host.now() + (ms > 0 ? ms : 0);
      cur.order = order++;
      sleepers.push(cur);
      mode.value = PAUSE;
    },
    key: (ms) => {
      if (mode.value === RESUME) { mode.value = RUN; const v = cur.got; cur.got = undefined; return v; }
      const k = host.readKey();
      if (k !== undefined) return k === null ? "" : k;
      if (ms === 0) return "";
      cur.want = { key: true, until: ms < 0 ? Infinity : host.now() + ms };
      waiting.push(cur);
      mode.value = PAUSE;
      return null;
    },
    m_TermRun: (cmd) => { if (!host.run) fail("error: this program can't run commands here (there's no system under it)\n"); termCode = host.run(cmd, false).code; return termCode; },
    m_TermCapture: (cmd) => { if (!host.run) fail("error: this program can't run commands here (there's no system under it)\n"); const r = host.runKept ? host.runKept(cmd) : host.run(cmd, true); termCode = r.code; return r.output; },
    m_TermCode: () => termCode,
    // a call to the page the program runs in (see `unsafe web(...)`)
    web: (name, args) => {
      if (!host.web) fail("error: this program draws on a web page (it called " + name + "): open the .html that corfli build --wasm made next to it\n");
      const v = host.web(name, args);
      return typeof v === "bigint" ? v : BigInt(Math.trunc(Number(v) || 0));
    },
    // (a NaN made here is the one x86 makes, as native programs get it)
    fmod: (a, b) => { const r = a % b; return r !== r && a === a && b === b ? X86_NAN : r; },
    // a debug build's multiply: does a * b fit in 64 bits?
    mul_fits: (a, b, signed) => { if (signed) { const p = a * b; return p >= -(1n << 63n) && p < (1n << 63n) ? 1 : 0; } const p = BigInt.asUintN(64, a) * BigInt.asUintN(64, b); return p < (1n << 64n) ? 1 : 0; },
    rand_range: randRange,
    m_RandDouble: () => Number(randNext() >> 11n) / 9007199254740992,
    m_Seed: (n) => { randState = BigInt.asUintN(64, BigInt(n)); seeded = true; },

    str_len: letters,
    str_eq: (a, b) => a === b ? 1 : 0,
    // (for the map helpers: any good mix of the string does)
    str_hash: (s) => { let h = 2166136261; for (let i = 0; i < s.length; i++) { h = Math.imul(h ^ s.charCodeAt(i), 16777619) >>> 0; } h ^= h >>> 15; h = Math.imul(h, 2246822507) >>> 0; h ^= h >>> 13; return BigInt(h); },
    str_at: (s, i, text) => { const k = num(i); if (k < 0 || k >= letters(s)) fail(text); return s.codePointAt(unitAt(s, k)); },
    str_decode: (s, at) => s.codePointAt(num(at)),
    str_next: (s, at) => { const k = num(at); if (k < 0) return 0n; return BigInt(Math.min(s.length, k + (s.codePointAt(k) > 0xFFFF ? 2 : 1))); },
    m_Cmp: cmpStr,
    m_Upper: (s) => s.replace(/[a-z]+/g, (t) => t.toUpperCase()),
    m_Lower: (s) => s.replace(/[A-Z]+/g, (t) => t.toLowerCase()),
    m_Trim: (s) => s.replace(/^[ \t\n\r]+/, "").replace(/[ \t\n\r]+$/, ""),
    m_Contains: (s, t) => s.includes(t) ? 1 : 0,
    m_StartsWith: (s, t) => s.startsWith(t) ? 1 : 0,
    m_EndsWith: (s, t) => s.endsWith(t) ? 1 : 0,
    m_Find: (s, t) => { const u = s.indexOf(t); return u < 0 ? -1 : letters(s.slice(0, u)); },
    m_Replace: (s, a, b) => a === "" ? s : s.split(a).join(b),
    m_Repeat: (s, n) => num(n) > 0 ? s.repeat(num(n)) : "",
    m_Split: (s, sep) => sep === "" ? Array.from(s) : s.split(sep),
    m_Words: (s) => s.split(/[ \t\n\r]+/).filter((w) => w !== ""),
    m_Lines: (s) => { if (s === "") return []; const l = s.split("\n"); if (l[l.length - 1] === "") l.pop(); return l.map((x) => x.endsWith("\r") ? x.slice(0, -1) : x); },
    m_Chars: (s) => points(s),
    m_IsInt: (s) => { if (!isWhole(s)) return 0; const v = BigInt(s.trim()); return v >= -2147483648n && v <= 2147483647n ? 1 : 0; },
    m_IsDouble: (s) => isNumber(s) ? 1 : 0,
    m_Slice: (s, from, to) => { const [a, b] = sliceEnds(from, to, letters(s)); return isPlain(s) ? s.slice(a, b) : Array.from(s).slice(a, b).join(""); },
    m_Join: (l, sep) => l.join(sep),
    m_ListSlice: (l, from, to) => { const [a, b] = sliceEnds(from, to, l.length); return l.slice(a, b).map(copy); },
    m_ListRepeat: (l, n) => { const out = []; for (let k = 0; k < num(n); k++) for (const v of l) out.push(copy(v)); return out; },
    m_FmtFixed: (x, n) => { if (x !== x) return "nan"; if (x === Infinity) return "inf"; if (x === -Infinity) return "-inf"; const f = Math.min(100, Math.max(0, num(n)));
      // what the native runtime does: |x| * 10^f in the x87's 80-bit numbers
      // (10^f exact there, so one rounding to 64 bits), then to a whole
      // number, both to nearest even
      if (f > 27) { const t = x.toFixed(f); return /^-[0.]*$/.test(t) ? t.slice(1) : t; }
      const q = fixedScaled(Math.abs(x), f);
      if (q >= 9223372036854775808n) return showDouble(x);
      let d = q.toString();
      if (f > 0) { if (d.length <= f) d = "0".repeat(f + 1 - d.length) + d; d = d.slice(0, d.length - f) + "." + d.slice(d.length - f); }
      return (x < 0 || Object.is(x, -0)) && q !== 0n ? "-" + d : d;
    },
    m_Pad: (s, width, align, zeros) => {
      const w = num(width), n = letters(s);
      if (n >= w) return s;
      const gap = w - n;
      if (num(zeros)) return s.startsWith("-") ? "-" + "0".repeat(gap) + s.slice(1) : "0".repeat(gap) + s;
      const a = num(align);
      if (a === 2) return " ".repeat(gap) + s;
      if (a === 3) { const left = gap >> 1; return " ".repeat(left) + s + " ".repeat(gap - left); }
      return s + " ".repeat(gap);
    },
    // (never -0: native code gives 0 there)
    m_Round: (x) => (x < 0 ? -Math.round(-x) : Math.round(x)) + 0,
    m_Sin: Math.sin, m_Cos: Math.cos, m_Tan: Math.tan, m_Atan: Math.atan, m_Atan2: Math.atan2,
    m_Exp: Math.exp, m_Log: Math.log, m_Log2: Math.log2, m_Log10: Math.log10, m_Pow: (x, y) => (x === 1 || (x === -1 && (y === Infinity || y === -Infinity))) ? 1 : Math.pow(x, y),  // (C's pow: 1 ** anything is 1, (-1) ** inf is 1)

    parse_l: (s, lo, hi, text) => { if (!isWhole(s)) fail(text); const v = BigInt(s.trim()); if (v < BigInt(lo) || v > BigInt(hi)) fail(text); return BigInt.asIntN(64, v); },
    parse_d: (s, text) => { if (!isNumber(s)) fail(text); return Number(s.trim()); },
    input_line: (prompt, secret) => {
      let line;
      if (mode.value === RESUME) { mode.value = RUN; line = cur.got; cur.got = undefined; } else {
        if (prompt) host.write(1, prompt);
        line = host.readLine(secret !== 0);
      }
      if (line === undefined) { cur.want = { secret: secret !== 0 }; waiting.push(cur); mode.value = PAUSE; return null; }
      return line === null ? "" : line;
    },
    input_typed: (prompt, kind, lo, hi, secret) => {
      let line;
      if (mode.value === RESUME) { mode.value = RUN; line = cur.got; cur.got = undefined; } else {
        if (prompt) host.write(1, prompt);
        line = host.readLine(secret !== 0);
      }
      for (;;) {
        // no line yet: this task pauses until one comes
        if (line === undefined) { cur.want = { secret: secret !== 0 }; waiting.push(cur); mode.value = PAUSE; return null; }
        if (line === null) return null;
        if (kind === 0) return line;
        if (kind === 1 || kind === 2) {
          if (isWhole(line)) { const v = BigInt(line.trim()); if (v >= BigInt(lo) && v <= BigInt(hi)) return line; }
          host.write(1, "please enter a whole number from " + lo + " to " + hi + "\n");
        } else if (kind === 3) {
          if (Array.from(line).length === 1) return line;
          host.write(1, "please enter exactly one letter\n");
        } else if (kind === 4) {
          if (/^[ \t]*(yes|no|y|n|true|false|1|0)[ \t]*$/i.test(line)) return line;
          host.write(1, "please answer yes or no\n");
        } else {
          if (isNumber(line)) return line;
          host.write(1, "please enter a number\n");
        }
        if (prompt) host.write(1, prompt);
        line = host.readLine(secret !== 0);
      }
    },
    in_l: (line) => BigInt.asIntN(64, BigInt(line.trim())),
    in_c: (line) => line.codePointAt(0),
    in_b: (line) => /^[ \t]*(yes|y|true|1)[ \t]*$/i.test(line) ? 1 : 0,
    in_d: (line) => Number(line.trim()),

    file_read: (path, place) => { try { return host.files.read(path); } catch (e) { fileError("read", e, place, false); } },
    file_write: (path, text, place) => { try { host.files.write(path, text); } catch (e) { fileError("write", e, place, true); } },
    file_append: (path, text, place) => { try { host.files.append(path, text); } catch (e) { fileError("write", e, place, true); } },
    file_exists: (path) => host.files.exists(path) ? 1 : 0,
    file_delete: (path, place) => { try { host.files.remove(path); } catch (e) { fileError("delete", e, place, false); } },
  };

  // Runs a task until it pauses or ends: from its start, or on from
  // where it paused.
  function runTask(t) {
    const before = cur;
    cur = t;
    mode.value = t.started ? RESUME : RUN;
    t.started = true;
    let result = null;
    if (t.main) exports.main(); else result = exports.run_task(t.fn, t.args);
    if (mode.value === PAUSE) {
      // (it put itself where it will be found again)
      mode.value = RUN;
    } else {
      t.done = true;
      t.result = result;
      if (!t.main) live--;
      if (t.waiter) { ready.push(t.waiter); t.waiter = null; }
    }
    cur = before;
  }

  // The scheduler, as the native one: tasks whose time has come join the
  // queue (earliest first), the first in the queue runs; with nothing to
  // run, it sleeps until the first one is due or input comes. The program
  // ends when its own code and every task have finished.
  async function schedule() {
    runTask(main);
    let rested = host.now();
    for (;;) {
      // a game that finished a frame waits for the screen's next one
      const frame = host.pause ? host.pause() : null;
      if (frame) { await frame; rested = host.now(); continue; }
      const now = host.now();
      // a program that never has to wait still lets the page (or Node)
      // have a turn now and then: keys and clicks come in, pictures show
      if (now - rested > 12) { await host.idle(0, false); rested = host.now(); continue; }
      if (sleepers.length) {
        sleepers.sort((a, b) => a.deadline - b.deadline || a.order - b.order);
        while (sleepers.length && sleepers[0].deadline <= now) ready.push(sleepers.shift());
      }
      for (let i = 0; i < waiting.length; i++) {
        const t = waiting[i];
        let v;
        if (t.want.key) {
          v = host.readKey();
          if (v === null || (v === undefined && t.want.until <= now)) v = "";
        } else {
          v = host.readLine(t.want.secret);
        }
        if (v !== undefined) { t.got = v; waiting.splice(i--, 1); ready.push(t); }
      }
      if (ready.length) { runTask(ready.shift()); continue; }
      if (!sleepers.length && !waiting.length) {
        if (main.done && live === 0) return;
        fail("error: every task is waiting for another task, so none can go on\n");
      }
      let until = sleepers.length ? sleepers[0].deadline : Infinity;
      for (const t of waiting) if (t.want.key && t.want.until < until) until = t.want.until;
      const ms = until === Infinity ? null : until - now;
      if (ms !== null && ms < 1.5 && !waiting.length) {
        // too short for a timer to be on time: spin
        while (host.now() < until) { /* spin */ }
      } else {
        await host.idle(ms, waiting.length > 0);
        rested = host.now();
      }
    }
  }

  // (a module compiled already runs again without compiling it again)
  const module = wasmBytes instanceof WebAssembly.Module ? wasmBytes : new WebAssembly.Module(wasmBytes);
  const imports = {};
  for (const imp of WebAssembly.Module.imports(module)) {
    const base = imp.name.split("$")[0];
    if (!rt[base]) throw new Error("the runtime has no " + base);
    // a routine that gives back a 64-bit number gives a BigInt
    const f = rt[base];
    imports[imp.name] = imp.name.endsWith("_l") ? (...a) => { const v = f(...a); return typeof v === "bigint" ? v : BigInt(v); } : f;
  }
  const instance = new WebAssembly.Instance(module, { rt: imports });
  exports = instance.exports;
  mem = exports.mem;
  mode = exports.mode;
  try {
    exports.init();
    await schedule();
    return 0;
  } catch (e) {
    if (e instanceof Exit) return e.code;
    if (e instanceof Fail) { host.write(2, e.text); return 1; }
    if (e instanceof RangeError) { host.write(2, overflowText); return 1; }
    host.write(2, "error: the program stopped: " + (e && e.message ? e.message : e) + "\n");
    return 1;
  }
}

// In-memory files, for a host with no disk (a browser).
function corfliMemoryFiles(start) {
  const files = new Map(Object.entries(start || {}));
  return {
    read: (p) => { if (!files.has(p)) throw 1; return files.get(p); },
    write: (p, t) => { files.set(p, t); },
    append: (p, t) => { files.set(p, (files.get(p) || "") + t); },
    exists: (p) => files.has(p),
    remove: (p) => { if (!files.has(p)) throw 1; files.delete(p); },
    all: files,
  };
}

// A canvas for programs that draw (the corgame module): what its
// `unsafe web("cg....")` calls do. The picture is a grid of pixels drawn
// here the same way corgame draws it on Linux and Windows; show() puts it
// on the canvas. Gives back the function to use as host.web.
function corfliCanvas(canvas) {
  let w = 0, h = 0, buf = null, img = null, ctx = null, font = [], closed = false;
  const held = new Set(), hits = new Set();
  let frameHits = new Set();
  const mouse = { x: 0, y: 0, down: false, clicked: false, frameClicked: false };
  const NAMES = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down", " ": "space", Enter: "enter", Escape: "escape", Tab: "tab", Backspace: "backspace", Shift: "shift", Control: "ctrl" };
  const keyName = (e) => NAMES[e.key] || (Array.from(e.key).length === 1 ? e.key.toLowerCase() : "");
  canvas.tabIndex = 0;
  canvas.addEventListener("keydown", (e) => {
    const n = keyName(e);
    if (!n || e.metaKey || (e.ctrlKey && n !== "ctrl")) return;
    e.preventDefault();
    if (!held.has(n)) { held.add(n); hits.add(n); }
  });
  canvas.addEventListener("keyup", (e) => { const n = keyName(e); if (n) held.delete(n); });
  canvas.addEventListener("blur", () => { held.clear(); mouse.down = false; });
  const place = (e) => {
    const r = canvas.getBoundingClientRect();
    if (r.width > 0 && w > 0) {
      // (full screen, the picture keeps its shape: bars at two sides)
      const s = Math.min(r.width / w, r.height / h);
      mouse.x = Math.floor((e.clientX - r.left - (r.width - w * s) / 2) / s);
      mouse.y = Math.floor((e.clientY - r.top - (r.height - h * s) / 2) / s);
    }
  };
  canvas.addEventListener("pointermove", place);
  canvas.addEventListener("pointerdown", (e) => { place(e); mouse.down = true; mouse.clicked = true; canvas.focus(); });
  canvas.addEventListener("pointerup", (e) => { place(e); mouse.down = false; });
  canvas.addEventListener("pointerleave", () => { mouse.down = false; });

  // 0xRRGGBB to the canvas's own order (red first in memory)
  const px = (c) => (0xFF000000 | (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF)) >>> 0;
  const rect = (x, y, rw, rh, c) => {
    const x0 = Math.max(x, 0), y0 = Math.max(y, 0), x1 = Math.min(x + rw, w), y1 = Math.min(y + rh, h);
    if (x1 <= x0) return;
    const v = px(c);
    for (let row = y0; row < y1; row++) buf.fill(v, row * w + x0, row * w + x1);
  };
  const dot = (x, y, c) => { if (x >= 0 && y >= 0 && x < w && y < h) buf[y * w + x] = px(c); };
  const side = (ax, ay, bx, by, x, y) => (bx - ax) * (y - ay) - (by - ay) * (x - ax);
  const calls = {
    "cg.open": (cw, ch, title, zoom, letters) => {
      w = cw; h = ch; font = letters; closed = false;
      canvas.width = w; canvas.height = h;
      cssWidth = (w * zoom) + "px";
      if (typeof document === "undefined" || document.fullscreenElement !== canvas) canvas.style.width = cssWidth;
      canvas.style.imageRendering = "pixelated";
      canvas.title = title;
      ctx = canvas.getContext("2d");
      img = ctx.createImageData(w, h);
      buf = new Uint32Array(img.data.buffer);
      buf.fill(0xFF000000);
      return 1;
    },
    "cg.frame": () => { frameHits = new Set(hits); hits.clear(); mouse.frameClicked = mouse.clicked; mouse.clicked = false; return closed ? 0 : 1; },
    "cg.key": (n) => held.has(n) ? 1 : 0,
    "cg.pressed": (n) => frameHits.has(n) ? 1 : 0,
    "cg.mouse": (i) => i === 0 ? mouse.x : i === 1 ? mouse.y : i === 2 ? (mouse.down ? 1 : 0) : (mouse.frameClicked ? 1 : 0),
    "cg.close": () => { closed = true; return 0; },
    "cg.fill": (c) => { buf.fill(px(c)); return 0; },
    "cg.rect": (x, y, rw, rh, c) => { rect(x, y, rw, rh, c); return 0; },
    "cg.get": (x, y) => { if (x < 0 || y < 0 || x >= w || y >= h) return 0; const v = buf[y * w + x]; return (v & 0xFF) << 16 | (v & 0xFF00) | (v >> 16 & 0xFF); },
    "cg.line": (x1, y1, x2, y2, c) => {
      const dx = Math.abs(x2 - x1), dy = -Math.abs(y2 - y1), sx = x1 < x2 ? 1 : -1, sy = y1 < y2 ? 1 : -1;
      let err = dx + dy, x = x1, y = y1;
      for (;;) {
        dot(x, y, c);
        if (x === x2 && y === y2) break;
        const e2 = 2 * err;
        if (e2 >= dy) { err += dy; x += sx; }
        if (e2 <= dx) { err += dx; y += sy; }
      }
      return 0;
    },
    "cg.circle": (cx, cy, r, c) => { for (let dy = -r; dy <= r; dy++) { const dx = Math.floor(Math.sqrt(r * r - dy * dy)); rect(cx - dx, cy + dy, 2 * dx + 1, 1, c); } return 0; },
    "cg.ring": (cx, cy, r, c) => {
      let x = r, y = 0, err = 1 - r;
      while (x >= y) {
        dot(cx + x, cy + y, c); dot(cx - x, cy + y, c); dot(cx + x, cy - y, c); dot(cx - x, cy - y, c);
        dot(cx + y, cy + x, c); dot(cx - y, cy + x, c); dot(cx + y, cy - x, c); dot(cx - y, cy - x, c);
        y++;
        if (err < 0) err += 2 * y + 1; else { x--; err += 2 * (y - x) + 1; }
      }
      return 0;
    },
    "cg.triangle": (x1, y1, x2, y2, x3, y3, c) => {
      const x0 = Math.max(Math.min(x1, x2, x3), 0), xe = Math.min(Math.max(x1, x2, x3), w - 1);
      const y0 = Math.max(Math.min(y1, y2, y3), 0), ye = Math.min(Math.max(y1, y2, y3), h - 1);
      const v = px(c);
      for (let y = y0; y <= ye; y++) for (let x = x0; x <= xe; x++) {
        const a = side(x1, y1, x2, y2, x, y), b = side(x2, y2, x3, y3, x, y), d = side(x3, y3, x1, y1, x, y);
        if ((a >= 0 && b >= 0 && d >= 0) || (a <= 0 && b <= 0 && d <= 0)) buf[y * w + x] = v;
      }
      return 0;
    },
    "cg.text": (text, x, y, c, size) => {
      let at = x;
      for (const ch of text) {
        const code = ch.codePointAt(0);
        if (code > 32 && code < 127) {
          const base = (code - 32) * 11;
          for (let row = 0; row < 11; row++) {
            const bits = font[base + row];
            for (let col = 0; col < 6; col++) if (bits >> (5 - col) & 1) rect(at + col * size, y + row * size, size, size, c);
          }
        }
        at += 6 * size;
      }
      return 0;
    },
    "cg.draw": (pixels, iw, ih, x, y, scale) => {
      for (let row = 0; row < ih; row++) for (let col = 0; col < iw; col++) {
        const c = pixels[row * iw + col];
        if (c >= 0) rect(x + col * scale, y + row * scale, scale, scale, c);
      }
      return 0;
    },
    "cg.show": () => { ctx.putImageData(img, 0, 0); return 0; },
    // the round is over: the program's next wait lasts until the screen
    // draws again (see pause below), not until a timer that drifts
    // against the screen and so shows some frames twice and skips others
    "cg.tick": (fps) => { wantFps = Math.max(1, fps); return 0; },
    // how long the last round took, in millionths of a second
    "cg.dt": () => Math.round(Math.min(lastDt, 250) * 1000),
  };
  let wantFps = 0, next = 0, shown = 0, lastDt = 1000 / 60, cssWidth = "";
  // full screen: the picture as big as fits, its shape kept
  if (typeof document !== "undefined") document.addEventListener("fullscreenchange", () => {
    const full = document.fullscreenElement === canvas, s = canvas.style;
    s.width = full ? "100vw" : cssWidth;
    s.height = full ? "100vh" : "";
    s.maxWidth = full ? "none" : "";
    s.maxHeight = full ? "none" : "";
    s.objectFit = full ? "contain" : "";
    s.borderRadius = full ? "0" : "";
    canvas.focus();
  });
  const web = (name, args) => { const f = calls[name]; if (!f) throw new Error("the page has no " + name); return f(...args); };
  // A promise for the screen's next frame that is due at the speed the
  // game asked for (every frame of a 60 Hz screen at 60 fps, every other
  // one at 30, two in five of a 144 Hz screen...), or null when the game
  // isn't waiting for one.
  web.pause = () => {
    if (!wantFps) return null;
    const target = 1000 / wantFps;
    wantFps = 0;
    if (typeof requestAnimationFrame !== "function") return new Promise((done) => setTimeout(done, target));
    return new Promise((done) => {
      const step = (ts) => {
        // (2 ms early still counts: frames don't come exactly on time)
        if (ts < next - 2) { requestAnimationFrame(step); return; }
        next = Math.max(next + target, ts + target - 2);
        lastDt = shown ? ts - shown : target;
        shown = ts;
        done();
      };
      requestAnimationFrame(step);
    });
  };
  return web;
}

// Runs a program in a page, drawing on a canvas: the program as bytes
// (or as base64 text). What it prints goes to `say` (or the console).
function corfliPlay(program, canvas, say) {
  const bytes = typeof program === "string" ? Uint8Array.from(atob(program), (c) => c.charCodeAt(0)) : program;
  let line = "";
  const host = {
    args: [],
    write: (fd, text) => {
      if (say) { say(fd, text); return; }
      line += text;
      let nl;
      while ((nl = line.indexOf("\n")) >= 0) { (fd === 2 ? console.error : console.log)(line.slice(0, nl)); line = line.slice(nl + 1); }
    },
    readLine: () => null,
    readKey: () => null,
    idle: (ms) => new Promise((done) => setTimeout(done, ms === null ? 50 : Math.max(0, ms))),
    now: () => performance.now(),
    files: corfliMemoryFiles(),
    web: corfliCanvas(canvas),
  };
  host.pause = host.web.pause;
  canvas.focus();
  return corfliRun(bytes, host);
}

// Shows a game's canvas on the whole screen, or back in the page.
function corfliFullscreen(canvas) {
  if (document.fullscreenElement) { document.exitFullscreen(); return; }
  const go = canvas.requestFullscreen || canvas.webkitRequestFullscreen;
  if (go) { const p = go.call(canvas); if (p && p.catch) p.catch(() => {}); }
  canvas.focus();
}

// A key's name from the bytes a terminal sends, taken off the front of
// `text`: [name, how many characters it took] (null: nothing there).
function corfliKeyName(text) {
  if (text === "") return null;
  const c = text.charCodeAt(0);
  if (c === 27) {
    const m = /^\x1b\[([0-9]*)([A-Za-z~])/.exec(text) || /^\x1bO([A-Z])/.exec(text);
    if (!m) return ["esc", 1];
    const last = m[m.length - 1], n = m.length === 3 ? m[1] : "";
    const named = { A: "up", B: "down", C: "right", D: "left", H: "home", F: "end" }[last]
      || (last === "~" ? { 1: "home", 2: "insert", 3: "delete", 4: "end", 5: "pageup", 6: "pagedown", 7: "home", 8: "end" }[n] : null);
    return [named || "esc", named ? m[0].length : 1];
  }
  if (c === 13 || c === 10) return ["enter", 1];
  if (c === 9) return ["tab", 1];
  if (c === 127 || c === 8) return ["backspace", 1];
  if (c >= 1 && c <= 26) return ["ctrl+" + String.fromCharCode(96 + c), 1];
  const cp = text.codePointAt(0);
  return [String.fromCodePoint(cp), cp > 0xFFFF ? 2 : 1];
}

// Node: `node program.js [arguments]` runs program.wasm next to it.
function corfliNode(wasmPath, argv) {
  // Node's stack is about 1 MB, a native program's 8: once, Node starts
  // again with the system's stack (raised when it may be) given to it, so
  // calls go as deep as in the native build
  if (process.platform !== "win32" && !process.env.CORFLI_STACK && !process.execArgv.some((a) => a.startsWith("--stack-size"))) {
    const sh = 'ulimit -s 1048576 2>/dev/null || ulimit -s unlimited 2>/dev/null; s=$(ulimit -s); if [ "$s" = unlimited ]; then k=900000; else k=$((s * 9 / 10)); fi; exec "$0" --stack-size=$k "$@"';
    const r = require("child_process").spawnSync("/bin/sh", ["-c", sh, process.execPath, ...process.execArgv, process.argv[1], ...argv], { stdio: "inherit", env: Object.assign({}, process.env, { CORFLI_STACK: "1" }) });
    if (!r.error) { process.exitCode = r.status === null ? 128 + (require("os").constants.signals[r.signal] || 0) : r.status; return Promise.resolve(); }
  }
  const fs = require("fs");
  const code = (e) => { throw e.code === "ENOENT" ? 1 : e.code === "EACCES" || e.code === "EPERM" ? 2 : e.code === "EISDIR" ? 3 : 0; };
  const tty = !!process.stdin.isTTY;
  let buffered = "", ended = false, raw = false, wake = null;
  const chunk = Buffer.alloc(65536);
  // reads more of the input, waiting for it (false at its end)
  const more = () => {
    if (ended) return false;
    let n = 0;
    for (;;) {
      try { n = fs.readSync(0, chunk, 0, chunk.length, null); break; } catch (e) { if (e.code === "EAGAIN") continue; n = 0; break; }
    }
    if (n <= 0) { ended = true; return false; }
    buffered += chunk.toString("utf8", 0, n);
    return true;
  };
  // keys on a terminal come as they're pressed, not at Enter
  const onData = (d) => { buffered += d.toString("utf8"); if (wake) { const w = wake; wake = null; w(); } };
  const keys = (on) => {
    if (!tty || raw === on) return;
    raw = on;
    process.stdin.setRawMode(on);
    if (on) { process.stdin.on("data", onData); process.stdin.resume(); } else { process.stdin.removeListener("data", onData); process.stdin.pause(); }
  };
  const host = {
    args: argv,
    write: (fd, text) => { fs.writeSync(fd, text); },
    readLine: () => {
      keys(false);
      for (;;) {
        const nl = buffered.indexOf("\n");
        if (nl >= 0) { let line = buffered.slice(0, nl); buffered = buffered.slice(nl + 1); if (line.endsWith("\r")) line = line.slice(0, -1); return line; }
        if (!more()) { if (buffered === "") return null; const line = buffered; buffered = ""; return line; }
      }
    },
    readKey: () => {
      if (tty) {
        keys(true);
        const k = corfliKeyName(buffered);
        if (!k) return undefined;
        buffered = buffered.slice(k[1]);
        if (k[0] === "ctrl+c") { keys(false); process.exit(130); }
        return k[0];
      }
      // not a terminal: the input's bytes, one key at a time
      if (buffered === "" && !more()) return null;
      const k = corfliKeyName(buffered);
      buffered = buffered.slice(k[1]);
      return k[0];
    },
    idle: (ms) => new Promise((resolve) => {
      let timer = null;
      const done = () => { if (timer) clearTimeout(timer); wake = null; resolve(); };
      if (raw) wake = done;
      if (ms !== null) timer = setTimeout(done, Math.max(0, Math.floor(ms)));
    }),
    now: () => Number(process.hrtime.bigint()) / 1e6,
    run: (command, capture) => {
      keys(false);
      const r = require("child_process").spawnSync(command, { shell: true, stdio: ["inherit", capture ? "pipe" : "inherit", "inherit"], encoding: "utf8", maxBuffer: 1 << 30 });
      return { code: r.status === null ? (r.error ? 127 : 128 + (require("os").constants.signals[r.signal] || 0)) : r.status, output: capture ? r.stdout || "" : "" };
    },
    // (what a kept command prints: its output and its errors, as one)
    runKept: (command) => {
      keys(false);
      const r = require("child_process").spawnSync("( " + command + " ) 2>&1", { shell: true, stdio: ["inherit", "pipe", "inherit"], encoding: "utf8", maxBuffer: 1 << 30 });
      return { code: r.status === null ? 127 : r.status, output: r.stdout || "" };
    },
    files: {
      read: (p) => { try { return fs.readFileSync(p, "utf8"); } catch (e) { code(e); } },
      write: (p, t) => { try { fs.writeFileSync(p, t); } catch (e) { code(e); } },
      append: (p, t) => { try { fs.appendFileSync(p, t); } catch (e) { code(e); } },
      exists: (p) => fs.existsSync(p),
      remove: (p) => { try { if (fs.statSync(p).isDirectory()) throw { code: "EISDIR" }; fs.unlinkSync(p); } catch (e) { code(e); } },
    },
  };
  return corfliRun(fs.readFileSync(wasmPath), host).then((status) => { keys(false); process.exitCode = status; });
}

if (typeof module !== "undefined" && module.exports) module.exports = { corfliRun, corfliMemoryFiles, corfliNode, corfliKeyName, corfliCanvas, corfliPlay };

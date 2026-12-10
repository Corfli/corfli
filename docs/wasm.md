# WebAssembly

`corfli build --wasm` builds a program for the web: a WebAssembly module
that runs in a browser, or with Node. It's the same language and the same
checks; only the last step differs.

```text
$ corfli build --wasm
  compiling shop (release, wasm)
   -> out/shop.wasm  1771 bytes, with its .js
$ node out/shop.js
```

Two files come out: `shop.wasm`, the program, and `shop.js`, the small
runtime that runs it. `corfli run --wasm` builds and runs it with Node in
one go. `-wasm` and `-t wasm` mean the same as `--wasm`.

The [sandbox](/sandbox/) on this site is this target at work: the compiler
itself runs in the page, and builds and runs what you type.

## In a web page

Load the `.js`, then hand `corfliRun` the program's bytes and say where
its output goes and its input comes from:

```text
<script src="shop.js"></script>
<script>
  fetch("shop.wasm").then(r => r.arrayBuffer()).then(bytes => {
    corfliRun(bytes, {
      args: [],
      write: (fd, text) => { document.body.append(text) },   // fd 1: output, 2: errors
      readLine: () => prompt("input"),                       // null: the end of the input
      readKey: () => null,                                   // a key's name, as key() gives it
      idle: (ms) => new Promise(done => setTimeout(done, ms || 0)),
      now: () => performance.now(),
      files: corfliMemoryFiles(),                            // files kept in memory
    }).then(code => console.log("exit code", code))
  })
</script>
```

`corfliRun` gives a promise of the program's exit code. A program that
computes for a long time without waiting holds up the page while it does,
so it's best run in a Web Worker (the sandbox does that).

`readLine` and `readKey` can also give back `undefined` for "nothing yet":
the program then waits (other tasks go on) until `idle` returns, and asks
again. That's how the sandbox lets you type while a program runs.

## What works

The whole language: numbers, strings, lists, structs, enums, optionals,
`switch`, functions with `mut` parameters, `try`, `error()` and `fail`,
tasks (`async fn`, `await`, `wait`, `.done`), threads, `print`, `input`
and `input.secret`, `key()`, the screen functions (`clear`, `cursor`,
`color`), `args`, files, `random` and `seed` (the same numbers for the
same seed as on Linux and Windows), `clock`, and the modules written in
plain Corfli: `table`, `text`, `csv`, `config`, `numbers`, `stats`. With
Node, `term.run` runs commands too. `corfli build -d --wasm` is a debug
build: it stops when a number doesn't fit its type.

```corfli
if os == "web" {
    print("built for the web")
} else {
    print("built for {os}")
}
```

```output
built for linux
```

(`os` is `"web"` in a wasm build; the docs' examples are built for Linux.)

A program prints exactly what it prints on Linux and Windows: every test
program is run both ways and compared, tasks and their timing included.

## What's different

- **Threads** take turns on one core, like tasks. They share nothing, so
  the results are the same; nothing gets faster.
- **Files** are whatever the page gives the program: in the sandbox they
  live in memory. With Node they're real files.
- `sin`, `cos` and the other math functions use the browser's, so the last
  digit or two can differ from Linux and Windows.
- `x.address` is a made-up number (there are no addresses to show); a
  replaced variable still gets a different one.
- In a browser there are no commands to run: `term.run` stops the program
  with an error there.

## Not in this target

`unsafe` calls to the operating system (`sys`, `win`, `memory`): a browser
has no system calls. So the modules built on them, `gui`, `sockets`,
`http` and `protocols`, are for Linux and Windows. (`corgame` has a
web side of its own, so games do run.) Using one in a wasm
build is a compile error that says so.

## Drawing in the page

A program that draws with the [`corgame`](games) module builds into a
page of its own: `corfli build --wasm` writes `name.html` too, with the
program and the runtime inside it, to open in a browser or put on a site.

In a page of your own, `corfliPlay(bytes, canvas)` runs such a program on
a `<canvas>`. Other things a page can do are reached with
`unsafe web("name", ...)` (see [Talking to the system](system)): give
`corfliRun` a `web(name, values)` function in its host.

## How pausing works

WebAssembly can't stop a function in the middle and go on later, and
`wait`, `await`, `input` and `key()` all need that. So the compiler turns
every function that can reach one of them into a state machine: at a
pause it hands its variables to the runtime and returns, and when its
turn comes again it takes them back and jumps to where it was. Functions
that can't pause are left as they are, so a loop of plain arithmetic runs
at full speed.

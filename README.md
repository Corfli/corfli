# Corfli

[![CI](https://github.com/Corfli/corfli/actions/workflows/ci.yml/badge.svg)](https://github.com/Corfli/corfli/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Corfli is a small compiled programming language. It reads easily, and it
builds native programs that need nothing else to run. The compiler writes
the machine code and the executable itself: no C compiler, no assembler,
no linker. And it's written in Corfli.

```corfli
fn grade(int score) -> string {
    switch score {
        case 90 to 100: return "A"
        case 80 to 89: return "B"
        case 70 to 79: return "C"
        default: return "keep going"
    }
}

print("noa: {grade(93)}")
print("dan: {grade(78)}")
print("tal: {grade(51)}")
```

```
$ corfli run grades.cfl
noa: A
dan: C
tal: keep going
```

## Small and fast

There's no C library inside, so programs stay small:

| hello world | Corfli | C (gcc -O2) |
|---|---|---|
| Linux | 299 bytes | 15,960 bytes |
| Windows | 1,024 bytes | 39,936 bytes |

Release builds go through an optimizing backend (SSA, inlining, loop
invariant motion, register allocation) and run at about the speed of
`gcc -O2` on the programs in [`bench/`](bench).

## What it has

- **One tool**, cargo-style: `corfli new`, `run`, `build`, `check`, `test`,
  `fmt`, `fix`. Release is the default; `-d` is a debug build.
- **Many targets from one machine:** Linux and Windows (64- and 32-bit),
  Windows on ARM, ARM Linux (Raspberry Pi), retro handhelds, and the web
  (`--wasm`).
- **Safe without fuss:** checked list indexes, no null (optionals `T?`
  instead), overflow checks in debug builds, `x.destroy()` wipes a value from
  memory.
- **The language:** structs and methods, enums that carry values, maps,
  Python-style lists (`xs[-1]`, `xs[1:3]`, `x in xs`), several return
  values, `switch` on anything, `try`, string `{interpolation}`.
- **Tasks and threads:** `async fn` / `await` on its own scheduler, and
  `thread f()` on other cores.
- **Modules** (`corfli add <name>`): `gui` (windows with buttons, X11 and
  Win32), `corgame` (2D games, also in the browser), `http` (with its own
  TLS), `sockets`, `protocols`, `hash`, `regex`, `csv`, `table` and more.
- **Games:** [`examples/games`](examples/games) has pong, breakout, snake,
  a lander and others, all in Corfli.

## Get it

Download `corfli` (Linux) or `corfli.exe` (Windows) from
[Releases](https://github.com/Corfli/corfli/releases), put it on your PATH,
then:

```
corfli new hello
cd hello
corfli run
```

Docs: start with [docs/start.md](docs/start.md). [docs/status.md](docs/status.md)
lists everything that works. The website is
[corfli.nitaimaarek.com](https://corfli.nitaimaarek.com), with an in-browser
sandbox.

## Building from source

The compiler lives in [`compiler/`](compiler) and is written in Corfli, so it
needs a working `corfli` to start from (the seed). The bootstrap script
takes the newest release as the seed, builds the compiler three times, and
checks that it rebuilds itself byte for byte:

```
sh tools/bootstrap.sh            # -> target/corfli and target/corfli.exe
python3 tests/run.py target/corfli
```

[`src/`](src) is the original compiler in Rust (zero dependencies), kept
for reference. The Corfli compiler started as a port of it and has moved
past it, so it can no longer build today's `compiler/`.

## License

[MIT](LICENSE)

See also [Ktavli](https://github.com/Corfli/ktavli), a fork of Corfli that
you write in Hebrew.

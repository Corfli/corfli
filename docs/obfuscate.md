# Obfuscation

`corfli build -b` leaves the built program encrypted on disk. The file carries
a small unpacking stub as its entry point; when the program runs, the stub
decrypts the code and data in memory and runs them. A disassembler pointed at
the file finds noise, and `strings` doesn't find the strings — the `Correct!`
and `Wrong!` of a crackme, a password, a message.

It works with `build` and `run`, for Linux and Windows:

```sh
$ corfli build -b game.cfl        # obfuscate, at the default strength (3)
$ corfli build -b10 game.cfl      # the strongest
$ corfli run -b4 game.cfl         # build obfuscated, then run it
$ corfli build -w -b7 game.cfl    # a Windows .exe, obfuscated
```

It's meant for crackmes and other programs you hand out for people to take
apart. The levels run from fast and light to slow and stubborn.

## The levels

| `-b` | What it does |
|---|---|
| 1 | The read-only data (every string) is encrypted; the code is left alone, so there's no real speed cost. |
| 2 | The code is encrypted too. |
| 3 | A stronger cipher, plus filler so there's no quiet padding to pick out. |
| 4 | Anti-debug. Run it under a debugger (or `strace`, or anything using `ptrace`) and it quits. |
| 5 | A second cipher layer, and the program checks itself: change one byte of it and it quits. |
| 6 | The key isn't in the file (below). |
| 7 | A third cipher layer, a heavier key-rebuild, and the unpacking stub itself is harder to read. |
| 8 | Control-flow flattening: the linear decrypt sequence becomes a dispatcher loop so there's no readable call graph. |
| 9 | Virtualization: the XTEA routine is replaced by a tiny bytecode VM (8 opcodes) that interprets XTEA instead of running it natively. |
| 10 | Polymorphic stub: instruction templates chosen by a build seed, a second opaque predicate, and interleaved decoy/param bytes. |

Each level includes the ones below it. Higher ones make a bigger file and a
slightly slower start — levels 6 and 7 do some busy-work while they rebuild the
key — but the program's own speed, once it's up, is the same.

## Techniques, level by level

The exact techniques each level adds, cumulative — handy when a crackme site
asks you to label what it uses:

- **1** — strings and read-only data encrypted with XTEA (CTR mode); the
  entry-point stub decrypts them in memory at startup (runtime decrypt).
- **2** — the code is encrypted too, and decrypted in place before it runs
  (self-modifying code).
- **3** — full-strength cipher (full XTEA rounds); junk filler bytes, so
  there's no plain padding to carve out (anti-disassembly).
- **4** — anti-debug: on Linux the stub reads `TracerPid` from
  `/proc/self/status` (so a debugger, `strace`, or anything on `ptrace` is
  seen); on Windows it reads the PEB's `BeingDebugged`. Caught → it quits.
- **5** — a second, additive cipher layer; an FNV checksum the program runs
  over itself (anti-tamper / integrity) — one changed byte and it quits.
- **6** — the key isn't in the file: it's rebuilt at startup from that
  checksum, an anti-debug reading, and a slow key-stretch, guarded by an rdtsc
  single-step tripwire (timing anti-debug). Tamper or a debugger → wrong key →
  the code decrypts to garbage.
- **7** — a third cipher layer (each byte is also bit-rotated by an amount
  taken from the keystream, so the transform isn't a plain xor), a heavier
  key-stretch (slower to brute-force the derivation), a decoy key block that
  nothing reads (misdirection), and opaque predicates in the stub: a branch
  into junk that is never taken but that a disassembler can't prove is dead, so
  the unpacker reads as more code than it runs (anti-disassembly).
- **8** — control-flow flattening: the linear decrypt–decrypt–jump sequence is
  replaced by a state-machine dispatcher loop, so there's no readable call graph
  and no obvious decrypt-then-jump skeleton.
- **9** — virtualization: the native XTEA subroutine is replaced by a tiny
  custom bytecode VM (8 opcodes: ADD, XOR, SHL, SHR, LKEY, MOV, ADDI, LOOP/RET)
  that interprets the XTEA algorithm. A static analysis tool or disassembler sees
  a VM interpreter loop, not XTEA instructions — the algorithm is hidden inside
  the bytecode.
- **10** — polymorphic stub: at pack time, instruction templates are chosen by a
  per-build seed, a second opaque predicate uses the algebraic fact that
  x²+x is always even (so the dead branch can't be statically removed), and the
  decoy parameter bytes are interleaved with real parameter bytes at a fixed
  stride to blur the boundary between junk and live data.

In the labels a crackme site tends to use, a `-b10` build adds to `-b7`:
**control-flow flattening**, **virtual machine / p-code** (custom bytecode VM),
and **polymorphic code** (per-build template selection). A `-b7` build is:
**XTEA (TEA/XTEA) encryption** of data and code with a **multi-layer cipher**
(xor + add + keystream rotate), **self-modifying / runtime decrypt**,
**anti-debug** (ptrace / PEB-BeingDebugged / rdtsc timing), **anti-tamper /
integrity** (a self-checksum), **key derivation / key-stretch** (the key isn't
stored), a **custom hash** (FNV), **opaque predicates** and **junk / garbage
bytes** (including a decoy key block). It's a custom packer — not any named one
(UPX, VMProtect, and the like).

## Levels 6 and 7 (key derivation)

At level 6 the decryption key isn't stored anywhere. The stub rebuilds it at
startup from a checksum of the whole binary, a reading that comes out zero only
when no debugger is watching, and a slow key-stretch that mixes the two.

Change any byte of the program and the checksum is off. Attach a debugger and
the reading is off. Either way the rebuilt key is wrong, so the code decrypts to
garbage and the program crashes before it runs anything. There's no check sitting
in a branch to patch out and no key in the file to read; the only way through is
to work out the whole derivation and run it yourself.

Level 7 keeps all of that and makes the cipher and the stub harder still: a
third transform rotates each byte's bits by an amount pulled from the
keystream, the key-rebuild runs four times as long, a decoy key block sits in
the file for nothing (so the real derivation isn't the only thing that looks
like a key), and the stub holds a branch into junk that never runs but that a
disassembler reads as live — so working out "the whole derivation" means first
telling the real unpacker from the chaff.

## What it does and doesn't do

Obfuscation makes reverse-engineering expensive, not impossible — nothing makes
it impossible. Someone patient with a debugger can still crack a level-7 binary;
that's the point of a crackme. What the levels take away are the cheap wins:
reading the strings, grepping the file, breakpointing, flipping a byte.

A `-b` build is not a way past antivirus. It looks like what it is, a packed
executable, and writable self-decrypting code is exactly what a scanner flags.
For anything that should look ordinary, build without `-b`.

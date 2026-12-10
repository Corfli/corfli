# The corfli tool

One program does everything: it checks your code, writes the machine code
and puts the executable together. There is no separate assembler or linker,
and nothing else to install.

```text
Usage: corfli <command> [options] [file]

Commands:
  new <name>    Create a new project
  build         Build the program
  run           Build and run the program
  check         Check for errors without building
  test          Build and run the programs in tests/
  fmt           Lay out the code the standard way
  fix           Repair corfli.toml, or make one
  clean         Remove the out folder

Options:
  -d, --debug       Debug build
  -t, --target <for>  What to build for: windows, linux, arm, handheld, web,
                    windows32, linux32, arm32, handheld32 (the default: this computer)
  -w, --windows     Build a Windows .exe
  -l, --linux       Build a Linux executable
      --wasm        Build a WebAssembly module (runs in browsers and Node)
  -o, --out <path>  Output file
  -b[N], --obfuscate[=N]  Obfuscate the build (N = 1..7, default 3)
      --check       fmt, fix: say what would change, change nothing
  -h, --help        Print help
  -V, --version     Print version
```

That's what `corfli` on its own prints. `corfli --help` prints the long
version: every option, including `--no-opt` (a
release build without the optimizer) and `--` (for `corfli run -- a b`,
which hands `a b` to the program), plus `CORFLI_DUMP=1`, which prints the
optimized code of each function, and a few examples.

`-b` leaves the built program [encrypted on disk](obfuscate), for crackmes
and the like.

## Projects

A project is a folder with a `corfli.toml` and a `src/main.cfl`:

```text
[project]
name = "hello"
version = "0.1.0"
```

Run `corfli` anywhere inside the folder. It looks for `corfli.toml` in the
current folder and the folders above it. The program starts at
`src/main.cfl`; other files come in with [include](files).

| key | |
|---|---|
| `name` | the program's name: letters, digits, `-` and `_` |
| `version` | like `1.2.3` |
| `main` | the file the program starts in, if it isn't `src/main.cfl`: `main = "game.cfl"` |

Builds go to `out/`:

| command | output |
|---|---|
| `corfli build` | `out/hello` |
| `corfli build -d` | `out/debug/hello` |
| `corfli build -w` | `out/hello.exe` |

`corfli build file.cfl` builds a single file instead, into `out/` next to it.

## Release and debug

`corfli build` makes a release build. Add `-d` for a debug build.

| | release | debug (`-d`) |
|---|---|---|
| optimizer | on | off, so it builds faster |
| number overflow | wraps around | stops with file and line |
| dividing by zero | stops with file and line | stops with file and line |
| a conversion that doesn't fit | stops with file and line | stops with file and line |

See [Errors](errors) for what these messages look like.

## Checking memory

`CORFLI_CHECK_MEMORY=1 corfli build` makes a program that checks the
compiler's own memory handling as it runs: memory it frees is filled with
`^` bytes and never handed out again, and freeing a block twice or growing
a freed one stops the program with an error. A program built this way is
slower and uses more memory; it is for testing the compiler (if one stops,
or prints `^^^`, that is a bug in corfli: please report it). WebAssembly
builds ignore it.

## Big projects

A release build uses every core: files are read and parsed together, and
each function is lowered, optimized and given its registers on whichever
core is free (a function waits only for the ones it calls, since their
code may be copied into it). The program comes out the same, byte for
byte, whatever the number of threads. `-j 4` (or `CORFLI_JOBS=4`) sets
how many; `CORFLI_TIME=1` prints how long each stage took:

```sh
$ CORFLI_TIME=1 corfli build
  compiling big (release)
      92.8 ms  read and parse
     167.7 ms  check
      16.2 ms  flow
     133.6 ms  lower
     391.1 ms  optimize
     277.9 ms  narrow, registers
     227.7 ms  emit
   -> out/big  6946211 bytes  (1.33s)
```

That's a project of 100,000 lines in 201 files on an 8-core i7: 4.2
seconds on one thread, 1.3 on all 16. Checking and emitting still run on
one.

## Windows programs

`corfli` builds programs for the system it runs on: on Windows, `corfli
build` makes a `.exe`, and `-l` makes a Linux program instead. On Linux,
`-w` builds a Windows `.exe`. Nothing extra is needed either way: the
compiler writes both file formats itself. A Windows program named with
`-o` and no extension gets `.exe` added.

```sh
$ corfli build -w
  compiling hello (release, windows)
   -> out/hello.exe  1024 bytes  (0.00s)
```

Copy `out/hello.exe` to a 64-bit Windows PC and run it from a terminal. It
uses only `kernel32.dll`, which every Windows has.

`corfli run -w` doesn't work on Linux, since a Windows program can't run
there (nor `corfli run -l` on Windows).

`-t windows-arm` builds the same `.exe` for Windows on ARM (Snapdragon
laptops, the Surface Pro X...): an ARM64 program, which runs there at full
speed instead of through Windows' x86 emulation. It prints exactly what
the x86-64 `.exe` prints, and the modules (sockets, http, gui, corgame...)
work the same.

A third kind of program is for the web: `corfli build --wasm` makes a
WebAssembly module that runs in a browser or with Node. See
[WebAssembly](wasm).

## 32-bit x86 programs

`corfli` also builds programs for 32-bit x86 (i386), for old PCs and
32-bit systems:

```text
-t linux32     a 32-bit Linux program
-t windows32   a 32-bit Windows .exe
-t x86         32-bit, for the system corfli runs on
```

```sh
$ corfli build -t linux32
  compiling hello (release, linux32)
   -> out/hello  526 bytes  (0.00s)
```

The program means the same as the 64-bit one. Values keep their sizes: an
`int.long` is still 64 bits, and so are pointers inside the program (the
top half is 0). So a program prints exactly what its 64-bit build prints.

It runs about 2 to 3 times slower than the x86-64 build (from about as fast on
some loops to 5 times slower on 64-bit multiplies). A 32-bit CPU has 8
registers of 32 bits, not 16 of 64, so the program's registers live in
memory (the compiler keeps the values a loop uses in real registers where
it can), each 64-bit add or compare is two or more instructions, and
64-bit multiplies and divides are small routines.

The address space is only 4 GB, so stacks are smaller: a task's stack is
256 KB (1 MB on x86-64) and a thread's 2 MB (8 MB on x86-64).

The program needs a CPU with SSE2 and SSE3 (for `fisttp`, which turns a
`double` into an `int`): Intel from the 2004 Pentium 4 on, AMD from the
2005 Athlon 64 on. Loops the optimizer turns into SIMD code may also use
SSE4.1.

`-b` doesn't work with the 32-bit target. `unsafe sys` still takes the
x86-64 call numbers (see [Talking to the system](system)).

## ARM programs

`corfli` builds Linux programs for ARM too: phones, the Raspberry Pi, the
Jetson boards, and retro handhelds:

```text
-t arm         a 64-bit ARM (AArch64) Linux program (also arm64, aarch64)
-t arm32       a 32-bit ARM (ARMv7, hard float) Linux program (also armv7, armhf)
-t handheld    a retro handheld's app folder (ARM64; also muos, knulli, rocknix)
-t handheld32  the same for 32-bit ARM handhelds (Miyoo Mini; also miyoo, onion)
```

They print exactly what the x86-64 build prints: the same numbers, the
same errors, the same messages. That includes doubles: printing and
reading them, `%`, `sin` `cos` `tan` `atan` `log` `exp` `pow`. Those are
worked out from exact 80-bit steps (on x86 the x87's, on ARM the same
steps in software), so their every bit is the same on every target and
every CPU, Intel or AMD; `sin` `cos` `tan` of huge numbers too (the
argument is reduced with 2/π to 1200 bits).

### Retro handhelds

Handhelds like the Anbernic RG35XX and RG40XX, the TrimUI Brick and Smart
Pro run Linux on ARM64 (muOS, Knulli, ROCKNIX). `-t handheld` builds the
program into a folder with what their menus start it with:

```sh
$ corfli build -t handheld
  compiling dodge (release, handheld)
   -> out/handheld/dodge/  (the app folder; dodge 93688 bytes)  (0.06s)
```

- muOS: copy the folder into `MUOS/application/` on the SD card
  (`mux_launch.sh` starts it).
- Knulli, ROCKNIX, Batocera: copy the folder into `roms/ports/`, and
  `launch.sh` next to it as `dodge.sh`.
- Onion (Miyoo Mini, `-t handheld32`): copy the folder into `App/`
  (`config.json`).

A [corgame](games) game draws straight to the screen there (the Linux
framebuffer, `/dev/fb0`: there's no window system), as big as fits, and
reads the buttons as keys: the D-pad and the stick are `"up"` `"down"`
`"left"` `"right"`, the face buttons `"a"` `"b"` `"x"` `"y"` (A is the
right one), and `"l"` `"r"` `"select"` `"start"` `"menu"`. A is also
`"space"`, Start `"enter"` and Menu `"escape"`, so a game made for a
keyboard plays as it is. Any Linux PC without X does the same (from a
text console).

On a Jetson Orin, the benchmarks in bench/ built with `-t arm` run as
fast as `gcc -O2` on the same CPU taken together: from 5 times faster
(sorting) to 1.8 times slower (tight integer loops). A 32-bit ARM program
keeps the program's 64-bit registers in memory, like the 32-bit
x86 target, so it's slower; its stacks are small the same way. `-b` and
`-w` don't go with the ARM targets. `unsafe sys` takes the x86-64 call
numbers there too.

## Tests

`corfli test` builds and runs every program in the project's `tests/`
folder. A test passes when it ends without an error; `assert` (see
[Errors](errors#checking-with-assert)) is how a test checks things. If a
file `NAME.out` sits next to `NAME.cfl`, the test also has to print
exactly that, and `NAME.in` is fed to it as input.

```text
$ corfli test
  testing 3 programs in tests
    ok      lists
    FAILED  math
            it ended with code 1
            error: assertion failed: total is 6
              --> math.cfl:4:1
    ok      strings
  failed 1 of 3 (0.04s)
```

`corfli test some/folder` tests the programs in another folder, and
`corfli test file.cfl` runs just one.

## Formatting

`corfli fmt` lays out every `.cfl` file in the project the same way:

- 4 spaces for each level inside `{ }`, `( )` and `[ ]`
- `case` and `default` one level inside a `switch`, their code one more
- one extra level for a line that goes on from the line above, like
  the `b` after `a +`
- no spaces at the ends of lines, never two blank lines in a row, and
  no blank line just inside a `{` or just before a `}`

```text
$ corfli fmt
  formatted src/main.cfl
  formatted 1 of 3 files
```

Before:

```text
fn total(int[] xs) -> int {
  sum := 0
	for x in xs {
sum += x
      }


  return sum
}
print(total([1, 2, 3]))
```

After:

```corfli
fn total(int[] xs) -> int {
    sum := 0
    for x in xs {
        sum += x
    }

    return sum
}
print(total([1, 2, 3]))
```

```output
6
```

It only changes the space at the start and end of lines and the blank
lines between them. Everything else stays as you wrote it, including the
inside of `/* */` comments. After formatting, `corfli fmt` reads the result
again and writes it only if the code is exactly the same as before. A file
with errors in it, like a string that's never closed, is skipped.

`corfli fmt file.cfl` formats one file, and `corfli fmt some/folder` the
`.cfl` files in a folder and the folders inside it. `out/` and folders
whose names start with `.` are left out.

`corfli fmt --check` changes nothing. It lists the files that would
change and exits with 1 if there are any, which is handy before a commit.

## Fixing corfli.toml

`corfli fix` repairs `corfli.toml`, or writes one if there isn't one yet.
It changes nothing else.

```text
$ corfli fix
  fixed corfli.toml
      wrote `name =` for `name:`
      put version's value in double quotes
      name = "my-game"  (a name has letters, digits, - and _; it was "my game")
      version = "1.2.0"  (it was "1.2")
```

It puts in a `[project]` table if there's none and moves the keys there.
It also does these:

- quotes values that should have them, and writes `name = ...` for
  `name: ...`
- keeps the first of two keys with the same name
- fills in a missing name (from the folder's name) and version
  (`0.1.0`)
- turns a line that isn't TOML into a comment

Comments, other tables and keys it doesn't know stay as they are.

It also reads the `include`s to find the file the program starts in, the
one no other file includes. If there's no `src/main.cfl`, that file
becomes `main`:

```text
$ ls
game.cfl  lib
$ corfli fix
  wrote corfli.toml
      name = "tool"  (the folder's name)
      version = "0.1.0"  (every project starts there)
      main = "game.cfl"  (there's no src/main.cfl; this is the file the program starts in: no other file includes it)
$ corfli run
```

If several files could be the start, it lists them and leaves the choice to
you. An `include` of a file that isn't there is reported too.

Without a `corfli.toml` in this folder or the ones above, `corfli fix`
makes one in the current folder, but only if there's Corfli code in it
or in its `src/`. `corfli fix --check` only says what it would change, and
exits with 1 if anything would.

## Neovim

`editors/nvim` in the source is a plugin for Neovim (0.11 or later). It
gives colors and indenting the way `corfli fmt` lays code out. Saving
formats the file and checks it, and errors show where they are. It also
adds `:CorfliRun`, `:CorfliTest`, `:CorfliBuild`, `:CorfliCheck`,
`:CorfliFmt` and `:CorfliFix`. To install it:

```sh
sh editors/nvim/install.sh
```

`:help corfli` in Neovim tells the rest.

## Exit codes

`corfli build` and `corfli check` exit with 1 when the code has errors,
`corfli test` when a test fails, `corfli fmt --check` when a file needs
formatting, and `corfli fix --check` when `corfli.toml` needs fixing.
`corfli run` exits with whatever code the program ends with.

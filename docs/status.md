# Status

Corfli {{version}} handles small programs well; a lot is still to come.

## Works now

- Whole numbers of every size, `double`, `bool`, `char`, strings with
  methods, lists, maps, structs with methods, enums, and values that may
  be missing (`int?`)
- Enums whose values carry things (`Circle(double)`, `Add(Expr, Expr)`),
  told apart with `switch`; maps (`int[string]`); functions that give
  back several values (`return a, b`)
- Lists the Python way too: `xs[-1]`, `xs[1:3]`, `x in xs`, `xs + ys`,
  `xs.sum()`, and `[x * 2 for x in xs if x > 0]`
- `try` to go on after an error, `error()` for what it said, and `fail`
  for errors of your own
- Variables, constants, replacing with `:=`, `.address` and `.destroy()`
- `if`, `while`, `for` and `switch`
- Functions with default values, named values and `mut` parameters
- Several files with `include`, `glob` and `priv`
- Modules: `corfli add table` copies ready-made code into the project, to
  use and change (`include modules/table`), and `corfli search` finds them
- Windows with buttons, sliders and more (the `gui` module), drawn the same
  on Windows and Linux
- Games: the `corgame` module draws pixel by pixel in a window on Linux
  and Windows, and the same game runs in a browser
  ([some do here](/games/))
- Networking, in three modules: `http` (http and https with certificates
  checked, a web server), `sockets` (TCP, UDP, DNS, SOCKS and HTTP proxies)
  and `protocols` (WebSocket, mail, NTP, WHOIS, FTP)
- `os`, and `unsafe` calls to the system (`sys`, `win`) for modules that
  need them
- `print`, `input`, `input.secret`, `key` and `exit`; `clear`, `cursor`,
  `color` and `hide_cursor` for drawing in the terminal
- Reading, writing, appending and deleting files
- Running commands with `term.run(cmd)`, and terminals of their own that
  keep what their commands print (`t := term`)
- Random numbers: `random(a, b)`, `random()`, `seed(n)`, `xs.shuffle()`
- Tasks with `async fn` and `await`, `wait` down to fractions of a
  millisecond, `clock`, and `timer` for timing code
- Threads: `thread f(...)` runs a function on another core, `await` gets
  its result; lists of threads and `cores()` to use every core
- Programs for Linux, and Windows programs built on Linux
- 32-bit x86 programs for Linux (`-t linux32`) and Windows (`-t windows32`, a PE32 .exe); on 32-bit Windows the sockets, gui and corgame modules don't work yet
- ARM Linux programs: 64-bit (`-t arm`) and 32-bit (`-t arm32`), printing exactly what the x86-64 build prints, and retro handhelds (`-t handheld`: an app folder; corgame draws to the framebuffer and reads the buttons)
- Programs for the web: `corfli build --wasm` makes a WebAssembly module
  that runs in a browser or with Node (the [sandbox](/sandbox/) runs on it)
- An optimizer for release builds, which builds big projects on every core
- `corfli fmt` to lay out the code the standard way, and `corfli fix` to
  repair `corfli.toml`
- `corfli build -b` to obfuscate the program on disk (levels 1-6, for crackmes)

`examples/snake.cfl` in the source is a whole game in about 480 lines:
a start screen with speed and walls to choose, steady steps however fast
you press keys, a snake that gets faster as it grows, a bonus that comes
and goes, pause, and a best score kept in a file. It uses structs with
methods, lists of them, enums, `switch`, `key`, `clock`, `random`,
colors, files and formats:

```sh
corfli run examples/snake.cfl
corfli run examples/snake.cfl -- 32 20    # a bigger board
```

Every change is tested against a set of programs on Linux, with the
optimizer and without it, and with thousands of random programs that both
have to agree on. The Windows builds of the same programs are run under
Wine. The same programs are also run as 32-bit x86, ARM64 and 32-bit ARM
programs (`CORFLI_X86=1`, `CORFLI_ARM64=1`, `CORFLI_ARM32=1`).

## Speed

`corfli build` optimizes: values live in registers, small functions are
copied into their callers, loops lose work that doesn't change between
rounds, a function that calls itself last turns into a loop, dividing by a
constant becomes a multiplication, and an `int` is only sign-extended where
something looks at its upper bits (a sum is extended once after its loop,
not every round) or where it could have wrapped (`n - 1` after
`if n < 2` can't). `corfli build -d` skips all of that to
build faster.

Run time compared with the same programs in C, built with gcc -O2 (MinGW
on Windows), on one core: Linux on an AMD EPYC 9654 (Zen 4), Windows on an
Intel i7-10700. Under 1× means Corfli is faster.

| program | Linux | Windows |
|---|---|---|
| sum of 1/i² for 100 million i | 0.62× | 0.99× |
| longest Collatz chain below 2 million | 0.96× | 0.93× |
| recursive fib(35) | 0.82× | 0.89× |
| gcd of every pair below 2000 | 0.96× | 0.92× |
| hashing 300 million numbers | 0.79× | 0.86× |
| a list of 10 million numbers, added up 20 times | 0.95× | 0.86× |
| counting primes by division | 0.85× | 0.78× |
| sorting 2 million numbers | 0.09× | 0.18× |
| building a string from 2 million pieces | 0.30× | 0.37× |
| 100,000 structs moving for 100 steps | 0.90× | 0.97× |
| sum of `i % 7`, 300 million steps | 0.89× | 0.69× |

Every program prints exactly what the C one prints. The sum of 1/i² is
done two terms at a time where the CPU's divider sets the pace (one
divide instruction for both, the terms still added in order, so the same
bits); on the i7-10700 the adds set the pace instead, and it runs the
plain loop. The programs are in `bench/` in the source. Each Corfli
program is 1.6 to 3.7 KB; each C one about 16 KB.

## Next

1. **Language:** functions as values, and `corfli lsp` for errors and
   types in the editor. The compiler itself rewritten in Corfli.
2. **Optimizer:** removing index checks that can't fail, and knowing
   number ranges to skip more work.
3. **Networking:** https servers, IPv6, and sockets that wake the
   scheduler instead of checking every millisecond.
4. **More targets:** ARM64 (phones, Raspberry Pi), and macOS.
5. **Lower level:** SIMD types, inline assembly, debug info and calling C
   libraries.
6. **Libraries:** packages listed in `corfli.toml` and imported by name,
   and 2D graphics in a window.

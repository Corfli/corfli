# Modules

A module is Corfli code for a common job, like printing a table or reading
a settings file. `corfli add` copies one into your project, and from then on
it's your code: read it, change it, keep only what you need.

```text
$ corfli add table
  added modules/table/  (table.cfl, example.cfl)
      use it: include modules/table
      try it: corfli run modules/table/example.cfl
```

Then, in any file of the project:

```corfli-part
include modules/table

t := Table(head = ["planet", "moons"])
t.add(["Earth", "1"])
t.add(["Jupiter", "95"])
t.print()
```

```text
planet   moons
-------  -----
Earth        1
Jupiter     95
```

`include modules/table` is short for `modules/table/table.cfl`. It's found
in the `modules/` folder next to the file, or in the nearest folder above
it that has one, so files in `src/` and in its folders use the same line.
A program only gets the functions it calls: an unused part of a module adds
nothing to the program.

## The modules

`corfli add` on its own lists them:

| module | for |
|---|---|
| `table` | text tables with lined-up columns |
| `text` | wrapping, padding, title case, counting, plurals |
| `regex` | patterns (regular expressions) in the usual syntax: find, replace, split, groups; never hangs, whatever the pattern |
| `numbers` | gcd, lcm, primes, factorials, Fibonacci, clamp |
| `stats` | totals, averages, median, standard deviation |
| `csv` | splitting and joining comma-separated lines, with quotes |
| `hash` | checksums (CRC-32), hashes (MD5, SHA-1, SHA-256, SHA-512), HMAC, PBKDF2, hex and base64, and encryption: AES (CTR, GCM) and ChaCha20-Poly1305 |
| `config` | `key = value` settings files: read, change, write back |
| `sockets` | TCP and UDP connections and servers, DNS, SOCKS and HTTP proxies ([Networking](network)) |
| `http` | web requests over http and https, a small web server ([Networking](network)) |
| `protocols` | WebSocket, mail (SMTP), time (NTP), WHOIS, FTP ([Networking](network)) |
| `corgame` | games: a window drawn pixel by pixel, keys, the mouse; also runs in a browser ([Games](games)) |
| `gui` | windows with buttons, text boxes, sliders, checkboxes and more, the same on Windows and Linux, Hebrew too ([its page](gui)) |
| `corinst` | installers: pack your files, and the program you build installs them, the classic setup wizard on Windows ([its page](corinst)) |

A module that uses another brings it along: `corfli add http` also adds
`sockets` and `hash`.

[Browse the modules](/modules/) to read each one's example and source
before adding it.

Each one has an `example.cfl` next to it that shows how to use it, and the
top of its main file lists what's in it.

## Changing a module

A module is plain code in your project, so change it like any other file:
a different border for `table`, `;` instead of `,` for `csv`, a function of
your own in `text`. Nothing updates it behind your back.

- `corfli add` won't add a module that's already there, so your changes
  stay. To start over from corfli's copy, delete the folder and add it
  again.
- `corfli remove table` deletes `modules/table/`, but only while it's still
  exactly as corfli added it. If you changed it, corfli leaves it alone.
- `corfli fix table` puts corfli's copy back: for when a change went wrong.
  The copy you had isn't lost; it's moved to `modules/table.old/`.
  `corfli fix --check table` only says whether yours differs.

## Finding modules

`corfli search` finds modules by name or by what they do. `corfli search
tab` lists `table`, `corfli search number` lists `numbers` and `stats`, and
`corfli search ""` lists every module. On its own, `corfli search` explains
how to use it.

## Your own modules

Any folder with a `.cfl` file of the same name is a module:
`corfli add ../shared/colors` copies `colors/` (with `colors.cfl`) into
`modules/`, and `include modules/colors` uses it. Inside a module, include
its other files the usual way (`include helpers.cfl`), and other modules
with `include modules/<name>`.

Functions are shared by every file of a program, so two modules (or a
module and your code) can't both have a function with the same name; the
error says where both are, and since the module is yours, rename one.

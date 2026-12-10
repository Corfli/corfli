# Installers

The `corinst` module makes a setup program for your program. You pack your
files once, build a small Corfli program around the pack, and the program
you build is the installer: it unpacks the files where they go, and it's
also the uninstaller it leaves behind.

On Windows it's the classic setup wizard: a welcome page, a license to
accept, the folder, the options, a progress bar, and a last page that can
start your program. It goes in for the person running it (no administrator
rights) or for everyone, and shows up in Settings > Apps with an uninstaller.
On Linux it asks the same questions in the terminal.

```text
$ corfli add corinst
```

## Making one

First pack your files. corinst comes with a packer ready to run:

```text
$ corfli run modules/corinst/pack.cfl -- -o hello.pak --version 1.0 out/hello.exe readme.txt
  packed 2 files (31 KB) into hello.pak (12 KB)
```

Each file goes in under its own name; a folder puts what's in it at the
top, and `inside=from` gives a file another name (`bin/hello.exe=out/hello.exe`).
`--icon hello.ico` gives the installer's window and pages your icon.

Then the setup program, `setup.cfl`:

```corfli-part
include modules/corinst

s := Installer(name = "Hello", program = "hello.exe")
s.files(embed_file("hello.pak"))
s.run()
```

```text
$ corfli build -w setup.cfl
   -> out/setup.exe
```

`embed_file` builds the pack into the program, so `setup.exe` is all there
is to hand out. `program` is the main program among the files: the Start
menu entry starts it, and the last page offers to. The version comes from
the pack unless you give one (`version = "1.0"`).

The pack is made small (programs come out at about a third of their size)
and kept as plain 7-bit text, which `embed_file` can carry.

## What it asks

`ask` says how much the installer asks:

| | |
|---|---|
| `Ask.wizard` | the classic pages, one after another (the default) |
| `Ask.confirm` | one question, "Install Hello?", then the progress and done |
| `Ask.nothing` | no questions: it installs straight away, saying only when it fails |

Which pages the wizard shows, and what they say:

| field | |
|---|---|
| `welcome` | the first page (`true`) |
| `license` | a license to accept before installing (`""`: no page); RTF works too |
| `choose_folder` | the folder page (`true`; an update goes where it was, without asking) |
| `options_page` | the options page, when there are options (`true`) |
| `ready_page` | the summary before installing (`true`) |
| `title` | the window's title (`"Hello Setup"`) |
| `welcome_text` | what the first page says, instead of the usual words |
| `finish_text` | what the last page adds |
| `branding` | the grey text at the bottom left (`"corinst"`; `""` for none) |
| `accent` | the color of the first and last pages' panel, `0xRRGGBB` |

```corfli-part
s := Installer(name = "Hello", program = "hello.exe", publisher = "Noa", url = "https://example.com")
s.files(embed_file("hello.pak"))
s.license = read_file("LICENSE")
s.accent = 0x1F7A4D
s.finish_text = "Hello starts from the Start menu."
s.run()
```

## Options

`s.offer(id, label, on)` puts a box on the options page. Three corinst does
itself:

| id | |
|---|---|
| `"start_menu"` | a Start menu entry for `program` (Linux: the applications menu) |
| `"desktop"` | a desktop shortcut |
| `"path"` | the install folder on the PATH, so it runs from any terminal |

```corfli-part
s.offer("desktop", on = false)
s.offer("path")
s.offer("samples", "Install the &sample projects", true)
```

The label can be left out for those three. In a label, `&` marks the key
that ticks the box (Alt and that letter); `&&` is an `&` itself. Without an
offered `"start_menu"`, the Start menu entry is made without asking (set
`s.start_menu = false` for none). An update starts with the boxes as they
were last time.

## Where it goes, and for whom

`folder` is where it goes. Left empty, that's
`%LOCALAPPDATA%\Programs\Hello` on Windows and `~/.local/share/hello` on
Linux; `%VARIABLES%` and `~` work in it. `scope` says who it's for:

| | |
|---|---|
| `Scope.user` | the person running it, no administrator rights needed (the default) |
| `Scope.machine` | everyone: Program Files or `/opt` |
| `Scope.choose` | a page asks which |

For everyone, the Windows installer asks Windows for administrator rights
(the usual prompt) and goes on as administrator; on Linux it needs `sudo`.

## Updates and removing it

A setup run where its program is installed already updates it: the same
folder, the options as they were, and the first page says what's
happening. A file that's running is moved aside and replaced.

The uninstaller (`uninstall.exe`, or `uninstall` on Linux) is a copy of the
setup in the install folder; Settings > Apps runs it. It takes off what the
install put down: the files, the shortcuts, the PATH entry, the entry in
Settings > Apps, and the folders that are empty then. Files the program
made later stay.

## The setup's command line

| | |
|---|---|
| `/S` | install (or remove) without asking anything |
| `/D=C:\Tools\Hello` | where it goes |
| `--all-users`, `--just-me` | for everyone, or the person running it |
| `--set path=off` | an option, on or off |
| `--path`, `--no-desktop` | the same, shorter |
| `--uninstall` | remove it |
| `--help` | what it takes |

Exit code 0: done, 1: it failed, 2: cancelled. `setup.exe /S` in a script
installs with the options as offered.

## Your own steps

`s.run()` does everything and ends the program. To do something of your
own in between, take the steps one by one:

```corfli-part
if s.start() {
    if s.install() {
        write_file(s.dir + "\\settings.txt", "theme = dark\n")
        s.added(s.dir + "\\settings.txt")
        s.finish()
    } else {
        s.failed()
    }
}
exit(s.code)
```

`start()` reads the arguments and asks everything; it gives `false` when
the person cancelled, or when this run is the uninstaller (`s.removing`),
which has removed it by then. `install()` puts the files in `s.dir`.
`added(path)` tells the uninstaller about a file your code made, and
`s.picked("samples")` says whether a box of yours was ticked. Arguments
corinst doesn't know are in `s.rest`.

## Packs on their own

A pack is also just a way to carry files:

```corfli-part
p := Pack()
p.add("notes.txt", "notes.txt")
p.add_folder("images", "pictures")
p.set("made", "today")
p.save("backup.pak")

err := unpack(read_file("backup.pak"), "restored")
k := pak_read(read_file("backup.pak"))
for f in k.files {
    print(f.name, f.size)
}
print(k.note("made"))
```

| | |
|---|---|
| `p.add(name, path)` | a file (or folder) from disk, as `name` inside |
| `p.add_folder(name, path)` | a folder and everything in it (`""`: at the top) |
| `p.add_text(name, text)`, `p.add_bytes(name, b)` | made by the program |
| `p.icon(path)` | the installer's icon (an `.ico`), not installed |
| `p.set(key, value)` | a note: `version`, `name` and `publisher` are read by installers |
| `p.save(path)`, `p.bytes()` | the pack (`false` and `p.error` when it fails) |
| `unpack(pak, folder)` | every file into a folder: `""`, or what went wrong |
| `pak_read(pak)` | the files (`k.files`, `k.data(f)`) and notes (`k.note(key)`) |

A damaged pack is caught: it has a CRC-32 check, and reading it gives an
error instead of wrong files.

## Good to know

- The installer's own `.exe` file has the plain program icon: Corfli
  programs don't carry icons yet. The window and its pages show the pack's.
- A Windows setup made with corinst is a windowed program, so it opens no
  console window. With `/S` its messages go to its output and its errors to
  its error output, which a script catches the usual way
  (`setup.exe /S > log.txt 2>&1`).
- corfli's own Windows installer is made with corinst: see
  `installer/setup.cfl` in corfli's source.

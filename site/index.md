# Corfli

Corfli is a small compiled language for Linux and Windows. It's easy to read
and builds native x86-64 programs that need nothing else to run.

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

```output
noa: A
dan: C
tal: keep going
```

## Small programs

Corfli writes the executable itself, with no C library inside, so programs
stay small.

| hello world | Corfli | C |
|---|---|---|
| Linux | 299 bytes | 15,960 bytes |
| Windows | 1,024 bytes | 39,936 bytes |

C was built with gcc -O2 on Linux and MinGW gcc -O2 -s for Windows.

## What it has

- **One tool.** `corfli new` makes a project, `corfli run` runs it, and `corfli build` makes the program. It runs on Linux and Windows and builds for either: `-w` makes a Windows `.exe`, `-l` a Linux program.
- **Text that can't overflow.** Strings know their own length, and `input` reads a line of any length and asks again when the answer is wrong.
- **Errors that point at the spot.** Mistakes are shown with the line and a marker under them. Dividing by zero or a number that doesn't fit stops the program with the file and line.
- **destroy.** `password.destroy()` wipes the value from memory and removes the name.

## Try it

```sh
$ curl -LO {{base}}/download/corfli-{{version}}-1-x86_64.pkg.tar.zst
$ sudo pacman -U corfli-{{version}}-1-x86_64.pkg.tar.zst
$ corfli new hello
$ cd hello
$ corfli run
```

For other Linux systems, see [Download](download). Then read
[Getting started](start).

Corfli is new, and version {{version}} covers the basics. [Status](status)
lists what works and what comes next.

# Reading and writing files

```corfli
write_file("notes.txt", "milk\neggs\n")
append_file("notes.txt", "bread\n")

for line in read_file("notes.txt").lines() {
    print("- {line}")
}
print(file_exists("notes.txt"))
delete_file("notes.txt")
print(file_exists("notes.txt"))
```

```output
- milk
- eggs
- bread
true
false
```

| | |
|---|---|
| `read_file(path)` | everything in the file, as a string |
| `write_file(path, text)` | makes the file (or empties it) and writes `text` |
| `append_file(path, text)` | adds `text` at the end, making the file if needed |
| `file_exists(path)` | `true` if there's a file or folder at `path` |
| `delete_file(path)` | deletes the file |

A path is relative to the folder the program runs in, and `/` works on
Windows too. Files are read and written as they are: what you write is
exactly what ends up in the file, so add `"\n"` for new lines.

## Bytes

`read_file` and `write_file` are for text. For files that aren't text
(pictures, programs), there are the same two for bytes, and two to get
between a string and its bytes:

```corfli
write_bytes("data.bin", [1, 2, 255, 0])
data := read_bytes("data.bin")
print(data, data.len)
delete_file("data.bin")

b := to_bytes("hé")
print(b, from_bytes(b))
```

```output
[1, 2, 255, 0] 4
[104, 195, 169] hé
```

| | |
|---|---|
| `read_bytes(path)` | the file's bytes, as a `byte[]` |
| `write_bytes(path, bytes)` | makes the file (or empties it) and writes them; `runnable = true` makes a file that can be run as a program (Linux) |
| `to_bytes(text)` | a string's bytes (UTF-8) |
| `from_bytes(bytes)` | the string the bytes spell |
| `env(name)` | an environment variable, like `env("HOME")` (`""` if there's none) |

These work in programs for Linux and Windows, not in ones built for the
web.

## A file built into the program

`embed_file("name")` reads a file while the program is being compiled and
puts its text inside the program: the file doesn't have to be there when
the program runs.

```corfli-part
const HELP := embed_file("help.txt")
print(HELP)
```

The name is written out (not worked out), and is looked for in the folder
the source file is in.

## When it doesn't work

If a file can't be read, written or deleted, the program stops with an
error that says why and points at the line:

```text
error: can't read the file: there's no such file
  --> main.cfl:3:9
```

The reasons are "there's no such file", "the folder it goes in doesn't
exist", "no permission" and "it's a folder". To check first, use
`file_exists`:

```corfli
if file_exists("settings.txt") {
    print(read_file("settings.txt"))
} else {
    print("no settings yet")
}
```

```output
no settings yet
```

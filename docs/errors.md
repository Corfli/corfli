# Errors

## While compiling

The compiler shows where each mistake is and what it expected:

```text
error: expected int, got string
 --> main.cfl:2:6
  |
2 | hp = "full"
  |      ^^^^^^ this is string

error: couldn't compile main (1 error)
```

When a name is almost right, it says so:

```text
error: `scroe` doesn't exist
 --> main.cfl:2:7
  |
2 | print(scroe)
  |       ^^^^^
   = did you mean `score`?
```

It keeps going after a mistake and reports as many as it can find at once.
`corfli check` shows them without building.

## While running

A few things stop a program with a message on stderr and exit code 1
(unless a [`try`](#catching-errors-with-try) is around them):

| message | when |
|---|---|
| `dividing by zero` | `/` or `%` by 0, in every build |
| `this value doesn't fit in byte (0 to 255)` | a conversion like `byte(x)` gets a value that's too big or too small |
| `this isn't a valid char` | char arithmetic goes past the last Unicode letter |
| `the result doesn't fit in int (...)` | a number overflows, in a debug build only |
| `out of memory` | the system has no memory left |
| `stack overflow: the program went too deep` | functions called inside each other too deep, most often one that calls itself and never stops |

Each message ends with the file, line and column:

```text
error: dividing by zero
  --> main.cfl:3:7
```

In a release build an overflowing number wraps around instead; see
[Operators](operators#when-a-number-doesnt-fit).

A stack overflow has no line to point at; it names the functions that
call themselves, since that's where to look:

```text
error: stack overflow: the program went too deep (`down` calls itself; does it stop?)
```

## Checking with assert

`assert(condition)` stops the program when the condition is false, and
says where. A message after it, with `{ }` values in it, says more:

```corfli-part
scores := [70, 90]
total := 0
for s in scores {
    total += s
}
assert(total == 170, "total is {total}")
assert(scores.len > 5, "only {scores.len} scores")
```

```text
error: assertion failed: only 2 scores
  --> main.cfl:7:1
```

`corfli test` runs programs full of these; see
[the corfli tool](tool#tests).

## Catching errors with try

`try` in front of an expression runs it, and if anything in it stops with
an error (also deep inside the functions it calls), the program goes on:
`try` gives back `none` instead of the value. The result is an
[optional](types#maybe-a-value), so `.or()`, `.value` and `== none` work on
it:

```corfli
fn half(int n) -> int {
    return 100 / n
}

scores := [70, 90]
a := try scores[5]
b := try half(0)
c := try half(4)
print(a, b, c, c.value + 1)
print((try int("12x")).or(-1), (try scores[1]).or(0))
```

```output
none none 25 26
-1 90
```

`error()` is what the last caught error said:

```corfli
text := try read_file("no-such-file.txt")
if text == none {
    print("couldn't read it: {error()}")
}
```

```output
couldn't read it: can't read the file: there's no such file
```

`try` covers everything after it on the line's expression: `try 10 / n`
tries the division. Put it in `( )` to use the result right away:
`(try int(s)).or(0)`.

Around something that gives nothing back, `try` gives `true` if it got to
its end and `false` if an error stopped it:

```corfli
names := ["noa"]
saved := try write_file("/no/such/folder/names.txt", names.join("\n"))
print(saved, error())
```

```output
false can't write the file: the folder it goes in doesn't exist
```

Good to know:

- Each task and each thread has its own tries: an error in one never lands
  in another's `try`.
- What the stopped code had made so far (strings, lists) isn't freed. Fine
  for errors that happen now and then; a loop that fails a million times
  would grow.
- A stack overflow isn't caught: the program still stops.

## Errors of your own with fail

`fail("message")` stops the program with your message, just like Corfli's
own errors do: with the place, exit code 1, and a `try` around it gets
`none` and the message in `error()`:

```corfli
fn price(string item) -> int {
    if item == "apple" {
        return 3
    }
    fail("no price for {item}")
}

print(price("apple"))
p := try price("melon")
print(p, error())
```

```output
3
none no price for melon
```

Without the `try`:

```text
error: no price for melon
  --> main.cfl:5:5
```


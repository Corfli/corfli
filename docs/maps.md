# Maps

A map keeps a value for each key: an age for each name, a count for each
word. Its type is the value's type with the key's type in brackets:
`int[string]` is "ints, by a string".

```corfli
int[string] ages := {"noa": 12, "dan": 15}
ages["tal"] = 9
ages["noa"] += 1

print(ages["noa"], ages.len)
print("tal" in ages, "eli" in ages)
print(ages)
```

```output
13 3
true false
{"noa": 13, "dan": 15, "tal": 9}
```

`{}` is an empty map (its type has to be said: `int[string] m := {}`),
and `m := {"a": 1}` works out the type from what's in it. Keys can be
whole numbers, chars, strings and enums; values can be anything a list
can hold.

## Reading

`m[key]` stops the program with an error when the key isn't there. To
find out first, or to use something else instead:

```corfli
int[string] stock := {"apple": 3}
print(stock.has("apple"), stock.has("kiwi"))
print(stock.get("kiwi", 0))

if "apple" in stock {
    print("apples:", stock["apple"])
}
```

```output
true false
0
apples: 3
```

Counting things is `get` with 0:

```corfli
int[string] count := {}
for word in "the cat and the hat and the bat".words() {
    count[word] = count.get(word, 0) + 1
}
print(count)
```

```output
{"the": 3, "cat": 1, "and": 2, "hat": 1, "bat": 1}
```

## Going through a map

A map remembers the order its keys were added in, and loops go in that
order:

```corfli
string[int] names := {1: "one", 2: "two", 3: "three"}
for n in names {
    print(n)
}
for n, name in names {
    print("{n} is {name}")
}
names.remove(2)
print(names.keys, names.values)
```

```output
1
2
3
1 is one
2 is two
3 is three
[1, 3] ["one", "three"]
```

| | |
|---|---|
| `m[key]` | the value for the key (an error if there's none) |
| `m[key] = value` | sets it, adding the key if it's new; `+=`, `++` and the rest work too |
| `key in m`, `m.has(key)` | `true` if the key is there |
| `m.get(key, other)` | the value, or `other` when the key isn't there |
| `m.len` | how many keys |
| `m.remove(key)` | takes the key and its value out |
| `m.clear()` | empties the map |
| `m.keys`, `m.values` | the keys and the values, as lists, in the order they were added |
| `m.find(key)` | where the key is in those lists (-1: nowhere) |

To change part of a value that is a struct or a list, go through
`values`: `i := m.find(key)`, then `m.values[i].name = "x"`.

Finding a key takes the same short time whether the map holds ten keys
or a million; removing one takes longer in a big map.

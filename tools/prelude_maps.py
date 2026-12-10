#!/usr/bin/env python3
# Writes the keyed map helpers (__map_find_s ... __map_eq_c) at the end of
# compiler/prelude/lists.cfl: the same code three times, for string keys
# (_s), whole numbers (_i) and chars/enums (_c), which differ only in how a
# key is hashed.   python3 tools/prelude_maps.py
#
# m.find(k) gives the key's place among the keys that are left (as m.keys
# and m.values show them), not where it is kept: removed keys stay kept
# until the table grows. __map_raw (above the generated part) turns such a
# place back into where it is kept, for `m.values[i] = ...`.
#
# A map is keys + values (in the order added), `gone`/`dead` for removed
# keys, and `slots`, an open table. For number and char keys slots[p] is a
# key's index + 1 (0: free). For string keys it holds pairs: slots[2p] =
# index + 1 and slots[2p + 1] = the low 31 bits of the key's hash, so a
# probe that lands on another key sees the wrong hash and moves on without
# comparing strings, and a table that grows is refilled from the old pairs
# without hashing any string again. (Pairs were tried for number keys too:
# slower, the table is twice the size and a number compares fast anyway.)
import os, re

HASH = {
    's': ['h = __hash(K)'],
    # (the high half is multiplied before it meets the low half: a plain
    # xor made keys like a << 32 | b collide whenever a ^ b was the same)
    'i': ['h = wrap_add(wrap_mul(int.long(K >> 1), 2), int.long(K & 1))',
          'h = ((h & 4294967295) ^ ((h >> 32) * 2654435761 & 4294967295)) * 165998001',
          'h = h ^ (h >> 29)'],
    'c': ['h = int.long(int(K))',
          'h = ((h ^ (h >> 32)) & 4294967295) * 165998001',
          'h = h ^ (h >> 29)'],
}

# ---- the plain table (number and char keys): slots[p] = index + 1 ----
P_VARS = '''
 int.long h := 0
 idx := -1
 n := 0
 at := 0
 s := 0
'''
P_FIND = '''
 idx = -1
 n = m.slots.len
 if n > 0 {
  @HASH(k)
  at = int(h & (n - 1))
  s = m.slots[at]
  while s != 0 {
   if s > 0 and m.keys[s - 1] == k {
    idx = s - 1
    break
   }
   at = (at + 1) & (n - 1)
   s = m.slots[at]
  }
 }
'''
P_INSERT = '''
  m.keys.add(k)
  m.values.add(V)
  if m.dead > 0 { m.gone.add(0) }
  if m.keys.len * 2 > n {
   if m.dead > 0 {
   j := 0
   for i in 0..m.keys.len {
    if m.gone[i] == 0 {
     if j != i {
      m.keys[j] = m.keys[i]
      m.values[j] = m.values[i]
     }
     j++
    }
   }
   while m.keys.len > j {
    m.keys.pop()
    m.values.pop()
   }
   m.gone.clear()
   m.dead = 0
  }
  n = 8
  while m.keys.len * 2 > n { n = n * 2 }
  m.slots = [0].repeat(n)
  for j, key in m.keys {
   @HASH(key)
   at = int(h & (n - 1))
   while m.slots[at] != 0 { at = (at + 1) & (n - 1) }
   m.slots[at] = j + 1
  }

  } else {
   m.slots[at] = m.keys.len
  }
'''
P_UNSLOT = '''
  i := at
  j := at
  while true {
   j = (j + 1) & (n - 1)
   s = m.slots[j]
   if s == 0 { break }
   @HASH(m.keys[s - 1])
   r := int(h & (n - 1))
   if (j > i and (r <= i or r > j)) or (j < i and r <= i and r > j) {
    m.slots[i] = s
    i = j
   }
  }
  m.slots[i] = 0
'''

# ---- the table with hashes (string keys): pairs ----
T_VARS = P_VARS + ''' t := 0
'''
# looks k up: idx = its index or -1, at = its slot (or the free one it
# would go in), t = its hash bits
T_FIND = '''
 idx = -1
 n = m.slots.len
 if n > 0 {
  @HASH(k)
  t = int(h & 2147483647)
  at = (t & ((n >> 1) - 1)) << 1
  s = m.slots[at]
  while s != 0 {
   if m.slots[at + 1] == t and m.keys[s - 1] == k {
    idx = s - 1
    break
   }
   at = (at + 2) & (n - 1)
   s = m.slots[at]
  }
 }
'''
# after FIND didn't find k: adds it with the value V
T_INSERT = '''
  m.keys.add(k)
  m.values.add(V)
  if m.dead > 0 { m.gone.add(0) }
  if m.keys.len * 4 > n {
   if n == 0 {
    @HASH(k)
    t = int(h & 2147483647)
   }
   moved := m.dead > 0
   re := [0].repeat(0)
   if moved {
    // the removed keys go: re[i] = key i's new index + 1
    re = [0].repeat(m.keys.len)
    j := 0
    for i in 0..m.keys.len {
     if m.gone[i] == 0 {
      if j != i {
       m.keys[j] = m.keys[i]
       m.values[j] = m.values[i]
      }
      j++
      re[i] = j
     }
    }
    while m.keys.len > j {
     m.keys.pop()
     m.values.pop()
    }
    m.gone.clear()
    m.dead = 0
   }
   // a bigger table, filled from the old pairs: no key is hashed again
   nn := 16
   while m.keys.len * 4 > nn { nn = nn * 2 }
   ns := [0].repeat(nn)
   i := 0
   while i < n {
    s = m.slots[i]
    if s != 0 {
     if moved { s = re[s - 1] }
     u := m.slots[i + 1]
     at = (u & ((nn >> 1) - 1)) << 1
     while ns[at] != 0 { at = (at + 2) & (nn - 1) }
     ns[at] = s
     ns[at + 1] = u
    }
    i += 2
   }
   at = (t & ((nn >> 1) - 1)) << 1
   while ns[at] != 0 { at = (at + 2) & (nn - 1) }
   ns[at] = m.keys.len
   ns[at + 1] = t
   m.slots = ns
  } else {
   m.slots[at] = m.keys.len
   m.slots[at + 1] = t
  }
'''
T_UNSLOT = '''
  i := at
  j := at
  while true {
   j = (j + 2) & (n - 1)
   s = m.slots[j]
   if s == 0 { break }
   r := (m.slots[j + 1] & ((n >> 1) - 1)) << 1
   if (j > i and (r <= i or r > j)) or (j < i and r <= i and r > j) {
    m.slots[i] = s
    m.slots[i + 1] = m.slots[j + 1]
    i = j
   }
  }
  m.slots[i] = 0
'''
LAYOUT = {'s': (T_VARS, T_FIND, T_INSERT, T_UNSLOT), 'i': (P_VARS, P_FIND, P_INSERT, P_UNSLOT), 'c': (P_VARS, P_FIND, P_INSERT, P_UNSLOT)}

TEMPLATE = '''
fn __map_find_X(int m, int k) {
@VARS
@FIND
 if idx > 0 and m.dead > 0 {
  // where it is among the keys that are left, as m.keys shows them
  at = 0
  for i in 0..idx {
   if m.gone[i] == 0 { at++ }
  }
  idx = at
 }
 return idx
}
fn __map_has_X(int m, int k) {
@VARS
@FIND
 return idx >= 0
}
fn __map_at_X(int m, int k) {
@VARS
@FIND
 if idx < 0 { fail("this map has no key {k}") }
 return m.values[idx]
}
fn __map_idx_X(int m, int k) {
@VARS
@FIND
 if idx < 0 { fail("this map has no key {k}") }
 return idx
}
fn __map_get_X(int m, int k, int d) {
@VARS
@FIND
 if idx < 0 { return d }
 return m.values[idx]
}
fn __map_set_X(mut int m, int k, int v) {
@VARS
@FIND

 if idx >= 0 {
  m.values[idx] = v
 } else {
@INSERT(v)
 }
}
fn __map_from_X(int ks, int vs, int m0) {
 m := m0
@VARS
 for q, k in ks {
@FIND

 if idx >= 0 {
  m.values[idx] = vs[q]
 } else {
@INSERT(vs[q])
 }
 }
 return m
}
fn __map_remove_X(mut int m, int k) {
@VARS
@FIND

 if idx >= 0 {
@UNSLOT
  if idx == m.keys.len - 1 {
   m.keys.pop()
   m.values.pop()
   if m.dead > 0 { m.gone.pop() }
  } else {
   if m.dead == 0 { m.gone = [0].repeat(m.keys.len) }
   m.gone[idx] = 1
   m.dead += 1
  }
 }
}
fn __map_eq_X(int o, int m) {
@VARS
 if o.keys.len - o.dead != m.keys.len - m.dead { return false }
 for q, k in o.keys {
  if o.dead > 0 and o.gone[q] != 0 { continue }
@FIND
  if idx < 0 { return false }
  if m.values[idx] != o.values[q] { return false }
 }
 return true
}
'''.strip('\n')

def expand(kind):
    vars_, find, insert, unslot = [b.strip('\n') for b in LAYOUT[kind]]
    def hash_lines(m):
        lines = [l.replace('K', m.group(2)) for l in HASH[kind]]
        return '\n'.join([m.group(1) + lines[0]] + [' ' + l for l in lines[1:]])
    def block(text):
        return re.sub(r'^( *)@HASH\((.*)\)$', hash_lines, text, flags=re.M)
    out = TEMPLATE.replace('_X(', '_%s(' % kind)
    out = out.replace('@VARS', vars_).replace('@FIND', block(find)).replace('@UNSLOT', block(unslot))
    out = re.sub(r'^@INSERT\((.*)\)$', lambda m: block(insert).replace('V', m.group(1)), out, flags=re.M)
    return out

path = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'compiler', 'prelude', 'lists.cfl')
text = open(path).read()
head = text[:text.index('fn __map_find_s(')]
open(path, 'w').write(head + '\n'.join(expand(k) for k in 'sic') + '\n')

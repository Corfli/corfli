#!/usr/bin/env python3
"""Random patterns and texts through the regex module, three ways.

    python3 tests/regex/fuzz.py target/corfli [CASES [SEED]]

Every case is run with the lazy DFA and with the Pike VM only
(re.dfa = false), and whatever they give must be the same: every match
and group of find_all, find from several places, matches, full, count,
all, split, replace, replace_first. Where the pattern is one Python's re
reads the same way, all of that is compared with what Python's re gives
too (find_all, split and replace done with re.search from place to place,
the way the module goes: an empty match right where the last one ended
is skipped).

FUZZ_TARGET=linux32 (or arm64, arm32) builds the programs for that
target (-t); they run directly (qemu-user with binfmt_misc for ARM).

The module is built five times: with the DFA used from the start for
texts of any length; the same with room for 9 states only (5 are made at
the start, so the tables soon fill up: they are emptied once, then the
search goes back to the Pike VM part way), and again so with long texts
and the tables emptied each time they fill up, never given up on; with the Pike VM first
and the DFA taking over after 7 letters or so; and as it is, with long
texts (120 to 4000 letters).
Ends with "0 mismatches" when all is well.
"""
import json, os, random, re, select, shutil, subprocess, sys

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
corfli = os.path.abspath(sys.argv[1])
CASES = int(sys.argv[2]) if len(sys.argv) > 2 and sys.argv[1] != '--python' else 3000
SEED = int(sys.argv[3]) if len(sys.argv) > 3 else 1
TMP = os.path.join(HERE, 'out', 'regex-fuzz')
NL = '¶'      # stands for a new line in the cases file and the output

LETTERS = 'abcA1_ .@-\nאבЖж中😀'
SPECIAL = '.^$*+?()[]{}|\\'

PROGRAM = r'''include modules/regex

fn spans(Regex re, Match m) -> string {
    out := "{m.start}-{m.end}"
    if m.found {
        for g in 1..re.groups {
            out += ",{m.starts[g]}-{m.ends[g]}"
        }
    }
    return out + ";"
}

fn show(Regex re, string text) -> string {
    if !re.ok {
        return "bad"
    }
    out := ""
    n := text.len
    for from in [0, 1, 2, n / 2, n - 1, n] {
        if from >= 0 and from <= n {
            out += spans(re, re.find(text, from))
        } else {
            out += ";"
        }
    }
    out += "|"
    for m in re.find_all(text) {
        out += spans(re, m)
    }
    out += "|{re.matches(text)}|{re.full(text)}|{re.count(text)}|"
    out += re.all(text).join("~") + "|" + re.split(text).join("~")
    out += "|" + re.replace(text, "<$1>") + "|" + re.replace_first(text, "#")
    return out
}

lines := read_file("cases.txt").split("\n")
k := 0
while k + 1 < lines.len {
    text := lines[k + 1].replace("¶", "\n")
    re := regex(lines[k])
    a := show(re, text)
    re.dfa = false
    b := show(re, text)
    print(a.replace("\n", "¶"))
    print(b.replace("\n", "¶"))
    k += 2
}
'''


class Gen:
    """A random pattern: how Corfli writes it and how Python does. tame:
    only what both read the same way (no repeats of things that can match
    nothing, where backtracking engines differ)."""

    def __init__(self, rnd, tame):
        self.r = rnd
        self.tame = tame
        self.multi = False
        self.groups = 0

    def lit(self):
        c = self.r.choice(LETTERS)
        if c == '\n':
            return '\\n', '\\n', False
        if c in SPECIAL or c in ' -':
            return '\\' + c, '\\' + c, False
        return c, c, False

    def cls(self):
        r = self.r
        items = []
        for _ in range(r.randint(1, 3)):
            k = r.random()
            if k < 0.25:
                items.append(r.choice(['a-c', 'a-b', 'A-Z', '0-9', 'א-ת', 'b-c', 'А-я', '一-龥']))
            elif k < 0.45:
                items.append(r.choice(['\\d', '\\w', '\\s', '\\n']))
            else:
                c = r.choice('abcA1_ .@אЖ中')
                items.append(c)
        neg = '^' if r.random() < 0.3 else ''
        s = '[' + neg + ''.join(items) + ']'
        return s, s, False

    def atom(self, depth):
        r = self.r
        k = r.random()
        if k < 0.40:
            return self.lit()
        if k < 0.50:
            return '.', '.', False
        if k < 0.60:
            return self.cls()
        if k < 0.68:
            e = r.choice(['\\d', '\\w', '\\s', '\\D', '\\W', '\\S'])
            return e, e, False
        if k < 0.80:
            a = r.choice(['^', '$', '\\b', '\\B', '\\A', '\\z', '^', '$', '\\b'])
            if a == '$' and not self.multi:
                # Python's $ also matches before a last new line
                return a, '\\Z', True
            if a == '\\z':
                return a, '\\Z', True
            return a, a, True
        if depth >= 3:
            return self.lit()
        kind = r.random()
        if kind < 0.5:
            self.groups += 1
            c, p, e = self.alt(depth + 1)
            return '(' + c + ')', '(' + p + ')', e
        if kind < 0.6:
            self.groups += 1
            name = 'g%d' % self.groups
            c, p, e = self.alt(depth + 1)
            return '(?<%s>%s)' % (name, c), '(?P<%s>%s)' % (name, p), e
        if kind < 0.75:
            f = r.choice(['i', 's'])
            c, p, e = self.alt(depth + 1)
            return '(?%s:%s)' % (f, c), '(?%s:%s)' % (f, p), e
        c, p, e = self.alt(depth + 1)
        return '(?:' + c + ')', '(?:' + p + ')', e

    def piece(self, depth):
        r = self.r
        c, p, empty = self.atom(depth)
        is_assert = c in ('^', '$', '\\b', '\\B', '\\A', '\\z')
        rounds = 1 if self.tame else r.choice([1, 1, 1, 2])
        done = 0
        while done < rounds and r.random() < 0.45 and not is_assert:
            if self.tame and empty:
                break
            q = r.choice(['*', '+', '?', '*', '+', '{2}', '{1,3}', '{2,}', '{0,2}'])
            if r.random() < 0.25:
                q += '?'
            if done > 0:
                c, p = '(?:' + c + ')', '(?:' + p + ')'
            c, p = c + q, p + q
            if q[0] in '*?' or q.startswith('{0'):
                empty = True
            done += 1
        return c, p, empty

    def cat(self, depth):
        cs, ps, empty = [], [], True
        for _ in range(self.r.randint(0 if not self.tame else 1, 4)):
            c, p, e = self.piece(depth)
            cs.append(c)
            ps.append(p)
            empty = empty and e
        return ''.join(cs), ''.join(ps), empty

    def alt(self, depth):
        n = 1 if self.r.random() < 0.7 else self.r.randint(2, 3)
        cs, ps, empty = [], [], False
        for _ in range(n):
            c, p, e = self.cat(depth)
            cs.append(c)
            ps.append(p)
            empty = empty or e
        return '|'.join(cs), '|'.join(ps), empty

    def pattern(self):
        flags = ''
        for f in 'ims':
            if self.r.random() < 0.2:
                flags += f
        self.multi = 'm' in flags
        c, p, _ = self.alt(0)
        if flags:
            c, p = '(?%s)%s' % (flags, c), '(?%s)%s' % (flags, p)
        return c, p


def text_for(rnd, long):
    n = rnd.randint(120, 4000) if long else rnd.choice([0, 1, 2, 3, 5, 8, 13, 21, 34])
    # few different letters, so patterns often match
    pool = rnd.choice([LETTERS, 'ab', 'abc \n', 'aA1 ', 'ab.@\n', 'aא _-', 'Жж中 😀\n'])
    return ''.join(rnd.choice(pool) for _ in range(n))


def python_says(py, text):
    """The program's line for this pattern and text, worked out with
    Python's re; None when Python won't read the pattern."""
    try:
        rx = re.compile(py)
    except (re.error, RecursionError, OverflowError):
        return None

    def spans(m):
        if not m:
            return '-1--1;'
        return '%d-%d' % m.span() + ''.join(',%d-%d' % m.span(g) for g in range(1, rx.groups + 1)) + ';'

    n = len(text)
    out = ''
    for start in [0, 1, 2, n // 2, n - 1, n]:
        if start < 0 or start > n:
            out += ';'
            continue
        out += spans(rx.search(text, start))
    # every match the way the module goes from one to the next
    ms = []
    at, last = 0, -1
    while at <= n:
        m = rx.search(text, at)
        if not m:
            break
        s, e = m.span()
        if s == e == last:
            at = s + 1
            continue
        ms.append(m)
        last = e
        at = e if e > s else e + 1
    out += '|' + ''.join(spans(m) for m in ms)
    full = rx.fullmatch(text) is not None
    out += '|%s|%s|%d|' % (str(bool(ms)).lower(), str(full).lower(), len(ms))
    out += '~'.join(m.group(0) for m in ms)
    pieces, at = [], 0
    for m in ms:
        s, e = m.span()
        if s == e and (s == 0 or s == n):
            continue
        pieces.append(text[at:s])
        at = e
    pieces.append(text[at:])
    out += '|' + '~'.join(pieces)

    def replaced(ms, put):
        parts, at = [], 0
        for m in ms:
            parts.append(text[at:m.start()])
            parts.append(put(m))
            at = m.end()
        parts.append(text[at:])
        return ''.join(parts)

    one = (lambda m: '<%s>' % (m.group(1) or '')) if rx.groups >= 1 else (lambda m: '<>')
    out += '|' + replaced(ms, one) + '|' + replaced(ms[:1], lambda m: '#')
    return out.replace('\n', NL)


class Python:
    """python_says in another process, so a pattern that makes Python's
    backtracking run for ages can be given up on (None, like one it
    won't read)."""

    def __init__(self):
        self.p = None
        self.gave_up = 0

    def ask(self, py, text):
        if self.p is None:
            self.p = subprocess.Popen([sys.executable, os.path.abspath(__file__), '--python'], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.p.stdin.write((json.dumps([py, text]) + '\n').encode())
        self.p.stdin.flush()
        if not select.select([self.p.stdout], [], [], 3)[0]:
            self.p.kill()
            self.p.wait()
            self.p = None
            self.gave_up += 1
            return None
        return json.loads(self.p.stdout.readline())

    def close(self):
        if self.p is not None:
            self.p.stdin.close()
            self.p.wait()


def python_worker():
    for line in sys.stdin:
        py, text = json.loads(line)
        sys.stdout.write(json.dumps(python_says(py, text)) + '\n')
        sys.stdout.flush()


def build(name, edits):
    """The program with a copy of the module, some of its numbers changed."""
    d = os.path.join(TMP, name)
    os.makedirs(os.path.join(d, 'modules', 'regex'))
    src = open(os.path.join(HERE, 'modules', 'regex', 'regex.cfl'), encoding='utf-8').read()
    for a, b in edits:
        assert src.count(a) == 1, a
        src = src.replace(a, b)
    open(os.path.join(d, 'modules', 'regex', 'regex.cfl'), 'w', encoding='utf-8').write(src)
    open(os.path.join(d, 'main.cfl'), 'w', encoding='utf-8').write(PROGRAM)
    target = ['-t', os.environ['FUZZ_TARGET']] if os.environ.get('FUZZ_TARGET') else []
    b = subprocess.run([corfli, 'build', 'main.cfl', '-o', 'fuzz'] + target, cwd=d, capture_output=True, text=True)
    if b.returncode != 0:
        sys.exit(b.stdout + b.stderr)
    return d


def main():
    shutil.rmtree(TMP, ignore_errors=True)
    os.makedirs(TMP)
    any_len = ('const RX_DFA_MIN := 100', 'const RX_DFA_MIN := 0')
    at_once = [('const RX_DFA_AFTER := 100', 'const RX_DFA_AFTER := 0'), ('const RX_DFA_LEFT := 400', 'const RX_DFA_LEFT := 0'), ('const RX_DFA_EVERY := 20', 'const RX_DFA_EVERY := 1')]
    builds = [
        ('any length', build('any', [any_len] + at_once), False),
        ('9 states', build('small', [any_len, ('const RX_DFA_STATES := 2000', 'const RX_DFA_STATES := 9')] + at_once), False),
        ('9 states, long texts', build('small2', [any_len, ('const RX_DFA_STATES := 2000', 'const RX_DFA_STATES := 9'), ('const RX_DFA_PAY := 10', 'const RX_DFA_PAY := 0')] + at_once), True),
        ('DFA part way', build('later', [any_len, ('const RX_DFA_AFTER := 100', 'const RX_DFA_AFTER := 7'), ('const RX_DFA_LEFT := 400', 'const RX_DFA_LEFT := 2'), ('const RX_DFA_EVERY := 20', 'const RX_DFA_EVERY := 3')]), False),
        ('as it is, long texts', build('plain', []), True),
    ]
    rnd = random.Random(SEED)
    python = Python()
    bad = 0
    total = 0
    with_python = 0
    for label, d, long in builds:
        left = CASES
        while left > 0:
            batch = min(left, 500)
            left -= batch
            cases = []
            for _ in range(batch):
                tame = rnd.random() < 0.7
                c, p = Gen(rnd, tame).pattern()
                cases.append((c, p if tame else None, text_for(rnd, long)))
            with open(os.path.join(d, 'cases.txt'), 'w', encoding='utf-8') as f:
                for c, p, t in cases:
                    f.write(c + '\n' + t.replace('\n', NL) + '\n')
            r = subprocess.run(['./fuzz'], cwd=d, capture_output=True, timeout=600)
            out = r.stdout.decode('utf-8').split('\n')
            if r.returncode != 0 or len(out) < 2 * batch:
                print('%s: the program stopped (exit %s, %d lines): %s' % (label, r.returncode, len(out), r.stderr.decode()[:300]))
                bad += 1
                continue
            for i, (c, p, t) in enumerate(cases):
                total += 1
                a, b = out[2 * i], out[2 * i + 1]
                if a != b:
                    bad += 1
                    if bad <= 20:
                        print('%s: DFA and Pike VM differ\n  pattern %r\n  text    %r\n  dfa     %s\n  pike    %s' % (label, c, t, a, b))
                    continue
                if p is None or (t == '' and '\\B' in p):
                    # (Python before 3.14: \B never matches in an empty text)
                    continue
                want = python.ask(p, t)
                if want is None:
                    if a != 'bad':
                        # (not a mismatch: Python doesn't read it)
                        pass
                    continue
                if a == 'bad':
                    bad += 1
                    if bad <= 20:
                        print('%s: corfli won\'t read %r, Python reads %r' % (label, c, p))
                    continue
                with_python += 1
                if a != want:
                    bad += 1
                    if bad <= 20:
                        print('%s: differs from Python\n  pattern %r (python %r)\n  text    %r\n  corfli  %s\n  python  %s' % (label, c, p, t, a, want))
    python.close()
    print('%d cases (DFA against Pike VM), %d of them also against Python (%d more took Python too long)' % (total, with_python, python.gave_up))
    print('%d mismatches' % bad)
    sys.exit(1 if bad else 0)


if len(sys.argv) > 1 and sys.argv[1] == '--python':
    python_worker()
else:
    main()

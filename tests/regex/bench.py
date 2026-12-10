#!/usr/bin/env python3
"""Times the regex module on about a megabyte of text, next to Python's re.

    python3 tests/regex/bench.py target/corfli [ROOT]

ROOT is the tree whose modules/regex is timed (default: this one), so an
older copy can be timed with the same compiler. Prints ms per MB for each
pattern (user time, best of 3 runs of 5 rounds), and fails if a count differs
from Python's. Then the patterns that make a backtracking search take
forever, timed on 100K and 1M letters (ms a round, best of 3 runs of 5).
"""
import os, random, re, resource, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
corfli = os.path.abspath(sys.argv[1])
root = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else HERE
tmp = os.path.join(HERE, 'out', 'regex-bench')
shutil.rmtree(tmp, ignore_errors=True)
os.makedirs(tmp)
os.symlink(os.path.join(root, 'modules'), os.path.join(tmp, 'modules'))

rnd = random.Random(7)
WORDS = ('the of and to in is that it was for on are as with his they at be this from have or one had by word but '
         'not what all were we when your can said there use an each which she do how their if will up other about '
         'out many then them these so some her would make like him into time has look two more write go see number '
         'no way could people my than first water been call who oil its now find long down day did get come made '
         'may part mail email mailing running jumping thing string apple banana cherry orange grape Sherlock Holmes '
         'walking talking nothing morning evening king ring').split()
lines = []
size = 0
while size < 1200000:
    ws = [rnd.choice(WORDS) for _ in range(rnd.randint(3, 14))]
    if rnd.random() < 0.05:
        ws.insert(rnd.randrange(len(ws)), '%s@%s.%s' % (rnd.choice(WORDS), rnd.choice(WORDS), rnd.choice(['com', 'org', 'net'])))
    if rnd.random() < 0.1:
        ws.append(str(rnd.randint(0, 99999)))
    line = ' '.join(ws) + rnd.choice(['.', '', '!', ','])
    lines.append(line)
    size += len(line) + 1
text = '\n'.join(lines) + '\n'
HEB = 'שלום עולם זה ספר טוב מאוד ילד הלך אל בית הספר בבוקר ואכל תפוח'.split()
heb = ''
while len(heb.encode()) < 1200000:
    heb += ' '.join(rnd.choice(HEB) for _ in range(rnd.randint(3, 12))) + '.\n'
with open(os.path.join(tmp, 'text.txt'), 'w') as f:
    f.write(text)
with open(os.path.join(tmp, 'heb.txt'), 'w') as f:
    f.write(heb)

# name, pattern, which text
PATS = [
    ('lines with mail', r'(?m)^.*mail.*$', 'text'),
    ('emails', r'\w+@\w+\.\w+', 'text'),
    ('-ing words', r'[a-z]+ing\b', 'text'),
    ('a literal', r'Sherlock', 'text'),
    ('five words', r'apple|banana|cherry|orange|grape', 'text'),
    ('words', r'\w+', 'text'),
    ('numbers', r'\d+', 'text'),
    ('any case', r'(?i)sherlock|holmes', 'text'),
    ('dot star', r'th.*?ing', 'text'),
    ('line ends', r'(?m)[.!,]$', 'text'),
    ('no match', r'[a-z]+@[0-9]+zz', 'text'),
    ('groups', r'(\w+)@(\w+)\.(com|org)', 'text'),
    ('hebrew words', r'\w+', 'heb'),
    ('hebrew class', r'[א-ת]+ו\b', 'heb'),
]

# patterns that make a backtracking search take forever, on texts of
# 100,000 and 1,000,000 letters (corfli only): the time must grow with the
# text, no faster. Their texts: K letters of these, made with an LCG.
PATHO = [
    ('(a|aa)*b, a...', r'(a|aa)*b', 'a'),
    ('(x+x+)+y, x...', r'(x+x+)+y', 'x'),
    ('(a*)*b, a...', r'(a*)*b', 'a'),
    ('[ab]*a[ab]{12}c', r'([ab]*)a[ab]{12}c', 'abababc'),
    ('(\w+\s?)+$ words', r'(\w+\s?)+$', 'ab cd!'),
]
SIZES = [100000, 1000000]

OTHERS = ['find_all, groups', 'replace', 'split', 'matches, each line', 'count, each line', 'compile x 20000']
# The program does job K (job.txt: "K REPS") REPS times and prints the
# count. Times are the process's user time, REPS rounds less 0 rounds, so
# reading the file and a busy machine don't count (much).
PROGRAM = r'''include modules/regex

fn count(string pat, string s, int reps) -> int {
    re := regex(pat)
    n := 0
    for r in 0..reps {
        n = re.count(s)
    }
    return n
}

fn other(int k, string text, int reps) -> int {
    lines := text.lines()
    g := regex(r"(\w+)@(\w+)\.(com|org)")
    sp := regex(r"\s+")
    w := regex(r"[a-z]+ing\b")
    n := 0
    for r in 0..reps {
        n = 0
        if k == 0 {
            n = g.find_all(text).len
        } else if k == 1 {
            n = w.replace(text, "X").len
        } else if k == 2 {
            n = sp.split(text).len
        } else if k == 3 {
            for l in lines {
                if w.matches(l) {
                    n += 1
                }
            }
        } else if k == 4 {
            for l in lines {
                n += w.count(l)
            }
        } else {
            // making a pattern, 20,000 times
            for i in 0..20000 {
                n += regex(r"(\w+)@(\w+)\.(com|org)").groups
            }
        }
    }
    return n
}

fn letters(string from, int n) -> string {
    cs := from.chars()
    string[] out := []
    x := 1
    for i in 0..n {
        x = (x * 75 + 74) % 65537
        out.add("{cs[x % cs.len]}")
    }
    return out.join("")
}

fn patho(string pat, string from, int n, int reps) -> int {
    s := letters(from, n)
    re := regex(pat)
    c := 0
    for r in 0..reps {
        c = re.count(s)
    }
    return c
}

job := read_file("job.txt").trim().split(" ")
k := int(job[0])
reps := int(job[1])
text := read_file("text.txt")
heb := read_file("heb.txt")
n := 0
'''
src = [PROGRAM]
for i, (name, pat, which) in enumerate(PATS):
    src.append('if k == %d {\n    n = count(r"%s", %s, reps)\n}' % (i, pat, which))
for i, (name, pat, frm) in enumerate(PATHO):
    for j, size in enumerate(SIZES):
        src.append('if k == %d {\n    n = patho(r"%s", "%s", %d, reps)\n}' % (200 + 10 * i + j, pat, frm, size))
src.append('if k >= 100 and k < 200 {\n    n = other(k - 100, text, reps)\n}\nprint(n)')
with open(os.path.join(tmp, 'main.cfl'), 'w') as f:
    f.write('\n'.join(src) + '\n')
b = subprocess.run([corfli, 'build', 'main.cfl', '-o', 'bench'], cwd=tmp, capture_output=True, text=True)
if b.returncode != 0:
    sys.exit(b.stdout + b.stderr)

REPS = 5


def user(k, reps):
    """Best of 3: the user seconds of job k done reps times, and its count."""
    with open(os.path.join(tmp, 'job.txt'), 'w') as f:
        f.write('%d %d\n' % (k, reps))
    best = 1e9
    for _ in range(3):
        r0 = resource.getrusage(resource.RUSAGE_CHILDREN)
        out = subprocess.run(['./bench'], cwd=tmp, capture_output=True, text=True).stdout
        r1 = resource.getrusage(resource.RUSAGE_CHILDREN)
        best = min(best, r1.ru_utime - r0.ru_utime)
    return best, int(out)


def job(k, reps=REPS):
    base, _ = user(k, 0)
    t, n = user(k, reps)
    return n, max(t - base, 0) * 1000 / reps


got = {}
for i, (name, pat, which) in enumerate(PATS):
    got[name] = job(i)
for i, name in enumerate(OTHERS):
    got[name] = job(100 + i)
for i, (name, pat, frm) in enumerate(PATHO):
    for j, size in enumerate(SIZES):
        got[name, size] = job(200 + 10 * i + j)

texts = {'text': text, 'heb': heb}
print('%-20s %9s %10s %10s' % ('pattern', 'matches', 'corfli', 'python'))
print('%-20s %9s %10s %10s' % ('', '', 'ms/MB', 'ms/MB'))
bad = False
for name, pat, which in PATS:
    s = texts[which]
    mb = len(s.encode()) / 1e6
    rx = re.compile(pat)
    best = 1e9
    for _ in range(5):
        t0 = time.process_time()
        n = sum(1 for _ in rx.finditer(s))
        best = min(best, time.process_time() - t0)
    cn, cms = got[name]
    flag = ''
    if cn != n:
        flag = '   DIFFERENT: python finds %d' % n
        bad = True
    print('%-20s %9d %10.1f %10.1f%s' % (name, cn, cms / mb, best * 1000 / mb, flag))
mb = len(text.encode()) / 1e6
for name in OTHERS:
    cn, cms = got[name]
    print('%-20s %9d %10.1f' % (name, cn, cms / mb))
print()
print('%-20s %9s %10s %10s' % ('backtracking traps', 'matches', '100K', '1M'))
print('%-20s %9s %10s %10s' % ('', '', 'ms', 'ms'))
for name, pat, frm in PATHO:
    (n1, t1), (n2, t2) = got[name, SIZES[0]], got[name, SIZES[1]]
    print('%-20s %9s %10.1f %10.1f' % (name, '%d/%d' % (n1, n2), t1, t2))
sys.exit(1 if bad else 0)

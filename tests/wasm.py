#!/usr/bin/env python3
"""Runs every program in tests/cases as WebAssembly (under Node) and checks
it prints what the native program prints.

    python3 tests/wasm.py target/release/corfli [name ...]

A case this target can't build yet (tasks, key(), term...) counts as
"not yet", not as a failure, when the compiler says so itself.
"""
import os, subprocess, sys, tempfile, concurrent.futures

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = os.path.join(HERE, 'cases')


def directives(src):
    d = {'exit': 0, 'expect': [], 'args': []}
    for line in src.split('\n'):
        l = line.strip()
        if l.startswith('// exit:'):
            d['exit'] = int(l[8:].strip())
        elif l.startswith('// expect:'):
            d['expect'].append(l[10:].strip())
        elif l.startswith('// args:'):
            d['args'] += split_args(l[8:].strip())
        elif l.startswith('// flags:'):
            d['flags'] = l[9:].split()
        elif not l.startswith('//'):
            break
    return d


def split_args(s):
    """At spaces; "double quotes" keep spaces in, and \\" is a quote (as
    tests/run.rs does)."""
    out, cur, quoted, any, i = [], '', False, False, 0
    while i < len(s):
        c = s[i]
        if c == '\\' and i + 1 < len(s) and s[i + 1] == '"':
            cur += '"'
            any = True
            i += 2
            continue
        if c == '"':
            quoted = not quoted
            any = True
        elif c == ' ' and not quoted:
            if any:
                out.append(cur)
                cur, any = '', False
        else:
            cur += c
            any = True
        i += 1
    if any:
        out.append(cur)
    return out


def run(corfli, name, tmp):
    path = os.path.join(CASES, name)
    entry = os.path.join(path, 'main.cfl') if os.path.isdir(path) else path + '.cfl'
    base = os.path.join(path, 'main') if os.path.isdir(path) else path
    with open(entry, encoding='utf-8') as f:
        d = directives(f.read())
    # (running out of memory is the native targets' own test)
    if name in ('too_big',):
        return 'not yet', 'a native-only test'
    # (the web target's sin, log, pow... are the browser's own, fast; their
    # last bits aren't the native ones)
    if name in ('math_bits',):
        return 'not yet', 'the browser does its own math'
    flags = [f for f in d.get('flags', []) if f == '-d']
    out = os.path.join(tmp, name)
    b = subprocess.run([corfli, 'build', '--wasm', entry, '-o', out] + flags, capture_output=True, text=True)
    if b.returncode != 0:
        if "isn't in the wasm target yet" in b.stderr:
            return 'not yet', b.stderr.split('\n')[1] if '\n' in b.stderr else b.stderr
        return 'fail', 'build: ' + b.stderr[-600:]
    stdin = b''
    if os.path.isfile(base + '.in'):
        with open(base + '.in', 'rb') as f:
            stdin = f.read()
    try:
        r = subprocess.run(['node', out + '.js'] + d['args'], input=stdin, capture_output=True, timeout=60, cwd=os.path.dirname(HERE))
    except subprocess.TimeoutExpired:
        return 'fail', 'timed out'
    got = r.stdout.decode('utf-8', 'replace')
    err = r.stderr.decode('utf-8', 'replace')
    want = ''
    if os.path.isfile(base + '.out'):
        with open(base + '.out', encoding='utf-8') as f:
            want = f.read()
    if got != want:
        gl, wl = got.split('\n'), want.split('\n')
        k = next((i for i in range(min(len(gl), len(wl))) if gl[i] != wl[i]), min(len(gl), len(wl)))
        return 'fail', 'line %d:\n      want %r\n      got  %r%s' % (k + 1, wl[k] if k < len(wl) else None, gl[k] if k < len(gl) else None, ('\n      stderr ' + err[:300]) if err else '')
    if r.returncode != d['exit']:
        return 'fail', 'exit code %d, want %d: %s' % (r.returncode, d['exit'], err[:300])
    for e in d['expect']:
        if e not in err:
            return 'fail', 'stderr lacks %r: %r' % (e, err[:300])
    return 'pass', ''


def main():
    corfli = os.path.abspath(sys.argv[1])
    names = sys.argv[2:]
    if not names:
        names = sorted({n[:-4] if n.endswith('.cfl') else n for n in os.listdir(CASES) if n.endswith('.cfl') or os.path.isdir(os.path.join(CASES, n))})
    counts = {'pass': 0, 'not yet': 0, 'fail': 0}
    notes = {'not yet': [], 'fail': []}
    with tempfile.TemporaryDirectory() as tmp:
        with concurrent.futures.ThreadPoolExecutor(4) as ex:
            for name, (kind, note) in zip(names, ex.map(lambda n: run(corfli, n, tmp), names)):
                counts[kind] += 1
                if kind != 'pass':
                    notes[kind].append((name, note))
    for name, note in notes['fail']:
        print('FAIL %s: %s' % (name, note))
    if '-v' in os.environ.get('WASM_TEST', ''):
        for name, note in notes['not yet']:
            print('not yet %s: %s' % (name, note))
    print('%d pass, %d not yet, %d fail' % (counts['pass'], counts['not yet'], counts['fail']))
    return 1 if counts['fail'] else 0


if __name__ == '__main__':
    sys.exit(main())

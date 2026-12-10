#!/usr/bin/env python3
"""Aliasing fuzzer: programs where one piece of memory is reached two ways
at once (a global handed to a function that also changes the global, a
`mut self` method on a global whose calls change it, `s += f()` where f
changes s, items and fields of globals passed while the list is changed).

    python3 tests/alias_fuzz.py path/to/corfli [count] [seed]
    ALIAS_WASM=0 ...     skip the wasm build (it needs node)
    ALIAS_SHOW=1 ...     print why programs were rejected by the checker

Every program is built three ways with CORFLI_CHECK_MEMORY=1 (optimized,
--no-opt and -d: freed memory poisoned, freeing twice stops the program)
and as wasm (no manual memory at all). All four must print the same, and
no output may show the poison (^^^) or a memory error. Failures are kept
in tests/fuzz-failures/alias<seed>_<n>.cfl.
"""
import concurrent.futures
import os
import random
import subprocess
import sys
import tempfile

POISON = '^^^'


class Gen:
    def __init__(self, rng):
        self.r = rng
        self.mutators = []   # (name, returns) returns 'string' or 'int'
        self.out = []

    def pick(self, xs):
        return self.r.choice(xs)

    def chance(self, p):
        return self.r.random() < p

    # ---------- expressions ----------

    def small(self):
        return str(self.r.randint(0, 9))

    def word(self):
        return '"%s"' % ''.join(self.pick('abcdxyz') for _ in range(self.r.randint(1, 3)))

    def call(self, kind, below=None):
        ms = [m for m in self.mutators[:below] if m[1] == kind]
        if not ms:
            return None
        return '%s()' % self.pick(ms)[0]

    def int_expr(self, below=None):
        c = None
        if self.chance(0.4):
            c = self.call('int', below)
        return c or self.pick([self.small(), 'gl.len', 'gst.a', 'gs.len', 'gss.len', 'gst.l.len'])

    def str_expr(self, below=None, depth=0):
        opts = [self.word, lambda: '"{%s}"' % self.int_expr(below), lambda: 'gs', lambda: 'gst.s',
                lambda: 'gsl[0]', lambda: 'gss[0].s']
        if depth < 1:
            opts.append(lambda: '%s + %s' % (self.str_expr(below, depth + 1), self.str_expr(below, depth + 1)))
        c = self.call('string', below) if self.chance(0.4) else None
        return c or self.pick(opts)()

    # ---------- statements that change globals ----------

    def mutation(self, below):
        s = self.str_expr(below)
        i = self.int_expr(below)
        return self.pick([
            'gs = %s' % s,
            'gs += %s' % s,
            'gl.add(%s)' % i,
            'gl[0] = %s' % i,
            'gl = [%s, %s]' % (self.small(), i),
            'gl.clear()\n    gl.add(%s)' % i,
            'gst.s += %s' % s,
            'gst.s = %s' % s,
            'gst.l.add(%s)' % i,
            'gst.a += %s' % i,
            'gst = S(a = %s, s = %s, l = [%s])' % (self.small(), s, i),
            'gss[0].s += %s' % s,
            'gss[0].l.add(%s)' % i,
            'gss.add(S(a = %s, s = %s, l = []))' % (i, s),
            'gss[gss.len - 1] = gst',
            'gsl[0] += %s' % s,
            'gsl.add(%s)' % s,
            'gsl = [%s, %s]' % (s, self.word()),
            'gs = gst.s\n    gst.s = %s' % self.word(),
        ])

    # ---------- the program ----------

    def program(self):
        r = self.r
        o = self.out
        o.append('''struct S {
    int a
    string s
    int[] l
}

string gs := "g" + "{1}"
int[] gl := [1, 2]
S gst := S(a = 1, s = "st" + "{2}", l = [3])
S[] gss := [S(a = 2, s = "q" + "{3}", l = [4]), S(a = 3, s = "r", l = [])]
string[] gsl := ["l" + "{4}", "m"]

fn fit() {
    // keeps everything small and the items the program uses there
    if gs.len > 40 { gs = gs.slice(0, 8) }
    if gst.s.len > 40 { gst.s = gst.s.slice(0, 8) }
    if gl.len > 12 { gl = gl.slice(0, 3) }
    if gl.len == 0 { gl.add(7) }
    if gst.l.len > 12 { gst.l = gst.l.slice(0, 3) }
    if gss.len > 6 { gss = gss.slice(0, 2) }
    if gss.len == 0 { gss.add(S(a = 0, s = "e", l = [])) }
    if gss[0].s.len > 40 { gss[0].s = gss[0].s.slice(0, 8) }
    if gss[0].l.len > 12 { gss[0].l = gss[0].l.slice(0, 3) }
    if gsl.len > 8 { gsl = gsl.slice(0, 2) }
    if gsl.len == 0 { gsl.add("n") }
    if gsl[0].len > 40 { gsl[0] = gsl[0].slice(0, 8) }
}

fn dump(string at) {
    print(at, gs, gl, gst.a, gst.s, gst.l, gss.len, gss[0].s, gss[0].l, gsl)
}
''')
        # mutators: each may call only the ones made before it
        for k in range(r.randint(3, 6)):
            kind = 'string' if k == 0 else self.pick(['string', 'int'])
            name = 'm%d' % k
            body = ['    fit()']
            for _ in range(r.randint(1, 3)):
                body.append('    ' + self.mutation(k))
            body.append('    fit()')
            ret = self.str_expr(k) if kind == 'string' else self.int_expr(k)
            o.append('fn %s() -> %s {\n%s\n    return %s\n}\n' % (name, kind, '\n'.join(body), ret))
            self.mutators.append((name, kind))
        mstr = [m for m, k in self.mutators if k == 'string']
        nm = len(self.mutators)

        def anycall():
            return '%s()' % self.pick(self.mutators)[0]

        # readers: borrowed parameters, read after the globals change
        readers = []
        for k in range(r.randint(2, 4)):
            body = []
            for _ in range(r.randint(1, 3)):
                body.append('    %s' % anycall())
                body.append('    t += p + "{q}" + x.s + "{x.l}{x.a}"')
            o.append('fn r%d(string p, int[] q, S x) -> string {\n    string t := ""\n%s\n    return t\n}\n'
                     % (k, '\n'.join(body)))
            readers.append('r%d' % k)
        # writers: mut parameters that may be (parts of) the globals
        writers = []
        for k in range(r.randint(2, 4)):
            body = []
            for _ in range(r.randint(1, 3)):
                body.append(self.pick([
                    '    p += %s' % self.str_expr(nm),
                    '    q.add(%s)' % self.int_expr(nm),
                    '    p = p + %s()' % self.pick(mstr),
                    '    %s' % anycall(),
                    '    if q.len > 0 { q[0] += 1 }',
                ]))
            body.append('    if p.len > 40 { p = p.slice(0, 8) }')
            body.append('    if q.len > 12 { q = q.slice(0, 3) }')
            o.append('fn w%d(mut string p, mut int[] q) {\n%s\n}\n' % (k, '\n'.join(body)))
            writers.append('w%d' % k)
        # mut self methods that also change the globals
        methods = []
        for k in range(r.randint(1, 3)):
            body = []
            for _ in range(r.randint(1, 3)):
                body.append(self.pick([
                    '    self.s += %s' % self.str_expr(nm),
                    '    self.l.add(%s)' % self.int_expr(nm),
                    '    self.a += 1',
                    '    %s' % anycall(),
                    '    self.s = self.s + %s()' % self.pick(mstr),
                ]))
            body.append('    if self.s.len > 40 { self.s = self.s.slice(0, 8) }')
            body.append('    if self.l.len > 12 { self.l = self.l.slice(0, 3) }')
            o.append('fn S.h%d(mut self) {\n%s\n}\n' % (k, '\n'.join(body)))
            methods.append('h%d' % k)

        # the main part, in a function (locals) and at the top (globals)
        targets_s = ['gs', 'gst.s', 'gss[0].s', 'gsl[0]']
        lists = ['gl', 'gst.l', 'gss[0].l']
        structs = ['gst', 'gss[0]', 'gss[gss.len - 1]']
        lines = []
        for n in range(r.randint(8, 16)):
            st = self.pick([
                lambda: '%s += %s()' % (self.pick(targets_s), self.pick(mstr)),
                lambda: '%s = %s + %s()' % ((lambda t: (t, t))(self.pick(targets_s)) + (self.pick(mstr),)),
                lambda: '%s += "{%s}-{%s}"' % (self.pick(targets_s), anycall(), anycall()),
                lambda: 'print(%s(%s, %s, %s))' % (self.pick(readers), self.pick(targets_s), self.pick(lists), self.pick(structs)),
                # (a mut argument is a variable: a global, or a local copy)
                lambda: '%s(%s, %s)' % (self.pick(writers), self.pick(['gs', 'gs', 'ls']), self.pick(['gl', 'gl', 'll'])),
                lambda: '%s.%s()' % (self.pick(structs), self.pick(methods)),
                lambda: 'keep%d := %s\n    %s\n    print(keep%d)' % (n, self.pick(targets_s + lists + structs[:2]), anycall(), n),
                lambda: '%s.add(%s)' % (self.pick(lists), self.int_expr()),
                lambda: 'print(%s + %s)' % (self.pick(targets_s), self.str_expr()),
                lambda: 'v%d := %s\n    v%d.%s()\n    print(v%d.s, v%d.l)' % (n, self.pick(structs), n, self.pick(methods), n, n),
            ])()
            lines.append('    fit()\n    %s\n    dump("%d")' % (st, n))
        o.append('fn body() {\n    ls := gs\n    ll := gl\n%s\n    print(ls, ll)\n}\n' % '\n'.join(lines))
        o.append('body()\n')
        return '\n'.join(o)


def run(cmd, env=None, timeout=20):
    try:
        p = subprocess.run(cmd, capture_output=True, timeout=timeout, env=env)
        return (p.returncode, p.stdout.decode('utf-8', 'replace'), p.stderr.decode('utf-8', 'replace'))
    except subprocess.TimeoutExpired:
        return ('timeout', '', '')


def one(corfli, seed, n, keep, wasm):
    rng = random.Random(seed * 7919 + n)
    src = Gen(rng).program()
    env = dict(os.environ, CORFLI_CHECK_MEMORY='1')
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, 'main.cfl')
        with open(path, 'w') as f:
            f.write(src)
        res = {}
        for name, flags in [('opt', []), ('noopt', ['--no-opt']), ('debug', ['-d'])]:
            exe = os.path.join(tmp, name)
            b = run([corfli, 'build', path, '-o', exe] + flags, env, 120)
            if b[0] != 0:
                if name == 'opt':
                    return ('rejected', (b[1] + b[2]).strip().splitlines()[-1:] if b[0] != 'timeout' else ['build timeout'])
                res[name] = ('no-compile', '', b[2][-300:])
                continue
            res[name] = run([exe])
        if wasm:
            b = run([corfli, 'build', '--wasm', path, '-o', os.path.join(tmp, 'web')], None, 120)
            res['wasm'] = ('no-compile', '', b[2][-300:]) if b[0] != 0 else run(['node', os.path.join(tmp, 'web.js')], timeout=30)
    why = None
    base = res['opt']
    for name, got in res.items():
        text = got[1] + got[2]
        if POISON in text or 'freed' in text:
            why = '%s shows freed memory' % name
            break
        if got[:2] != base[:2]:
            why = 'opt and %s differ' % name
            break
    if base[0] not in (0,) and why is None:
        # every build failing the same way is fine only for the program's
        # own errors (an index out of the list): not a crash
        if base[0] == 'timeout' or (isinstance(base[0], int) and base[0] < 0) or base[0] > 1:
            why = 'opt crashed (%s)' % base[0]
    if why:
        os.makedirs(keep, exist_ok=True)
        with open(os.path.join(keep, 'alias%d_%d.cfl' % (seed, n)), 'w') as f:
            f.write(src)
        detail = ' | '.join('%s=%r' % (k, (v[0], v[1][-160:], v[2][-160:])) for k, v in res.items())
        return ('bad', why, detail)
    return ('ok', None)


def main():
    corfli = os.path.abspath(sys.argv[1])
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 100
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    wasm = os.environ.get('ALIAS_WASM', '1') != '0'
    keep = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'fuzz-failures')
    jobs = int(os.environ.get('ALIAS_JOBS') or 3)
    bad = rejected = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as ex:
        futs = [ex.submit(one, corfli, seed, n, keep, wasm) for n in range(count)]
        for n, fu in enumerate(futs):
            got = fu.result()
            if got[0] == 'rejected':
                rejected += 1
                if os.environ.get('ALIAS_SHOW'):
                    print('rejected %d: %s' % (n, got[1]))
            elif got[0] == 'bad':
                bad += 1
                print('BAD program %d (seed %d): %s\n    %.600s' % (n, seed, got[1], got[2]))
    print('%d programs, %d rejected by the checker, %d bad' % (count, rejected, bad))
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()

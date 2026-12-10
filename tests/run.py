#!/usr/bin/env python3
"""The compiler's tests (what `cargo test` ran from tests/run.rs).

    python3 tests/run.py path/to/corfli [test ...]
    CORFLI_WINE=wine python3 tests/run.py path/to/corfli    also runs every case as a Windows exe
    CORFLI_X86=1 python3 tests/run.py path/to/corfli        also runs every case and module
                                                            example as 32-bit x86 (-t linux32)
    CORFLI_ARM64=1 / CORFLI_ARM32=1 ...                     the same as ARM64 / 32-bit ARM
                                                            (needs ARM or qemu-user + binfmt_misc)
    CORFLI_TEST_JOBS=2 ...                                  at most 2 builds at once (default: every core)
    CORFLI_CHECK_MEMORY=1 ...                               every build checked (freed memory poisoned,
                                                            freeing twice stops the program)

Builds and runs every program in tests/cases, and checks that every program
in tests/errors fails to compile with the expected message; then the rest of
the CLI: fmt, fix, add/remove/search, help, Windows builds, wasm (tests/wasm.py).

A case is `name.cfl` (or a folder with `main.cfl`) plus:
  name.out   what it must print        name.in   what it reads
  // flags: -d       extra build flags (first comment lines of the file)
  // exit: 1         expected exit code (default 0)
  // expect: text    text that must appear in stderr
  // args: a "b c"   arguments to run it with
"""
import concurrent.futures
import os
import shutil
import subprocess
import sys
import tempfile
import time
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CORFLI = None
TMP = None


class Fail(Exception):
    pass


def check(cond, msg):
    if not cond:
        raise Fail(msg)


def split_args(s):
    """At spaces; "double quotes" keep spaces in, and \\" is a quote."""
    out, cur, quoted, anything, i = [], '', False, False, 0
    while i < len(s):
        c = s[i]
        if c == '\\' and i + 1 < len(s) and s[i + 1] == '"':
            cur += '"'
            anything = True
            i += 2
            continue
        if c == '"':
            quoted = not quoted
            anything = True
        elif c == ' ' and not quoted:
            if anything:
                out.append(cur)
                cur, anything = '', False
        else:
            cur += c
            anything = True
        i += 1
    if anything:
        out.append(cur)
    return out


def directives(src):
    d = {'flags': [], 'exit': 0, 'expect': [], 'args': [], 'linux_only': False}
    lines = src.split('\n')
    if lines and lines[-1] == '':
        lines.pop()
    for line in lines:
        l = line.strip()
        if l.startswith('// flags:'):
            d['flags'] += l[len('// flags:'):].split()
        elif l.startswith('// exit:'):
            d['exit'] = int(l[len('// exit:'):].strip())
        elif l.startswith('// expect:'):
            d['expect'].append(l[len('// expect:'):].strip())
        elif l.startswith('// args:'):
            d['args'] += split_args(l[len('// args:'):].strip())
        elif l == '// linux only':
            # (Linux system calls, /bin/sh: not run as a Windows program)
            d['linux_only'] = True
        elif not l.startswith('//'):
            break
    # a directive further down would be silently ignored
    header = 0
    for line in lines:
        if not line.strip().startswith('//'):
            break
        header += 1
    for n in range(header, len(lines)):
        l = lines[n].strip()
        for k in ('// flags:', '// exit:', '// expect:', '// args:'):
            check(not l.startswith(k), 'line %d: `%s` only works in the comment lines at the top' % (n + 1, k))
    return d


def cases(d):
    """(name, entry file) for each case in a folder."""
    out = []
    for name in sorted(os.listdir(d)):
        p = os.path.join(d, name)
        if os.path.isdir(p) and os.path.isfile(os.path.join(p, 'main.cfl')):
            out.append((name, os.path.join(p, 'main.cfl')))
        elif name.endswith('.cfl') and not os.path.isdir(p):
            out.append((name[:-4], p))
    return out


def tmp(*parts):
    p = os.path.join(TMP, *parts)
    os.makedirs(p, exist_ok=True)
    return p


def text(b):
    return b.decode('utf-8', 'replace')


def read(p, default=None):
    try:
        with open(p, encoding='utf-8') as f:
            return f.read()
    except OSError:
        if default is None:
            raise
        return default


def write(p, s):
    with open(p, 'w', encoding='utf-8', newline='') as f:
        f.write(s)


def with_ext(p, ext):
    base, old = os.path.splitext(p)
    return base + '.' + ext


def build(f, out, flags=(), env=None):
    return subprocess.run([CORFLI, 'build', f, '-o', out] + list(flags), capture_output=True, env=env)


def corfli(args, cwd=None):
    return subprocess.run([CORFLI] + list(args), capture_output=True, cwd=cwd)


def parallel(items, fn):
    """fn(item) -> list of failures, for every item on every core."""
    failures = []
    workers = int(os.environ.get('CORFLI_TEST_JOBS') or 0) or os.cpu_count() or 4
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as ex:
        for got in ex.map(fn, items):
            failures += got
    check(not failures, '\n' + '\n'.join(failures))


def stdin_of(f):
    try:
        with open(with_ext(f, 'in'), 'rb') as h:
            return h.read()
    except OSError:
        return b''


def judge(name, f, d, r):
    out = []
    want = read(with_ext(f, 'out'), '')
    got = text(r.stdout)
    err = text(r.stderr)
    if got != want:
        out.append('%s: wrong output\n--- want\n%s--- got\n%s--- stderr\n%s' % (name, want, got, err))
    if r.returncode != d['exit']:
        out.append('%s: exit code %s, want %d\n%s' % (name, r.returncode, d['exit'], err))
    for e in d['expect']:
        if e not in err:
            out.append('%s: stderr doesn\'t contain `%s`:\n%s' % (name, e, err))
    return out


# ---------- the tests ----------

def run_all(extra, where=None, env=None):
    t = tmp(where or ('noopt' if extra else 'opt'))

    def one(case):
        name, f = case
        d = directives(read(f))
        exe = os.path.join(t, name)
        b = build(f, exe, d['flags'] + extra, env)
        if b.returncode != 0:
            return ['%s: didn\'t compile:\n%s' % (name, text(b.stderr))]
        r = subprocess.run([exe] + d['args'], input=stdin_of(f), capture_output=True)
        return judge(name, f, d, r)
    parallel(cases(os.path.join(HERE, 'cases')), one)


def programs_run():
    run_all([])


def programs_run_without_optimizer():
    """The simple backend has to agree with the optimizer on every program."""
    run_all(['--no-opt'])


def programs_run_with_memory_checked():
    """Every case built with CORFLI_CHECK_MEMORY=1: freed memory is poisoned
    and never reused, and freeing a block twice or growing a freed one stops
    the program, so a use after free shows up instead of passing by luck."""
    run_all([], 'checked', dict(os.environ, CORFLI_CHECK_MEMORY='1'))


def obfuscated_programs_run():
    """`corfli build -b<1..6>`: the program runs and prints exactly the same,
    but the binary is encrypted on disk (no plaintext strings), and at the
    strongest level a tampered binary fails instead of revealing anything."""
    t = tmp('obf')
    d = os.path.join(HERE, 'cases')
    xe = '.exe' if os.name == 'nt' else ''
    probe = build(os.path.join(d, 'hello.cfl'), os.path.join(t, 'probe'), ['-b1'])
    if probe.returncode != 0 and b"aren't in this corfli" in probe.stderr:
        return 'skipped: this compiler has no -b'
    failures = []
    for name in ['hello', 'lists', 'structs', 'strings', 'doubles', 'math']:
        f = os.path.join(d, name + '.cfl')
        want = read(with_ext(f, 'out'), '')
        for level in range(1, 8):
            exe = os.path.join(t, '%s-b%d' % (name, level))
            b = build(f, exe, ['-b%d' % level])
            if b.returncode != 0:
                failures.append('%s -b%d: didn\'t compile:\n%s' % (name, level, text(b.stderr)))
                continue
            r = subprocess.run([exe + xe], capture_output=True)
            if text(r.stdout) != want or r.returncode != 0:
                failures.append('%s -b%d: wrong output (exit %s)\n--- want\n%s--- got\n%s' % (name, level, r.returncode, want, text(r.stdout)))
    check(not failures, '\n' + '\n'.join(failures))
    # the plaintext string shows only when obfuscation is off
    hello = os.path.join(d, 'hello.cfl')
    plain = os.path.join(t, 'hello-plain')
    check(build(hello, plain).returncode == 0, 'plain hello didn\'t build')
    check(b'hello, world' in open(plain + xe, 'rb').read(), 'the plain build should contain the string')
    for level in range(1, 8):
        exe = os.path.join(t, 'hello-hide-b%d' % level)
        check(build(hello, exe, ['-b%d' % level]).returncode == 0, '-b%d hello didn\'t build' % level)
        check(b'hello, world' not in open(exe + xe, 'rb').read(), '-b%d left the string in the clear' % level)
    # levels 6 and 7 bind the key to the image: flip one byte and it decrypts
    # to garbage rather than running
    src = os.path.join(d, 'structs.cfl')
    for level in (6, 7):
        exe = os.path.join(t, 'tamper-b%d' % level)
        check(build(src, exe, ['-b%d' % level]).returncode == 0, '-b%d structs didn\'t build' % level)
        good = subprocess.run([exe + xe], capture_output=True)
        check(good.returncode == 0 and good.stdout, 'the -b%d build didn\'t run' % level)
        data = bytearray(open(exe + xe, 'rb').read())
        data[len(data) // 4] ^= 0xff
        bad_exe = os.path.join(t, 'tamper-b%d-bad%s' % (level, xe))
        with open(bad_exe, 'wb') as h:
            h.write(data)
        os.chmod(bad_exe, 0o755)
        bad = subprocess.run([bad_exe], capture_output=True)
        check(not (bad.returncode == 0 and bad.stdout == good.stdout), 'a tampered level-%d binary still ran correctly' % level)


def programs_build_for_windows():
    t = tmp('win-build')

    def one(case):
        name, f = case
        d = directives(read(f))
        b = build(f, os.path.join(t, name + '.exe'), d['flags'] + ['-w'])
        return [] if b.returncode == 0 else ['%s: %s' % (name, text(b.stderr))]
    parallel(cases(os.path.join(HERE, 'cases')), one)


def programs_run_on_windows():
    """Runs the Windows builds too, when CORFLI_WINE names a Wine to run them
    with (like CORFLI_WINE=wine python3 tests/run.py ...). CORFLI_WINE_TARGET
    picks the Windows target (windows, windows32 or windows-arm)."""
    wine = os.environ.get('CORFLI_WINE')
    if not wine:
        return 'skipped: CORFLI_WINE isn\'t set'
    target = os.environ.get('CORFLI_WINE_TARGET', 'windows')
    t = tmp('wine-' + target)
    env = dict(os.environ, WINEDEBUG='-all', LC_ALL='C.UTF-8')

    def one(case):
        name, f = case
        d = directives(read(f))
        if d['linux_only']:
            return []
        exe = os.path.join(t, name + '.exe')
        b = build(f, exe, d['flags'] + ['-t', target])
        if b.returncode != 0:
            return ['%s: didn\'t compile:\n%s' % (name, text(b.stderr))]
        r = subprocess.run([wine, exe] + d['args'], input=stdin_of(f), capture_output=True, env=env)
        return judge(name, f, d, r)
    parallel(cases(os.path.join(HERE, 'cases')), one)


def programs_run_as(var, target, what):
    """Every case built with -t TARGET, with and without the optimizer, when
    VAR is set. It needs a computer that runs such programs (for ARM: an ARM
    one, or qemu-user with binfmt_misc, which runs them directly)."""
    if not os.environ.get(var):
        return 'skipped: %s isn\'t set' % var
    run_all(['-t', target], target + '-opt')
    run_all(['-t', target, '--no-opt'], target + '-noopt')


def modules_run_as(var, target):
    """Every module's example built with -t TARGET, when VAR is set: it
    prints what tests/modules/NAME.out says (with and without -d)."""
    if not os.environ.get(var):
        return 'skipped: %s isn\'t set' % var
    d = os.path.join(TMP, 'mods-' + target)
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    check(corfli(['new', 'shop'], d).returncode == 0, 'new shop failed')
    p = os.path.join(d, 'shop')
    mods = os.path.join(HERE, 'modules')
    names = sorted(set(os.path.splitext(f)[0] for f in os.listdir(mods)))
    for name in names:
        if not os.path.isdir(os.path.join(p, 'modules', name)):
            r = corfli(['add', name], p)
            check(r.returncode == 0, 'add %s: %s' % (name, text(r.stderr)))
    jobs = []
    for name in names:
        example = 'modules/%s/example.cfl' % name
        # a module whose example opens a window has a test of its own
        own = os.path.join(mods, name + '.cfl')
        if os.path.isfile(own):
            example = '%s_test.cfl' % name
            shutil.copy(own, os.path.join(p, example))
        jobs.append((name, example))

    # (one module's two builds one after the other: an example may write
    # and delete files where it runs)
    def one(job):
        name, example = job
        out = []
        for flags in ([], ['-d']):
            exe = os.path.join(p, 'out', '%s-%s%s' % (target, name, ''.join(flags)))
            b = corfli(['build', example, '-t', target, '-o', exe] + flags, p)
            if b.returncode != 0:
                out.append('%s %s: didn\'t compile:\n%s' % (name, flags, text(b.stderr)))
                continue
            r = subprocess.run([exe], capture_output=True, cwd=p)
            want = read(os.path.join(mods, name + '.out'))
            if text(r.stdout) != want or r.returncode != 0:
                out.append('%s %s: exit %s\n--- want\n%s--- got\n%s--- stderr\n%s' % (name, flags, r.returncode, want, text(r.stdout), text(r.stderr)))
        return out
    parallel(jobs, one)


def programs_run_as_x86():
    """Every case as a 32-bit x86 program (-t linux32), CORFLI_X86=1."""
    return programs_run_as('CORFLI_X86', 'linux32', 'x86')


def modules_run_as_x86():
    """Every module's example as a 32-bit x86 program, CORFLI_X86=1."""
    return modules_run_as('CORFLI_X86', 'linux32')


def programs_run_as_arm64():
    """Every case as an ARM64 program (-t arm64), CORFLI_ARM64=1."""
    return programs_run_as('CORFLI_ARM64', 'arm64', 'arm64')


def modules_run_as_arm64():
    """Every module's example as an ARM64 program, CORFLI_ARM64=1."""
    return modules_run_as('CORFLI_ARM64', 'arm64')


def programs_run_as_arm32():
    """Every case as a 32-bit ARM program (-t arm32), CORFLI_ARM32=1."""
    return programs_run_as('CORFLI_ARM32', 'arm32', 'arm32')


def modules_run_as_arm32():
    """Every module's example as a 32-bit ARM program, CORFLI_ARM32=1."""
    return modules_run_as('CORFLI_ARM32', 'arm32')


def errors_are_reported():
    t = tmp('errors')

    def one(case):
        name, f = case
        d = directives(read(f))
        if not d['expect']:
            return ['%s has no // expect: line' % name]
        b = build(f, os.path.join(t, name))
        err = text(b.stderr)
        if b.returncode == 0:
            return ['%s: compiled, but shouldn\'t have' % name]
        return ['%s: error output doesn\'t contain `%s`:\n%s' % (name, e, err) for e in d['expect'] if e not in err]
    parallel(cases(os.path.join(HERE, 'errors')), one)


def hello_world_is_tiny():
    t = tmp('size')
    f = os.path.join(HERE, 'cases', 'hello.cfl')
    linux = os.path.join(t, 'hello-size')
    check(build(f, linux, ['-l']).returncode == 0, 'hello didn\'t build')
    n = os.path.getsize(linux)
    check(n < 300, 'Linux hello world is %d bytes' % n)
    win = os.path.join(t, 'hello-size.exe')
    check(build(f, win, ['-w']).returncode == 0, 'hello.exe didn\'t build')
    n = os.path.getsize(win)
    check(n <= 1024, 'Windows hello world is %d bytes' % n)


def windows_output_gets_exe():
    """A Windows program named without an extension gets .exe (Windows only
    runs it by name with one); other names are kept as given."""
    t = os.path.join(TMP, 'exe-name')
    shutil.rmtree(t, ignore_errors=True)
    os.makedirs(t)
    f = os.path.join(HERE, 'cases', 'hello.cfl')
    check(build(f, os.path.join(t, 'plain'), ['-w']).returncode == 0, 'plain didn\'t build')
    check(os.path.isfile(os.path.join(t, 'plain.exe')) and not os.path.exists(os.path.join(t, 'plain')), 'plain didn\'t get .exe')
    check(build(f, os.path.join(t, 'given.bin'), ['-w']).returncode == 0, 'given.bin didn\'t build')
    check(os.path.isfile(os.path.join(t, 'given.bin')), 'given.bin isn\'t there')
    check(build(f, os.path.join(t, 'linux'), ['-l']).returncode == 0, 'linux didn\'t build')
    check(os.path.isfile(os.path.join(t, 'linux')) and not os.path.exists(os.path.join(t, 'linux.exe')), 'the Linux build got .exe')


def handheld_build_next_to_plain():
    """`build -t handheld` after a plain build: the app folder goes in
    out/handheld/, apart from the plain build's out/NAME; a folder where
    the program's file goes is named in the error."""
    t = os.path.join(TMP, 'handheld')
    shutil.rmtree(t, ignore_errors=True)
    os.makedirs(t)
    check(corfli(['new', 'hh'], cwd=t).returncode == 0, 'new didn\'t work')
    p = os.path.join(t, 'hh')
    check(corfli(['build'], cwd=p).returncode == 0, 'the plain build failed')
    r = corfli(['build', '-t', 'handheld'], cwd=p)
    check(r.returncode == 0, 'the handheld build failed: ' + text(r.stderr))
    check(os.path.isfile(os.path.join(p, 'out', 'hh')), 'the plain build\'s file is gone')
    check(os.path.isfile(os.path.join(p, 'out', 'handheld', 'hh', 'hh')), 'no out/handheld/hh/hh')
    os.remove(os.path.join(p, 'out', 'hh'))
    os.makedirs(os.path.join(p, 'out', 'hh'))
    r = corfli(['build'], cwd=p)
    check(r.returncode != 0 and 'a folder of that name' in text(r.stderr), 'a folder in the way: ' + text(r.stderr))


def programs_run_as_wasm():
    """Every case runs as WebAssembly too (under Node) and prints what the
    native program prints: see tests/wasm.py. Skipped where there's no Node."""
    if shutil.which('node') is None:
        return 'skipped: no node here'
    out = subprocess.run([sys.executable, os.path.join(HERE, 'wasm.py'), CORFLI], capture_output=True)
    check(out.returncode == 0, 'wasm cases:\n' + text(out.stdout) + text(out.stderr))


def code_is_formatted():
    for d in (os.path.join(HERE, 'cases'), os.path.join(ROOT, 'examples')):
        out = corfli(['fmt', '--check', d])
        check(out.returncode == 0, 'corfli fmt --check %s:\n%s' % (d, text(out.stderr)))


def help_lists_everything():
    short = text(corfli([]).stdout)
    check(short.startswith('Usage: corfli'), short)
    # every command shows in the short text too
    for want in ['new <name>', 'build', 'run', 'check', 'test', 'fmt', 'fix', 'add <module>', 'remove <name>', 'search <word>', 'update', 'clean']:
        check('  %s ' % want in short, 'corfli alone doesn\'t list %s' % want)
    for args in (['--help'], ['-h'], ['help']):
        out = corfli(args)
        check(out.returncode == 0, 'corfli %s failed' % args)
        long = text(out.stdout)
        for want in ['--debug', '--windows', '--linux', '--target', '--out', '--jobs', '--obfuscate', '--no-opt', '--check', '--version', '-- <args>', 'CORFLI_DUMP', 'CORFLI_JOBS', 'CORFLI_TIME', 'fmt', 'fix', 'add <module>', 'remove <name>', 'fix <module>', 'search <word>', 'update', 'Examples:']:
            check(want in long, 'corfli %s doesn\'t mention %s' % (args, want))


def examples_build():
    t = tmp('examples')
    d = os.path.join(ROOT, 'examples')
    jobs = []
    for name in sorted(os.listdir(d)):
        p = os.path.join(d, name)
        if name.endswith('.cfl') and os.path.isfile(p):
            stem = name[:-4]
            jobs.append((p, '-l', os.path.join(t, 'ex-' + stem)))
            jobs.append((p, '-w', os.path.join(t, 'ex-%s.exe' % stem)))

    def one(job):
        p, flag, out = job
        r = build(p, out, [flag])
        return [] if r.returncode == 0 else ['%s %s:\n%s' % (p, flag, text(r.stderr))]
    parallel(jobs, one)


def fix_writes_and_repairs_corfli_toml():
    d = os.path.join(TMP, 'fixme')
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(os.path.join(d, 'lib'))
    write(os.path.join(d, 'game.cfl'), 'include lib/util.cfl\nprint(twice(2))\n')
    write(os.path.join(d, 'lib', 'util.cfl'), 'fn twice(int n) { return n * 2 }\n')
    toml = os.path.join(d, 'corfli.toml')
    # no corfli.toml: fix makes one, with the file the program starts in
    r = corfli(['fix'], d)
    check(r.returncode == 0, text(r.stderr))
    check(read(toml) == '[project]\nname = "fixme"\nversion = "0.1.0"\nmain = "game.cfl"\n', read(toml))
    r = corfli(['run'], d)
    check(text(r.stdout) == '4\n', text(r.stdout) + text(r.stderr))
    check(corfli(['fix', '--check'], d).returncode == 0, 'fix --check failed on a good corfli.toml')
    # a broken one: --check only says so, fix repairs it
    write(toml, 'name: fixme\nversion = 2\nmain = game.cfl\n')
    r = corfli(['fix', '--check'], d)
    check(r.returncode == 1, 'fix --check gave %s' % r.returncode)
    check(read(toml) == 'name: fixme\nversion = 2\nmain = game.cfl\n', 'fix --check changed corfli.toml')
    check(corfli(['fix'], d).returncode == 0, 'fix failed')
    check(read(toml) == '[project]\nname = "fixme"\nversion = "2.0.0"\nmain = "game.cfl"\n', read(toml))
    # a folder with no code gets no corfli.toml
    empty = os.path.join(TMP, 'fix-empty')
    shutil.rmtree(empty, ignore_errors=True)
    os.makedirs(empty)
    r = corfli(['fix'], empty)
    check(r.returncode != 0 and not os.path.exists(os.path.join(empty, 'corfli.toml')), 'fix made a corfli.toml for no code')


def modules_add_and_run():
    """corfli add: every module that comes with corfli goes into modules/,
    its example prints what tests/modules/NAME.out says (with and without the
    optimizer), a project file finds it with `include modules/NAME`, and
    remove deletes it only while it's as corfli added it."""
    d = os.path.join(TMP, 'mods')
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    check(corfli(['new', 'shop'], d).returncode == 0, 'new shop failed')
    p = os.path.join(d, 'shop')
    listing = text(corfli(['add'], p).stdout)
    names = []
    mods = os.path.join(HERE, 'modules')
    for f in sorted(os.listdir(mods)):
        stem, ext = os.path.splitext(f)
        if ext and ext != '.out':
            continue
        check('  %s ' % stem in listing, 'corfli add doesn\'t list %s:\n%s' % (stem, listing))
        names.append(stem)
    check(len(names) >= 6, str(names))
    for name in names:
        # (a module another one uses came along with that one)
        if not os.path.isdir(os.path.join(p, 'modules', name)):
            r = corfli(['add', name], p)
            check(r.returncode == 0, 'add %s: %s' % (name, text(r.stderr)))
        want = read(os.path.join(mods, name + '.out'))
        example = 'modules/%s/example.cfl' % name
        # a module whose example opens a window has a test of its own
        own = os.path.join(mods, name + '.cfl')
        if os.path.isfile(own):
            for target in ('-l', '-w'):
                r = corfli(['build', example, target, '-o', 'out/example'], p)
                check(r.returncode == 0, '%s example %s: %s' % (name, target, text(r.stderr)))
            example = '%s_test.cfl' % name
            shutil.copy(own, os.path.join(p, example))
        for flags in ([], ['-d']):
            r = corfli(['run', example] + flags, p)
            check(text(r.stdout) == want, '%s %s: %s\n--- got\n%s' % (name, flags, text(r.stderr), text(r.stdout)))
    # added twice: refused, and what's there stays
    check(corfli(['add', 'table'], p).returncode != 0, 'adding table twice worked')
    r = corfli(['add', 'tabel'], p)
    check('did you mean `table`?' in text(r.stderr), text(r.stderr))
    # used from src/, and changed: the change counts, and remove keeps it
    main = os.path.join(p, 'src', 'main.cfl')
    write(main, 'include modules/table\nt := Table(head = ["a", "b"])\nt.add(["x", "1"])\nt.print()\n')
    r = corfli(['run'], p)
    check(text(r.stdout) == 'a  b\n-  -\nx  1\n', text(r.stdout) + text(r.stderr))
    f = os.path.join(p, 'modules', 'table', 'table.cfl')
    write(f, read(f).replace('lines.join("\\n")', 'lines.join("\\n") + "\\n(end)"'))
    r = corfli(['run'], p)
    check(text(r.stdout) == 'a  b\n-  -\nx  1\n(end)\n', text(r.stdout) + text(r.stderr))
    check(corfli(['remove', 'table'], p).returncode != 0, 'remove deleted a changed module')
    check(os.path.isfile(f), 'remove deleted a changed module')
    # fix puts corfli's copy back and keeps the changed one as table.old
    check(corfli(['fix', 'table'], p).returncode == 0, 'fix table failed')
    r = corfli(['run'], p)
    check(text(r.stdout) == 'a  b\n-  -\nx  1\n', text(r.stdout) + text(r.stderr))
    check('(end)' in read(os.path.join(p, 'modules', 'table.old', 'table.cfl')), 'table.old doesn\'t have the change')
    check(corfli(['fix', '--check', 'table'], p).returncode == 0, 'fix --check table failed')
    check(corfli(['remove', 'table'], p).returncode == 0, 'remove table failed')
    check(corfli(['fix', 'table'], p).returncode == 0, 'fix table (after remove) failed')
    # search: alone it explains itself; "" finds every module
    check('corfli search <word>' in text(corfli(['search'], p).stdout), 'search alone doesn\'t explain itself')
    every = text(corfli(['search', ''], p).stdout)
    check(all('  %s ' % n in every for n in names), every)
    tab = text(corfli(['search', 'TAB'], p).stdout)
    check(tab.startswith('  table '), tab)
    check(corfli(['search', 'zzzz'], p).returncode != 0, 'search zzzz found something')
    check(corfli(['remove', 'text'], p).returncode == 0, 'remove text failed')
    check(not os.path.exists(os.path.join(p, 'modules', 'text')), 'remove left modules/text')
    # a module that isn't there says how to get it
    write(main, 'include modules/text\nprint(center("x", 3))\n')
    r = corfli(['run'], p)
    check('corfli add text' in text(r.stderr), text(r.stderr))


def unmade_enum_cases_are_left_out():
    """A case for an enum value the program never makes is left out, with
    what only it calls: a program that makes one kind of part gets that
    part's code only (see prune.cfl)."""
    d = os.path.join(TMP, 'prune')
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    body = ''.join('    x += %d * n %% 7\n' % i for i in range(150))
    lib = 'enum Part { label, button, slider }\n'
    for name in ('label', 'button', 'slider'):
        lib += 'fn draw_%s(int n) -> int {\n    x := 0\n%s    return x\n}\n' % (name, body)
    lib += 'fn draw(Part p) -> int {\n    switch p {\n        case Part.label:\n            return draw_label(1)\n        case Part.button:\n            return draw_button(2)\n        case Part.slider:\n            return draw_slider(3)\n    }\n    return 0\n}\n'
    one = os.path.join(d, 'one.cfl')
    write(one, lib + 'Part[] ps := [Part.button]\nprint(draw(ps[0]), ps[0] == Part.slider)\n')
    every = os.path.join(d, 'all.cfl')
    write(every, lib + 'Part[] ps := [Part.button, Part.slider, Part.label]\nfor p in ps {\n    print(draw(p))\n}\n')
    exe = '.exe' if os.name == 'nt' else ''
    for flags in ([], ['-d']):
        o1, o2 = os.path.join(d, 'one' + exe), os.path.join(d, 'all' + exe)
        check(build(one, o1, flags).returncode == 0, 'one.cfl didn\'t build')
        check(build(every, o2, flags).returncode == 0, 'all.cfl didn\'t build')
        got = text(subprocess.run([o1], capture_output=True).stdout)
        check(got == '447 false\n', got)
        s1, s2 = os.path.getsize(o1), os.path.getsize(o2)
        check(s1 * 2 < s2, '%s: one part %d bytes, all three %d' % (flags, s1, s2))


def neovim_plugin():
    """The Neovim plugin (editors/nvim): indenting gives back every test
    program as corfli fmt lays it out, and formatting, errors and colors
    work. Skipped without Neovim 0.11 or later."""
    try:
        v = subprocess.run(['nvim', '--version'], capture_output=True)
    except OSError:
        return 'skipped: no nvim here'
    first = text(v.stdout).split('\n')[0].strip()
    if first.startswith('NVIM v'):
        first = first[len('NVIM v'):]
    ver = []
    for x in first.split('.')[:2]:
        try:
            ver.append(int(x))
        except ValueError:
            pass
    if len(ver) < 2 or tuple(ver) < (0, 11):
        return 'skipped: nvim older than 0.11'
    files = []
    for d in (os.path.join(HERE, 'cases'), os.path.join(ROOT, 'examples')):
        files += [f for _, f in cases(d)]
    plugin = os.path.join(ROOT, 'editors', 'nvim')
    out = subprocess.run(['nvim', '--headless', '--clean', '--cmd', 'set rtp^=' + plugin, '-c', 'luafile ' + os.path.join(plugin, 'test.lua')],
                         capture_output=True, env=dict(os.environ, CORFLI=CORFLI, FILES='\n'.join(files)))
    t = text(out.stderr) + text(out.stdout)
    check(out.returncode == 0 and 'all good' in t, t)


TESTS = [
    programs_run, programs_run_without_optimizer, obfuscated_programs_run, programs_build_for_windows,
    programs_run_on_windows, programs_run_with_memory_checked, programs_run_as_x86, modules_run_as_x86, programs_run_as_arm64, modules_run_as_arm64, programs_run_as_arm32, modules_run_as_arm32, errors_are_reported, hello_world_is_tiny, windows_output_gets_exe, handheld_build_next_to_plain,
    programs_run_as_wasm, code_is_formatted, help_lists_everything, examples_build,
    fix_writes_and_repairs_corfli_toml, modules_add_and_run, unmade_enum_cases_are_left_out, neovim_plugin,
]


def main():
    global CORFLI, TMP
    if len(sys.argv) < 2:
        print(__doc__.strip())
        sys.exit(2)
    CORFLI = os.path.abspath(sys.argv[1])
    wanted = sys.argv[2:]
    TMP = tempfile.mkdtemp(prefix='corfli-tests-')
    picked = [t for t in TESTS if not wanted or t.__name__ in wanted]
    unknown = [w for w in wanted if w not in [t.__name__ for t in TESTS]]
    if unknown:
        print('no test named ' + ', '.join(unknown))
        sys.exit(2)
    t0 = time.time()
    results = {}

    def run(t):
        start = time.time()
        try:
            note = t()
            return t, ('ok' if note is None else note), None, time.time() - start
        except Fail as e:
            return t, 'FAILED', str(e), time.time() - start
        except Exception:
            return t, 'FAILED', traceback.format_exc(), time.time() - start
    # (each test runs its own cases on every core: the tests one by one)
    failed = 0
    for t in picked:
        t, status, why, secs = run(t)
        results[t.__name__] = status
        print('test %-40s %s (%.1fs)' % (t.__name__, status, secs), flush=True)
        if why is not None:
            failed += 1
            print(why[-6000:], flush=True)
    shutil.rmtree(TMP, ignore_errors=True)
    print('\n%d passed, %d failed (%.1fs)' % (len(picked) - failed, failed, time.time() - t0))
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()

#!/usr/bin/env python3
"""Builds the Corfli website from docs/*.md and site/*.md.

    python3 site/build.py [--out DIR] [--base URL] [--downloads DIR] [--check CORFLI]

--check compiles every ```corfli example with the given corfli binary, runs
the ones followed by an ```output block and compares what they print.
```corfli-error examples must fail to compile; ```corfli-part is not checked.
"""
import argparse
import textwrap
import hashlib
import html
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SITE = os.path.join(ROOT, 'site')
DOCS = os.path.join(ROOT, 'docs')

NAV = [
    ('Start', [('start', 'Getting started'), ('tool', 'The corfli tool'), ('obfuscate', 'Obfuscation')]),
    ('Language', [
        ('basics', 'Basics'), ('variables', 'Variables'), ('types', 'Types'),
        ('operators', 'Operators'), ('strings', 'Strings'), ('lists', 'Lists'), ('maps', 'Maps'),
        ('structs', 'Structs'),
        ('control-flow', 'Control flow'), ('switch', 'switch'),
        ('functions', 'Functions'), ('files', 'Files'), ('modules', 'Modules'), ('corinst', 'Installers'),
        ('gui', 'Windows and buttons'), ('network', 'Networking'), ('input', 'Input'),
        ('file-io', 'Reading and writing files'), ('term', 'Running commands'),
        ('tasks', 'Tasks and wait'), ('threads', 'Threads'), ('timer', 'Timing code'),
        ('errors', 'Errors'), ('system', 'Talking to the system'), ('wasm', 'WebAssembly'), ('games', 'Games'),
    ]),
    ('Project', [('status', 'Status')]),
]
DOC_SLUGS = [s for _, items in NAV for s, _ in items]


def doc_url(slug):
    return '/docs/' if slug == 'start' else f'/docs/{slug}/'


def link(url):
    if re.match(r'^(https?:|/|#|mailto:)', url):
        return url
    slug, _, anchor = url.partition('#')
    if slug in DOC_SLUGS:
        return doc_url(slug) + (f'#{anchor}' if anchor else '')
    if slug == 'download':
        return '/download/' + (f'#{anchor}' if anchor else '')
    return url


def slugify(text):
    text = re.sub(r"[`'’]", '', text).lower()
    return re.sub(r'[^a-z0-9֐-׿]+', '-', text).strip('-')


# ---------- highlighting ----------

KEYWORDS = set('fn glob priv include const if else while for in to break continue '
               'return switch case default fallthrough true false and or not mut unsigned async await struct enum'.split())
TYPES = set('int byte bool char string double float address'.split())
BUILTINS = set('print input exit wait clock term timer assert key random seed clear cursor color hide_cursor show_cursor read_file write_file append_file file_exists delete_file sqrt abs floor ceil round min max sin cos tan atan atan2 exp log log2 log10 pow'.split())
MEMBERS = set('address destroy len secret done upper lower trim contains starts_with ends_with find replace repeat add pop clear split words lines chars is_int insert remove sort sort_by join slice reverse shuffle is_double'.split())
TOKEN = re.compile(r'''
    (?P<raw>r"[^"\n]*")
  | (?P<str>"(?:\\.|[^"\\\n])*")
  | (?P<chr>'(?:\\.|[^'\\\n])+')
  | (?P<ty2>\bint\.(?:short|long)\b)
  | (?P<num>\b(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|0[oO][0-7_]+|[0-9][0-9_]*)\b)
  | (?P<id>[^\W\d][\w]*)
''', re.X)


def span(cls, text):
    return f'<span class="{cls}">{html.escape(text, quote=False)}</span>'


def string_end(code, i):
    """Where the string that opens at code[i] (a ") ends: after its closing
    quote. Strings inside its {expressions} are stepped over."""
    j, depth = i + 1, 0
    while j < len(code) and code[j] != '\n':
        c = code[j]
        if c == '\\':
            j += 2
            continue
        if depth == 0 and (code.startswith('{{', j) or code.startswith('}}', j)):
            j += 2
            continue
        if c == '{':
            depth += 1
        elif c == '}' and depth:
            depth -= 1
        elif c == '"':
            if depth == 0:
                return j + 1
            j = string_end(code, j)
            continue
        j += 1
    return j


def hl_string(s):
    """A string literal, with its {expressions} highlighted as code."""
    out, buf, i = [], '', 0
    while i < len(s):
        if s.startswith('{{', i) or s.startswith('}}', i) or s[i] == '\\':
            n = 2 if s[i] != '\\' or i + 1 < len(s) else 1
            buf += s[i:i + n]
            i += n
            continue
        if s[i] == '{':
            depth, j = 1, i + 1
            while j < len(s) and depth:
                if s[j] == '"':
                    j = string_end(s, j)
                    continue
                depth += {'{': 1, '}': -1}.get(s[j], 0)
                j += 1
            out.append(span('s', buf))
            buf = ''
            if depth:
                # never closed: shown as it is, nothing dropped
                out.append(span('i', '{') + hl_corfli(s[i + 1:j]))
            else:
                out.append(span('i', '{') + hl_corfli(s[i + 1:j - 1]) + span('i', '}'))
            i = j
            continue
        buf += s[i]
        i += 1
    out.append(span('s', buf))
    return ''.join(out)


def hl_corfli(code):
    out, i, prev = [], 0, ''
    while i < len(code):
        if code.startswith('//', i):
            j = code.find('\n', i)
            j = len(code) if j < 0 else j
            out.append(span('c', code[i:j]))
            i = j
            continue
        if code.startswith('/*', i):
            depth, j = 1, i + 2
            while j < len(code) and depth:
                if code.startswith('/*', j):
                    depth, j = depth + 1, j + 2
                elif code.startswith('*/', j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            out.append(span('c', code[i:j]))
            i = j
            continue
        if code[i] == '"':
            j = string_end(code, i)
            out.append(hl_string(code[i:j]))
            prev = '"'
            i = j
            continue
        m = TOKEN.match(code, i)
        if not m:
            out.append(html.escape(code[i], quote=False))
            prev = code[i] if not code[i].isspace() else prev
            i += 1
            continue
        kind, text = m.lastgroup, m.group()
        if kind in ('raw', 'chr'):
            out.append(span('s', text))
        elif kind == 'str':
            out.append(hl_string(text))
        elif kind == 'ty2':
            out.append(span('t', text))
        elif kind == 'num':
            out.append(span('n', text))
        elif prev == '.' and text in MEMBERS:
            out.append(span('b', text))
        elif text in KEYWORDS:
            out.append(span('k', text))
        elif text in TYPES:
            out.append(span('t', text))
        elif text in BUILTINS:
            out.append(span('b', text))
        else:
            out.append(html.escape(text, quote=False))
        prev = text
        i = m.end()
    return ''.join(out)


def hl_sh(code):
    lines = []
    for line in code.split('\n'):
        if line.startswith('$ '):
            lines.append(span('p', '$') + ' ' + html.escape(line[2:], quote=False))
        else:
            lines.append(span('o', line))
    return '\n'.join(lines)


# ---------- modules ----------

MODULES = os.path.join(ROOT, 'modules')


def module_list():
    """Each module: name, one-line description, files (its own first, then
    the example, then the rest), and the modules it includes."""
    mods = []
    for name in sorted(os.listdir(MODULES)):
        d = os.path.join(MODULES, name)
        main = os.path.join(d, f'{name}.cfl')
        if not os.path.isfile(main):
            continue
        files = [f'{name}.cfl']
        if os.path.isfile(os.path.join(d, 'example.cfl')):
            files.append('example.cfl')
        files += sorted(f for f in os.listdir(d) if f.endswith('.cfl') and f not in files)
        texts = {}
        for f in files:
            with open(os.path.join(d, f), encoding='utf-8') as fh:
                texts[f] = fh.read()
        first = texts[files[0]].split('\n', 1)[0].lstrip('/').strip()
        about = first.split(': ', 1)[1] if ': ' in first else first
        needs = sorted({m for t in texts.values() for m in re.findall(r'^include \.\./(\w+)/', t, re.M)} - {name})
        mods.append({'name': name, 'about': about.rstrip('.'), 'files': files, 'texts': texts, 'needs': needs})
    return mods


def head_comment(text):
    """The comment block a file starts with, without its // marks."""
    lines = []
    for line in text.split('\n'):
        if not line.startswith('//'):
            break
        lines.append(line[3:] if line.startswith('// ') else line[2:])
    return '\n'.join(lines).strip('\n')


def signatures(text):
    """The structs, enums and functions a file defines, as written."""
    out = []
    for m in re.finditer(r'^(?:glob |priv |async )*(?:fn|struct|enum) [^\n{]*', text, re.M):
        line = m.group(0).rstrip()
        if line.startswith('priv '):
            continue
        out.append((text.count('\n', 0, m.start()) + 1, line))
    return out


def numbered(code):
    """Highlighted code with line numbers (each line can be linked to)."""
    lines = hl_lines(code.rstrip('\n'))
    width = len(str(len(lines)))
    rows = ''.join(f'<a id="L{i}" href="#L{i}">{str(i).rjust(width)}</a>  {line}\n' for i, line in enumerate(lines, 1))
    return f'<pre class="code src"><code>{rows}</code></pre>'


def hl_lines(code):
    """hl_corfli, cut into lines: a span that runs over a line break is
    closed at its end and opened again on the next line."""
    out, open_tags = [], []
    for line in hl_corfli(code).split('\n'):
        start = ''.join(open_tags)
        for tag in re.findall(r'<span class="[^"]*">|</span>', line):
            if tag == '</span>':
                if open_tags:
                    open_tags.pop()
            else:
                open_tags.append(tag)
        out.append(start + line + '</span>' * len(open_tags))
    return out


def module_side(mods, active, active_file=None):
    links = ''.join(f'<li><a href="/modules/{m["name"]}/"{" aria-current=page" if m["name"] == active and not active_file else ""}>{m["name"]}</a></li>' for m in mods)
    parts = [f'<p class="group">Modules</p><ul>{links}</ul>']
    cur = next((m for m in mods if m['name'] == active), None)
    if cur:
        files = ''.join(f'<li><a href="/modules/{active}/{f[:-4]}/"{" aria-current=page" if f == active_file else ""}>{f}</a></li>' for f in cur['files'])
        parts.append(f'<p class="group">Files of {active}</p><ul>{files}</ul>')
    links = ''.join(parts)
    return f'<nav class="side">{links}</nav><details class="toc"><summary>Modules</summary>{links}</details>'


def build_modules(out):
    mods = module_list()
    esc = lambda t: html.escape(t, quote=False)
    # the list
    rows = ''.join(
        f'<tr><td><a href="/modules/{m["name"]}/"><code>{m["name"]}</code></a></td><td>{esc(m["about"])}</td>'
        f'<td class="num">{sum(t.count(chr(10)) for t in m["texts"].values())}</td></tr>' for m in mods)
    body = (f'<h1>Modules</h1><p>A module is Corfli code for a common job. <code>corfli add</code> copies one into your '
            f'project, and from then on it\'s yours to read and change. Here is every module that comes with corfli: '
            f'what it\'s for, its example, and all of its source.</p>'
            f'<pre class="code sh"><code>{hl_sh("$ corfli add table")}</code></pre>'
            f'<table><thead><tr><th>module</th><th>for</th><th class="num">lines</th></tr></thead><tbody>{rows}</tbody></table>'
            f'<p>How modules work, and how to make your own: <a href="/docs/modules/">Modules</a> in the docs.</p>')
    content = f'<div class="docs">{module_side(mods, None)}<main class="content">{body}</main></div>'
    write(out, 'modules/index.html', shell('Modules', content, 'Every module that comes with corfli: what it is for, its example and its source.', 'is-docs'))
    for m in mods:
        name = m['name']
        main_text = m['texts'][m['files'][0]]
        body = f'<h1>{name}</h1><p>{esc(m["about"][0].upper() + m["about"][1:])}.</p>'
        body += f'<pre class="code sh"><code>{hl_sh("$ corfli add " + name)}</code></pre>'
        body += f'<pre class="code"><code>{hl_corfli("include modules/" + name)}</code></pre>'
        if m['needs']:
            uses = ', '.join(f'<a href="/modules/{n}/"><code>{n}</code></a>' for n in m['needs'])
            body += f'<p>It uses {uses}, which <code>corfli add {name}</code> brings along.</p>'
        about = head_comment(main_text)
        about = textwrap.dedent(about.split('\n', 1)[1]).strip('\n') if '\n' in about else ''
        if about:
            body += f'<h2 id="whats-in-it">What\'s in it</h2><pre class="code text"><code>{esc(about)}</code></pre>'
        if 'example.cfl' in m['texts']:
            body += f'<h2 id="example">Example</h2><p><code>modules/{name}/example.cfl</code>, run with <code>corfli run modules/{name}/example.cfl</code>:</p>'
            body += code_block('corfli', m['texts']['example.cfl'].rstrip('\n'))
            want = os.path.join(ROOT, 'tests', 'modules', f'{name}.out')
            own = os.path.join(ROOT, 'tests', 'modules', f'{name}.cfl')
            if os.path.isfile(want) and not os.path.isfile(own):
                with open(want, encoding='utf-8') as fh:
                    body += code_block('output', fh.read().rstrip('\n'))
        frows = ''
        for f in m['files']:
            t = m['texts'][f]
            first = head_comment(t).split('\n', 1)[0]
            frows += f'<tr><td><a href="/modules/{name}/{f[:-4]}/"><code>{f}</code></a></td><td>{esc(first)}</td><td class="num">{t.count(chr(10))}</td></tr>'
        body += f'<h2 id="source">Source</h2><table><thead><tr><th>file</th><th></th><th class="num">lines</th></tr></thead><tbody>{frows}</tbody></table>'
        sigs = ''
        for f in m['files']:
            if f == 'example.cfl':
                continue
            items = signatures(m['texts'][f])
            if not items:
                continue
            lines = '\n'.join(f'<a href="/modules/{name}/{f[:-4]}/#L{n}">{hl_corfli(sig)}</a>' for n, sig in items)
            sigs += f'<h3>{f}</h3><pre class="code sigs"><code>{lines}</code></pre>'
        if sigs:
            body += f'<h2 id="everything">Everything it defines</h2><p>Each line leads to where it is in the source.</p>{sigs}'
        content = f'<div class="docs">{module_side(mods, name)}<main class="content">{body}</main></div>'
        write(out, f'modules/{name}/index.html', shell(f'{name} module', content, m['about'], 'is-docs'))
        for f in m['files']:
            t = m['texts'][f]
            fb = (f'<h1><a href="/modules/{name}/">{name}</a> / {f}</h1>'
                  f'<p><code>modules/{name}/{f}</code>, {t.count(chr(10))} lines.</p>{numbered(t)}')
            content = f'<div class="docs">{module_side(mods, name, f)}<main class="content wide">{fb}</main></div>'
            write(out, f'modules/{name}/{f[:-4]}/index.html', shell(f'{name}/{f}', content, f'The source of {f} in the {name} module.', 'is-docs'))
    return len(mods)


# ---------- sandbox ----------

SANDBOX_EXAMPLES = [
    ('Hello', 'name := "world"\nprint("hello, {name}!")\n\nfor i in 1 to 5 {\n    print("{i} squared is {i * i}")\n}\n'),
    ('Lists', 'scores := [70, 95, 82, 58, 91]\nscores.sort()\nprint(scores, scores.sum(), scores.max())\nprint(scores[-1], scores[1:3], 95 in scores)\n\npassed := [s for s in scores if s >= 60]\nprint("{passed.len} of {scores.len} passed: {passed}")\n\nnames := ["noa", "dan", "tal"]\nfor i, name in names {\n    print("{i + 1}. {name.upper()}")\n}\n'),
    ('Structs', 'struct Player {\n    string name\n    int hp := 100\n    int[] hits\n}\n\nfn Player.hurt(mut self, int damage) {\n    self.hp -= damage\n    self.hits.add(damage)\n}\n\nfn Player.alive(self) -> bool {\n    return self.hp > 0\n}\n\nhero := Player(name = "Noa")\nfor damage in [30, 25, 50] {\n    hero.hurt(damage)\n    print("{hero.name} took {damage}: {hero.hp} hp left, alive: {hero.alive()}")\n}\nprint(hero)\n'),
    ('Errors with try', 'fn price(string item) -> int {\n    switch item {\n        case "apple": return 3\n        case "melon": return 12\n    }\n    fail("no price for {item}")\n}\n\nfor item in ["apple", "kiwi", "melon"] {\n    p := try price(item)\n    if p == none {\n        print("{item}: {error()}")\n    } else {\n        print("{item}: {p.value}")\n    }\n}\n\nxs := [1, 2, 3]\nprint((try xs[10]).or(-1), (try int("12x")).or(0))\nprint(xs[10])\n'),
    ('Input: a guessing game', '// type your answers in the output, where the program asks\nsecret := random(1, 100)\ntries := 0\nprint("I\'m thinking of a number from 1 to 100.")\nwhile true {\n    int guess\n    if !input("your guess: ", guess) {\n        break\n    }\n    tries++\n    if guess < secret {\n        print("higher")\n    } else if guess > secret {\n        print("lower")\n    } else {\n        print("yes! {tries} tries")\n        break\n    }\n}\n'),
    ('Tasks', 'async fn cook(string dish, int ms) -> string {\n    print("{dish}: started")\n    wait(ms)\n    print("{dish}: done after {ms} ms")\n    return dish\n}\n\nstart := clock()\nsoup := cook("soup", 900)\nrice := cook("rice", 500)\ntoast := cook("toast", 200)\nprint("all three are cooking at once")\n\nmeal := [await toast, await rice, await soup]\nprint("ready: {meal.join(", ")}, in {(clock() - start) / 1000000} ms")\n'),
    ('A module', 'include modules/table\ninclude modules/text\n\nt := Table(head = ["planet", "moons"])\nt.add(["Earth", "1"])\nt.add(["Mars", "2"])\nt.add(["Jupiter", "95"])\nt.print()\n\nprint(title_case("every module that needs no system calls works here"))\nprint(plural(3, "moon"), "/", center("corfli", 20), "/")\n'),
    ('Colors and the screen', 'fn word(int x, int y) {\n    cursor(4 + x % 30, y)\n    print("corfli ")\n}\n\nclear()\nhide_cursor()\nfor round in 0..40 {\n    color("red")\n    word(round, 2)\n    color("yellow")\n    word(round + 5, 3)\n    color("green")\n    word(round + 10, 4)\n    color("cyan")\n    word(round + 15, 5)\n    color("white", "blue")\n    word(round + 20, 6)\n    color("reset")\n    cursor(0, 9)\n    print("round {round + 1} of 40")\n    wait(60)\n}\nshow_cursor()\n'),
    ('Snake (press keys)', None),
    ('Display: bounce', 'modules/corgame/example.cfl'),
    ('Display: Meteors', 'examples/games/meteors.cfl'),
    ('Display: Mines (mouse)', 'examples/games/mines.cfl'),
    ('Primes', 'fn is_prime(int n) -> bool {\n    if n < 2 { return false }\n    i := 2\n    while i * i <= n {\n        if n % i == 0 { return false }\n        i++\n    }\n    return true\n}\n\nstart := clock()\ncount := 0\nfor n in 0..200000 {\n    if is_prime(n) { count++ }\n}\nprint("{count} primes below 200000, in {(clock() - start) / 1000000} ms")\n'),
]


def build_sandbox(out, wasm):
    """The sandbox page, with the compiler built for the browser (wasm:
    tools/web.sh makes it from compiler/web.cfl). Without that file there's
    no sandbox."""
    if not wasm or not os.path.isfile(wasm):
        return False
    import json
    with open(os.path.join(SITE, 'sandbox.md'), encoding='utf-8') as f:
        intro, title, _ = markdown(f.read())
    with open(os.path.join(ROOT, 'examples', 'snake.cfl'), encoding='utf-8') as f:
        snake = f.read()
    def example(c):
        if c is None:
            return snake
        if c.endswith('.cfl'):
            with open(os.path.join(ROOT, c), encoding='utf-8') as f:
                return f.read()
        return c
    data = json.dumps([{'name': n, 'code': example(c)} for n, c in SANDBOX_EXAMPLES]).replace('</', '<\\/')
    body = f"""<main class="sandbox">{intro}
<div class="sb-bar"><button id="sb-run" class="primary">Run</button><button id="sb-stop" disabled>Stop</button>
<label>Example <select id="sb-examples"></select></label><button id="sb-link">Copy link</button><span id="sb-status" role="status"></span></div>
<div class="sb-bar sb-saves"><span>Save as</span><button id="sb-save-cfl">Code (.cfl)</button><button id="sb-save-wasm">WebAssembly (.wasm)</button><button id="sb-save-linux">Linux program</button><button id="sb-save-exe">Windows program (.exe)</button></div>
<div class="sb-panes">
<textarea id="sb-code" spellcheck="false" autocapitalize="off" autocomplete="off" autocorrect="off" aria-label="Corfli code"></textarea>
<div class="sb-right">
<div id="sb-tabs" class="sb-tabs" role="tablist" hidden><button id="sb-tab-out" role="tab" aria-selected="true" type="button">Output</button><button id="sb-tab-show" role="tab" aria-selected="false" type="button">Display</button><button id="sb-full" class="sb-full" type="button">Full screen</button></div>
<div id="sb-out" class="sb-term" tabindex="0" aria-label="What the program prints; type here when it asks" aria-live="polite"></div>
<div id="sb-show" class="sb-show" hidden><div id="sb-stage"></div></div>
</div>
</div>
<h2>What works here</h2>
<p>The whole language: numbers, strings, lists, structs, enums, optionals, <code>switch</code>, functions, <code>try</code>, tasks (<code>async</code>, <code>await</code>, <code>wait</code>), threads, <code>random</code>, <code>clock</code>, files (kept in memory while the page is open), and the modules written in plain Corfli: <code>table</code>, <code>text</code>, <code>csv</code>, <code>config</code>, <code>numbers</code>, <code>stats</code>, <code>hash</code>.</p>
<p>Games and pictures too: a program that opens a window with the <a href="/modules/corgame/"><code>corgame</code></a> module gets a <strong>Display</strong> tab next to <strong>Output</strong>, with what it draws. Click the picture, then use the keys and the mouse; <strong>Full screen</strong> makes it as big as the screen. Try the Bounce or Meteors example.</p>
<p>The output is a small terminal. When the program calls <code>input</code>, type your answer right there and press Enter. When it calls <code>key()</code>, click the output and press keys. <code>clear()</code>, <code>cursor(x, y)</code> and <code>color()</code> draw on a screen of 80 by 24 letters, which is enough for a game: try the Snake example.</p>
<p>Not here: running commands (<code>term</code>), and the modules that talk to the operating system directly (<code>gui</code>, <code>sockets</code>, <code>http</code>, <code>protocols</code>). Using one gives an error that says so.</p>
<p><strong>Save as</strong> gives you the code as a <code>.cfl</code> file, or builds it into a program you keep: a <code>.wasm</code> module, a Linux program, or a Windows <code>.exe</code>. They are built right here in the page by the same compiler, and are the files <code>corfli build</code> would write. A program that draws with <code>corgame</code> opens a real window when built for Linux or Windows.</p>
<p>This is the same as <code>corfli build --wasm</code> on your own computer: see <a href="/docs/wasm/">WebAssembly</a> in the docs.</p>
<script type="application/json" id="sb-data">{data}</script>
<script src="sandbox.js"></script>
</main>"""
    write(out, 'sandbox/index.html', shell(title, body, 'Write Corfli and run it in the browser: the real compiler, as WebAssembly.', 'is-sandbox'))
    shutil.copy(os.path.join(SITE, 'sandbox.js'), os.path.join(out, 'sandbox', 'sandbox.js'))
    shutil.copy(os.path.join(SITE, 'sandbox-worker.js'), os.path.join(out, 'sandbox', 'sandbox-worker.js'))
    shutil.copy(os.path.join(ROOT, 'compiler', 'wasm_rt.js'), os.path.join(out, 'sandbox', 'runtime.js'))
    shutil.copy(wasm, os.path.join(out, 'sandbox', 'corfli.wasm'))
    return True


# ---------- games ----------

GAMES = [
    ('pong', 'Pong', 'W and S, or the up and down arrows. Space: a new game.'),
    ('breakout', 'Breakout', 'Arrow keys, A and D, or the mouse. Space launches the ball.'),
    ('snake', 'Snake', 'Arrow keys or W A S D. Space starts over.'),
    ('meteors', 'Meteors', 'Arrow keys or A and D. Space starts over.'),
    ('swarm', 'Swarm', 'Arrow keys or A and D. Space shoots, enter starts over.'),
    ('lander', 'Lander', 'Up or W fires the engine, left and right push sideways. Space: next land.'),
    ('runner', 'Runner', 'Space, up or a click jumps (twice in the air). Space starts over.'),
    ('cave', 'Cave', 'Hold space, up or the mouse to rise. Space starts over.'),
    ('mines', 'Mines', 'Click opens a square, F flags the one under the mouse. Space: a new field.'),
    ('maze', 'Maze', 'Arrow keys or W A S D. Space makes another maze.'),
]


def build_games(out, corfli):
    """The games pages: each game in examples/games, built for the web
    with this corfli, running on its page with its source under it."""
    import subprocess
    import tempfile
    if not corfli or not os.path.isfile(corfli):
        return False
    esc = lambda t: html.escape(t, quote=False)
    cards = ''
    for slug, title, keys in GAMES:
        src_path = os.path.join(ROOT, 'examples', 'games', f'{slug}.cfl')
        with open(src_path, encoding='utf-8') as f:
            src = f.read()
        about = head_comment(src).replace('\n', ' ')
        with tempfile.TemporaryDirectory() as tmp:
            r = subprocess.run([corfli, 'build', '--wasm', src_path, '-o', os.path.join(tmp, slug)], capture_output=True, text=True)
            if r.returncode != 0:
                print(f'games: {slug} did not build:\n{r.stderr}')
                return False
            os.makedirs(os.path.join(out, 'games', slug), exist_ok=True)
            shutil.copy(os.path.join(tmp, f'{slug}.wasm'), os.path.join(out, 'games', slug, f'{slug}.wasm'))
            size = os.path.getsize(os.path.join(tmp, f'{slug}.wasm'))
        others = ' '.join(f'<a href="/games/{s}/">{t}</a>' for s, t, _ in GAMES if s != slug)
        body = (f'<main class="page game"><h1>{title}</h1><p>{esc(about)}</p>'
                f'<canvas id="game" data-game="{slug}" data-keys="{esc(keys)}"></canvas>'
                f'<p class="game-bar"><span id="game-note" class="game-note" role="status">Loading…</span>'
                f'<button id="game-full" class="game-full" type="button">Full screen</button></p>'
                f'<p>This is a Corfli program, {src.count(chr(10))} lines, drawn pixel by pixel with the '
                f'<a href="/modules/corgame/"><code>corgame</code></a> module. The same file builds a window on Linux and '
                f'Windows; here it is built with <code>corfli build --wasm</code> into {size} bytes of WebAssembly.</p>'
                f'<p>More: {others}. How to make your own: <a href="/docs/games/">Games</a> in the docs.</p>'
                f'<h2>The whole game</h2>{numbered(src)}'
                f'<script src="/games/runtime.js"></script><script src="/games/games.js"></script></main>')
        write(out, f'games/{slug}/index.html', shell(title, body, about, 'is-game'))
        cards += f'<li><a href="/games/{slug}/"><strong>{title}</strong></a><br>{esc(about)}</li>'
    body = (f'<main class="page"><h1>Games</h1><p>Small games written in Corfli with the '
            f'<a href="/modules/corgame/"><code>corgame</code></a> module. Each is one file of about a hundred lines; '
            f'the same file opens a window on Linux and Windows, and runs here in the page as WebAssembly.</p>'
            f'<ul class="games">{cards}</ul>'
            f'<p>To make one: <a href="/docs/games/">Games</a> in the docs.</p></main>')
    write(out, 'games/index.html', shell('Games', body, 'Small games written in Corfli, running in the page as WebAssembly.', 'is-games'))
    shutil.copy(os.path.join(SITE, 'games.js'), os.path.join(out, 'games', 'games.js'))
    shutil.copy(os.path.join(ROOT, 'compiler', 'wasm_rt.js'), os.path.join(out, 'games', 'runtime.js'))
    return True


# ---------- markdown ----------

def inline(s):
    out = []
    for part in re.split(r'(`[^`]+`)', s):
        if part.startswith('`') and part.endswith('`') and len(part) > 1:
            out.append('<code>' + html.escape(part[1:-1], quote=False) + '</code>')
            continue
        t = html.escape(part, quote=False)
        t = re.sub(r'\*\*(.+?)\*\*', r'<strong>\1</strong>', t)
        t = re.sub(r'\[([^\]]+)\]\(([^)\s]+)\)', lambda m: f'<a href="{link(m.group(2))}">{m.group(1)}</a>', t)
        out.append(t)
    return ''.join(out)


def code_block(lang, code):
    if lang.startswith('corfli'):
        cls = 'code' + (' bad' if lang == 'corfli-error' else '')
        body = hl_corfli(code)
    elif lang == 'sh':
        cls, body = 'code sh', hl_sh(code)
    elif lang == 'output':
        cls, body = 'output', html.escape(code, quote=False)
    else:
        cls, body = 'code text', html.escape(code, quote=False)
    note = '<p class="bad-note">This doesn\'t compile.</p>' if lang == 'corfli-error' else ''
    return f'<pre class="{cls}"><code>{body}</code></pre>{note}'


BLOCK_START = re.compile(r'^(```|#{1,3} |\||- |\d+\. )')


def markdown(text):
    """Returns (html, title, examples). examples = [(lang, code, output or None)]."""
    lines = text.split('\n')
    out, examples, title = [], [], ''
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.startswith('```'):
            lang = line[3:].strip()
            buf = []
            i += 1
            while i < len(lines) and not lines[i].startswith('```'):
                buf.append(lines[i])
                i += 1
            i += 1
            code = '\n'.join(buf)
            out.append(code_block(lang, code))
            if lang.startswith('corfli'):
                expect = None
                j = i
                while j < len(lines) and not lines[j].strip():
                    j += 1
                if j < len(lines) and lines[j].strip() == '```output':
                    k = j + 1
                    obuf = []
                    while k < len(lines) and not lines[k].startswith('```'):
                        obuf.append(lines[k])
                        k += 1
                    expect = '\n'.join(obuf) + '\n'
                examples.append((lang, code, expect))
            continue
        m = re.match(r'^(#{1,3}) (.*)$', line)
        if m:
            level, t = len(m.group(1)), m.group(2).strip()
            if level == 1 and not title:
                title = re.sub('`', '', t)
            out.append(f'<h{level} id="{slugify(t)}">{inline(t)}</h{level}>')
            i += 1
            continue
        if line.startswith('|'):
            rows = []
            while i < len(lines) and lines[i].startswith('|'):
                rows.append([c.strip() for c in lines[i].strip().strip('|').split('|')])
                i += 1
            head, body = rows[0], [r for r in rows[2:]]
            h = ''.join(f'<th>{inline(c)}</th>' for c in head)
            b = ''.join('<tr>' + ''.join(f'<td>{inline(c)}</td>' for c in r) + '</tr>' for r in body)
            thead = f'<thead><tr>{h}</tr></thead>' if any(head) else ''
            out.append(f'<table>{thead}<tbody>{b}</tbody></table>')
            continue
        m = re.match(r'^(- |\d+\. )', line)
        if m:
            ordered = not line.startswith('- ')
            items = []
            while i < len(lines):
                l = lines[i]
                mm = re.match(r'^(- |\d+\. )(.*)$', l)
                if mm and (ordered != (mm.group(1) == '- ')):
                    items.append(mm.group(2))
                elif l.startswith('  ') and items:
                    items[-1] += ' ' + l.strip()
                else:
                    break
                i += 1
            tag = 'ol' if ordered else 'ul'
            out.append(f'<{tag}>' + ''.join(f'<li>{inline(it)}</li>' for it in items) + f'</{tag}>')
            continue
        if not line.strip():
            i += 1
            continue
        para = []
        while i < len(lines) and lines[i].strip() and not BLOCK_START.match(lines[i]):
            para.append(lines[i].strip())
            i += 1
        out.append(f'<p>{inline(" ".join(para))}</p>')
    return '\n'.join(out), title, examples


# ---------- pages ----------

def shell(title, body, desc, cls=''):
    full = 'Corfli' if title == 'Corfli' else f'{title} - Corfli'
    return f'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(full)}</title>
<meta name="description" content="{html.escape(desc)}">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/style.css">
</head>
<body class="{cls}">
<header class="top"><div class="bar">
<a class="brand" href="/">corfli</a>
<nav><a href="/docs/">Docs</a><a href="/modules/">Modules</a><a href="/sandbox/">Sandbox</a><a href="/games/">Games</a><a href="/download/">Download</a><a href="/docs/status/">Status</a></nav>
</div></header>
{body}
<footer class="foot"><div class="bar">Corfli {VERSION}</div></footer>
</body>
</html>
'''


def sidebar(active):
    parts = []
    for group, items in NAV:
        links = ''.join(
            f'<li><a href="{doc_url(s)}"{" aria-current=page" if s == active else ""}>{html.escape(t)}</a></li>'
            for s, t in items)
        parts.append(f'<p class="group">{group}</p><ul>{links}</ul>')
    links = ''.join(parts)
    # the same links twice: a sidebar on wide screens, a fold-out on phones
    return f'<nav class="side">{links}</nav><details class="toc"><summary>Contents</summary>{links}</details>'


def prev_next(slug):
    flat = [(s, t) for _, items in NAV for s, t in items]
    i = [s for s, _ in flat].index(slug)
    left = f'<a href="{doc_url(flat[i - 1][0])}">&larr; {flat[i - 1][1]}</a>' if i > 0 else '<span></span>'
    right = f'<a href="{doc_url(flat[i + 1][0])}">{flat[i + 1][1]} &rarr;</a>' if i + 1 < len(flat) else '<span></span>'
    return f'<div class="pn">{left}{right}</div>'


def first_para(body):
    m = re.search(r'<p>(.*?)</p>', body, re.S)
    return re.sub(r'<[^>]+>', '', m.group(1)) if m else ''


def fill(text, base, downloads):
    text = text.replace('{{base}}', base).replace('{{version}}', VERSION)

    def dl(m):
        kind, name = m.group(1), m.group(2)
        info = downloads.get(name)
        if not info:
            return '?'
        if kind == 'sha':
            return info['sha']
        n = info['size']
        return f'{n / 1048576:.1f} MB' if n >= 1048576 else f'{n / 1024:.0f} KB'
    return re.sub(r'\{\{(sha|size):([^}]+)\}\}', dl, text)


def write(out, rel, content):
    path = os.path.join(out, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'w', encoding='utf-8') as f:
        f.write(content)


def check(corfli, pages):
    failed = 0
    total = 0
    with tempfile.TemporaryDirectory() as tmp:
        for name, examples in pages:
            for n, (lang, code, expect) in enumerate(examples, 1):
                if lang == 'corfli-part':
                    continue
                total += 1
                src = os.path.join(tmp, 'main.cfl')
                exe = os.path.join(tmp, 'prog')
                with open(src, 'w', encoding='utf-8') as f:
                    f.write(code + '\n')
                b = subprocess.run([corfli, 'build', src, '-o', exe], capture_output=True, text=True)
                where = f'{name} example {n} ({code.splitlines()[0]!r})'
                if lang == 'corfli-error':
                    if b.returncode == 0:
                        print(f'FAIL {where}: compiled, but should not')
                        failed += 1
                    continue
                if b.returncode != 0:
                    print(f'FAIL {where}: does not compile\n{b.stderr}')
                    failed += 1
                    continue
                if expect is not None:
                    r = subprocess.run([exe], capture_output=True, text=True, timeout=10, input='')
                    if r.stdout != expect:
                        print(f'FAIL {where}: prints\n{r.stdout}--- instead of\n{expect}---')
                        failed += 1
    print(f'checked {total} examples, {failed} failed')
    return failed == 0


def main():
    global VERSION
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', default=os.path.join(SITE, 'out'))
    ap.add_argument('--base', default='https://corfli.com')
    ap.add_argument('--downloads', help='folder with the files to offer for download')
    ap.add_argument('--check', metavar='CORFLI', help='check the examples with this corfli binary')
    ap.add_argument('--sandbox', metavar='WASM', help='the compiler built for the browser (default: where tools/web.sh puts it)')
    a = ap.parse_args()
    # the version is the compiler's own (compiler/cli.cfl)
    with open(os.path.join(ROOT, 'compiler', 'cli.cfl'), encoding='utf-8') as f:
        VERSION = re.search(r'^const VERSION := "([^"]+)"', f.read(), re.M).group(1)

    downloads = {}
    if a.downloads:
        for name in sorted(os.listdir(a.downloads)):
            p = os.path.join(a.downloads, name)
            with open(p, 'rb') as f:
                data = f.read()
            downloads[name] = {'path': p, 'size': len(data), 'sha': hashlib.sha256(data).hexdigest()}

    if os.path.exists(a.out):
        shutil.rmtree(a.out)
    os.makedirs(a.out)
    checked = []

    for slug in DOC_SLUGS:
        with open(os.path.join(DOCS, f'{slug}.md'), encoding='utf-8') as f:
            body, title, examples = markdown(fill(f.read(), a.base, downloads))
        checked.append((f'docs/{slug}.md', examples))
        content = f'<div class="docs">{sidebar(slug)}<main class="content">{body}{prev_next(slug)}</main></div>'
        rel = 'docs/index.html' if slug == 'start' else f'docs/{slug}/index.html'
        write(a.out, rel, shell(title, content, first_para(body), 'is-docs'))

    for name, rel in [('index', 'index.html'), ('download', 'download/index.html'), ('404', '404.html')]:
        with open(os.path.join(SITE, f'{name}.md'), encoding='utf-8') as f:
            body, title, examples = markdown(fill(f.read(), a.base, downloads))
        checked.append((f'site/{name}.md', examples))
        if name == 'index':
            body = body.replace('<p>', '<p class="lead">', 1)
        write(a.out, rel, shell(title, f'<main class="page">{body}</main>', first_para(body), f'is-{name}'))

    build_modules(a.out)
    wasm = a.sandbox or os.path.join(ROOT, 'target', 'web', 'corfli.wasm')
    if not build_sandbox(a.out, wasm):
        print('no sandbox: the compiler for the browser is missing (sh tools/web.sh builds it)')

    corfli = a.check or os.path.join(ROOT, 'target', 'corfli')
    if not build_games(a.out, corfli):
        print('no games pages: they need a corfli to build the games with (--check CORFLI)')

    for asset in ['style.css', 'favicon.svg']:
        shutil.copy(os.path.join(SITE, asset), os.path.join(a.out, asset))
    if downloads:
        os.makedirs(os.path.join(a.out, 'download'), exist_ok=True)
        for name, info in downloads.items():
            shutil.copy(info['path'], os.path.join(a.out, 'download', name))
        # what installed corfli.exe's look for to update themselves (see
        # installer/setup.cfl): the newest corfli.exe and setup, by SHA-256
        setups = [n for n in downloads if n.endswith('-setup.exe')]
        if 'corfli.exe' in downloads and setups:
            setup = setups[0]
            with open(os.path.join(a.out, 'download', 'latest.txt'), 'w') as f:
                f.write(f"version = {VERSION}\ncorfli.exe = {downloads['corfli.exe']['sha']}\n"
                        f"setup = {setup}\nsetup.sha256 = {downloads[setup]['sha']}\n")

    print(f'wrote {a.out}')
    if a.check and not check(a.check, checked):
        sys.exit(1)


VERSION = ''
if __name__ == '__main__':
    main()

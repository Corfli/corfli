// Builds and runs every program in tests/cases, and checks that every program
// in tests/errors fails to compile with the expected message.
//
// A case is `name.cfl` (or a folder with `main.cfl`) plus:
//   name.out   what it must print        name.in   what it reads
//   // flags: -d       extra build flags (first comment lines of the file)
//   // exit: 1         expected exit code (default 0)
//   // expect: text    text that must appear in stderr
//   // args: a "b c"   arguments to run it with

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn corfli() -> &'static str {
    env!("CARGO_BIN_EXE_corfli")
}

struct Directives {
    flags: Vec<String>,
    exit: i32,
    expect: Vec<String>,
    args: Vec<String>,
}

/// Splits at spaces; "double quotes" keep spaces in, and \" is a quote.
fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'"') => {
                it.next();
                cur.push('"');
                any = true;
            }
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn directives(src: &str) -> Directives {
    let mut d = Directives { flags: vec![], exit: 0, expect: vec![], args: vec![] };
    for line in src.lines() {
        let l = line.trim();
        if let Some(r) = l.strip_prefix("// flags:") {
            d.flags.extend(r.split_whitespace().map(String::from));
        } else if let Some(r) = l.strip_prefix("// exit:") {
            d.exit = r.trim().parse().expect("bad // exit: line");
        } else if let Some(r) = l.strip_prefix("// expect:") {
            d.expect.push(r.trim().to_string());
        } else if let Some(r) = l.strip_prefix("// args:") {
            d.args.extend(split_args(r.trim()));
        } else if !l.starts_with("//") {
            break;
        }
    }
    // a directive further down would be silently ignored
    let header = src.lines().take_while(|l| l.trim().starts_with("//")).count();
    for (n, line) in src.lines().enumerate().skip(header) {
        let l = line.trim();
        for k in ["// flags:", "// exit:", "// expect:", "// args:"] {
            assert!(!l.starts_with(k), "line {}: `{}` only works in the comment lines at the top", n + 1, k);
        }
    }
    d
}

/// (name, entry file) for each case in a folder.
fn cases(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() && p.join("main.cfl").is_file() {
            out.push((p.file_name().unwrap().to_string_lossy().into_owned(), p.join("main.cfl")));
        } else if p.extension().map(|e| e == "cfl").unwrap_or(false) {
            out.push((p.file_stem().unwrap().to_string_lossy().into_owned(), p));
        }
    }
    out
}

fn tmp() -> PathBuf {
    let t = std::env::temp_dir().join(format!("corfli-tests-{}", std::process::id()));
    fs::create_dir_all(&t).unwrap();
    t
}

fn build(file: &Path, out: &Path, flags: &[String]) -> std::process::Output {
    Command::new(corfli()).arg("build").arg(file).arg("-o").arg(out).args(flags).output().unwrap()
}

fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

#[test]
fn programs_run() {
    run_all(&[]);
}

/// The simple backend has to agree with the optimizer on every program.
#[test]
fn programs_run_without_optimizer() {
    run_all(&["--no-opt".to_string()]);
}

fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    needle.len() <= hay.len() && hay.windows(needle.len()).any(|w| w == needle)
}

/// `corfli build -b<1..6>`: the program runs and prints exactly the same, but
/// the binary is encrypted on disk (no plaintext strings), and at the strongest
/// level a tampered binary fails instead of revealing anything. (See obf.rs.)
#[test]
fn obfuscated_programs_run() {
    let t = tmp().join("obf");
    fs::create_dir_all(&t).unwrap();
    let dir = tests_dir().join("cases");
    let mut failures = vec![];
    for name in ["hello", "lists", "structs", "strings", "doubles", "math"] {
        let file = dir.join(format!("{}.cfl", name));
        let want = fs::read_to_string(file.with_extension("out")).unwrap_or_default();
        for level in 1..=6u8 {
            let exe = t.join(format!("{}-b{}", name, level));
            let b = build(&file, &exe, &[format!("-b{}", level)]);
            if !b.status.success() {
                failures.push(format!("{} -b{}: didn't compile:\n{}", name, level, String::from_utf8_lossy(&b.stderr)));
                continue;
            }
            let r = Command::new(&exe).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
            let got = String::from_utf8_lossy(&r.stdout);
            if got != want || !r.status.success() {
                failures.push(format!("{} -b{}: wrong output (exit {:?})\n--- want\n{}--- got\n{}", name, level, r.status.code(), want, got));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));

    // the plaintext string shows only when obfuscation is off.
    let hello = dir.join("hello.cfl");
    let plain = t.join("hello-plain");
    assert!(build(&hello, &plain, &[]).status.success());
    assert!(contains_bytes(&fs::read(&plain).unwrap(), b"hello, world"), "the plain build should contain the string");
    for level in 1..=6u8 {
        let exe = t.join(format!("hello-hide-b{}", level));
        assert!(build(&hello, &exe, &[format!("-b{}", level)]).status.success());
        assert!(!contains_bytes(&fs::read(&exe).unwrap(), b"hello, world"), "-b{} left the string in the clear", level);
    }

    // level 6 binds the key to the image: flip one byte and it decrypts to
    // garbage rather than running.
    let src = dir.join("structs.cfl");
    let exe = t.join("tamper-b6");
    assert!(build(&src, &exe, &["-b6".to_string()]).status.success());
    let good = Command::new(&exe).output().unwrap();
    assert!(good.status.success() && !good.stdout.is_empty());
    let mut bytes = fs::read(&exe).unwrap();
    let at = bytes.len() / 4; // well inside the encrypted code
    bytes[at] ^= 0xff;
    let bad_exe = t.join("tamper-b6-bad");
    fs::write(&bad_exe, &bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bad_exe, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let bad = Command::new(&bad_exe).output().unwrap();
    assert!(!(bad.status.success() && bad.stdout == good.stdout), "a tampered level-6 binary still ran correctly");
}

fn run_all(extra: &[String]) {
    let t = tmp().join(if extra.is_empty() { "opt" } else { "noopt" });
    fs::create_dir_all(&t).unwrap();
    let mut failures = vec![];
    for (name, file) in cases(&tests_dir().join("cases")) {
        let src = fs::read_to_string(&file).unwrap();
        let d = directives(&src);
        let exe = t.join(&name);
        let mut flags = d.flags.clone();
        flags.extend(extra.iter().cloned());
        let b = build(&file, &exe, &flags);
        if !b.status.success() {
            failures.push(format!("{}: didn't compile:\n{}", name, String::from_utf8_lossy(&b.stderr)));
            continue;
        }
        let input = fs::read(file.with_extension("in")).unwrap_or_default();
        let mut child = Command::new(&exe).args(&d.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let r = child.wait_with_output().unwrap();
        let want = fs::read_to_string(file.with_extension("out")).unwrap_or_default();
        let got = String::from_utf8_lossy(&r.stdout);
        let err = String::from_utf8_lossy(&r.stderr);
        if got != want {
            failures.push(format!("{}: wrong output\n--- want\n{}--- got\n{}--- stderr\n{}", name, want, got, err));
        }
        if r.status.code() != Some(d.exit) {
            failures.push(format!("{}: exit code {:?}, want {}\n{}", name, r.status, d.exit, err));
        }
        for e in &d.expect {
            if !err.contains(e.as_str()) {
                failures.push(format!("{}: stderr doesn't contain `{}`:\n{}", name, e, err));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn programs_build_for_windows() {
    let t = tmp();
    let mut failures = vec![];
    for (name, file) in cases(&tests_dir().join("cases")) {
        let d = directives(&fs::read_to_string(&file).unwrap());
        let mut flags = d.flags.clone();
        flags.push("-w".to_string());
        let b = build(&file, &t.join(format!("{}.exe", name)), &flags);
        if !b.status.success() {
            failures.push(format!("{}: {}", name, String::from_utf8_lossy(&b.stderr)));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Runs the Windows builds too, when CORFLI_WINE names a Wine to run them
/// with (like CORFLI_WINE=wine cargo test).
#[test]
fn programs_run_on_windows() {
    let Some(wine) = std::env::var_os("CORFLI_WINE") else { return };
    let t = tmp().join("wine");
    fs::create_dir_all(&t).unwrap();
    let mut failures = vec![];
    for (name, file) in cases(&tests_dir().join("cases")) {
        let src = fs::read_to_string(&file).unwrap();
        let d = directives(&src);
        let exe = t.join(format!("{}.exe", name));
        let mut flags = d.flags.clone();
        flags.push("-w".to_string());
        let b = build(&file, &exe, &flags);
        if !b.status.success() {
            failures.push(format!("{}: didn't compile:\n{}", name, String::from_utf8_lossy(&b.stderr)));
            continue;
        }
        let input = fs::read(file.with_extension("in")).unwrap_or_default();
        let mut child = Command::new(&wine)
            .arg(&exe)
            .args(&d.args)
            .env("WINEDEBUG", "-all")
            // Wine reads non-ASCII arguments by the locale
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let r = child.wait_with_output().unwrap();
        let want = fs::read_to_string(file.with_extension("out")).unwrap_or_default();
        let got = String::from_utf8_lossy(&r.stdout);
        let err = String::from_utf8_lossy(&r.stderr);
        if got != want {
            failures.push(format!("{}: wrong output\n--- want\n{}--- got\n{}--- stderr\n{}", name, want, got, err));
        }
        if r.status.code() != Some(d.exit) {
            failures.push(format!("{}: exit code {:?}, want {}\n{}", name, r.status, d.exit, err));
        }
        for e in &d.expect {
            if !err.contains(e.as_str()) {
                failures.push(format!("{}: stderr doesn't contain `{}`:\n{}", name, e, err));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn errors_are_reported() {
    let t = tmp();
    let mut failures = vec![];
    for (name, file) in cases(&tests_dir().join("errors")) {
        let d = directives(&fs::read_to_string(&file).unwrap());
        assert!(!d.expect.is_empty(), "{} has no // expect: line", name);
        let b = build(&file, &t.join(&name), &[]);
        let err = String::from_utf8_lossy(&b.stderr);
        if b.status.success() {
            failures.push(format!("{}: compiled, but shouldn't have", name));
            continue;
        }
        for e in &d.expect {
            if !err.contains(e.as_str()) {
                failures.push(format!("{}: error output doesn't contain `{}`:\n{}", name, e, err));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn hello_world_is_tiny() {
    let t = tmp();
    let file = tests_dir().join("cases").join("hello.cfl");
    let linux = t.join("hello-size");
    assert!(build(&file, &linux, &["-l".into()]).status.success());
    let n = fs::metadata(&linux).unwrap().len();
    assert!(n < 300, "Linux hello world is {} bytes", n);
    let win = t.join("hello-size.exe");
    assert!(build(&file, &win, &["-w".into()]).status.success());
    let n = fs::metadata(&win).unwrap().len();
    assert!(n <= 1024, "Windows hello world is {} bytes", n);
}

/// A Windows program named without an extension gets .exe (Windows only
/// runs it by name with one); other names are kept as given.
#[test]
fn windows_output_gets_exe() {
    let t = tmp().join("exe-name");
    let _ = fs::remove_dir_all(&t);
    fs::create_dir_all(&t).unwrap();
    let file = tests_dir().join("cases").join("hello.cfl");
    assert!(build(&file, &t.join("plain"), &["-w".into()]).status.success());
    assert!(t.join("plain.exe").is_file() && !t.join("plain").exists());
    assert!(build(&file, &t.join("given.bin"), &["-w".into()]).status.success());
    assert!(t.join("given.bin").is_file());
    assert!(build(&file, &t.join("linux"), &["-l".into()]).status.success());
    assert!(t.join("linux").is_file() && !t.join("linux.exe").exists());
}

/// Every case runs as WebAssembly too (under Node) and prints what the
/// native program prints: see tests/wasm.py. Skipped where there's no
/// Node or Python.
#[test]
fn programs_run_as_wasm() {
    let has = |tool: &str| Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success());
    if !has("node") || !has("python3") {
        eprintln!("no node or python3 here: the wasm cases weren't run");
        return;
    }
    let out = Command::new("python3").arg(tests_dir().join("wasm.py")).arg(corfli()).output().unwrap();
    assert!(out.status.success(), "wasm cases:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[test]
fn code_is_formatted() {
    let root = tests_dir().parent().unwrap().to_path_buf();
    for dir in [tests_dir().join("cases"), root.join("examples")] {
        let out = Command::new(corfli()).arg("fmt").arg("--check").arg(&dir).output().unwrap();
        assert!(out.status.success(), "corfli fmt --check {}:\n{}", dir.display(), String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn help_lists_everything() {
    let short = Command::new(corfli()).output().unwrap();
    let short = String::from_utf8_lossy(&short.stdout);
    assert!(short.starts_with("Usage: corfli"), "{}", short);
    // every command shows in the short text too
    for want in ["new <name>", "build", "run", "check", "test", "fmt", "fix", "add <module>", "remove <name>", "search <word>", "update", "clean"] {
        assert!(short.contains(&format!("  {} ", want)), "corfli alone doesn't list {}", want);
    }
    for args in [&["--help"][..], &["-h"], &["help"]] {
        let out = Command::new(corfli()).args(args).output().unwrap();
        assert!(out.status.success());
        let long = String::from_utf8_lossy(&out.stdout);
        for want in ["--debug", "--windows", "--linux", "--target", "--out", "--jobs", "--obfuscate", "--no-opt", "--check", "--version", "-- <args>", "CORFLI_DUMP", "CORFLI_JOBS", "CORFLI_TIME", "fmt", "fix", "add <module>", "remove <name>", "fix <module>", "search <word>", "update", "Examples:"] {
            assert!(long.contains(want), "corfli {:?} doesn't mention {}", args, want);
        }
    }
}

#[test]
fn examples_build() {
    let t = tmp();
    let dir = tests_dir().parent().unwrap().join("examples");
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().map(|x| x == "cfl").unwrap_or(false) {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            for (flag, out) in [("-l", t.join(format!("ex-{}", name))), ("-w", t.join(format!("ex-{}.exe", name)))] {
                let r = build(&p, &out, &[flag.into()]);
                assert!(r.status.success(), "{} {}:\n{}", p.display(), flag, String::from_utf8_lossy(&r.stderr));
            }
        }
    }
}

#[test]
fn fix_writes_and_repairs_corfli_toml() {
    let d = tmp().join("fixme");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("lib")).unwrap();
    fs::write(d.join("game.cfl"), "include lib/util.cfl\nprint(twice(2))\n").unwrap();
    fs::write(d.join("lib").join("util.cfl"), "fn twice(int n) { return n * 2 }\n").unwrap();
    let run = |args: &[&str]| Command::new(corfli()).args(args).current_dir(&d).output().unwrap();
    // no corfli.toml: fix makes one, with the file the program starts in
    let r = run(&["fix"]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert_eq!(fs::read_to_string(d.join("corfli.toml")).unwrap(), "[project]\nname = \"fixme\"\nversion = \"0.1.0\"\nmain = \"game.cfl\"\n");
    let r = run(&["run"]);
    assert_eq!(String::from_utf8_lossy(&r.stdout), "4\n");
    assert!(run(&["fix", "--check"]).status.success());
    // a broken one: --check only says so, fix repairs it
    fs::write(d.join("corfli.toml"), "name: fixme\nversion = 2\nmain = game.cfl\n").unwrap();
    let r = run(&["fix", "--check"]);
    assert_eq!(r.status.code(), Some(1));
    assert_eq!(fs::read_to_string(d.join("corfli.toml")).unwrap(), "name: fixme\nversion = 2\nmain = game.cfl\n");
    assert!(run(&["fix"]).status.success());
    assert_eq!(fs::read_to_string(d.join("corfli.toml")).unwrap(), "[project]\nname = \"fixme\"\nversion = \"2.0.0\"\nmain = \"game.cfl\"\n");
    // a folder with no code gets no corfli.toml
    let empty = tmp().join("fix-empty");
    let _ = fs::remove_dir_all(&empty);
    fs::create_dir_all(&empty).unwrap();
    let r = Command::new(corfli()).arg("fix").current_dir(&empty).output().unwrap();
    assert!(!r.status.success() && !empty.join("corfli.toml").exists());
}

/// corfli add: every module that comes with corfli goes into modules/, its
/// example prints what tests/modules/NAME.out says (with and without the
/// optimizer), a project file finds it with `include modules/NAME`, and
/// remove deletes it only while it's as corfli added it.
#[test]
fn modules_add_and_run() {
    let d = tmp().join("mods");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let run = |dir: &Path, args: &[&str]| Command::new(corfli()).args(args).current_dir(dir).output().unwrap();
    assert!(run(&d, &["new", "shop"]).status.success());
    let p = d.join("shop");
    let list = String::from_utf8_lossy(&run(&p, &["add"]).stdout).into_owned();
    let mut names = vec![];
    for f in fs::read_dir(tests_dir().join("modules")).unwrap().flatten() {
        if f.path().extension().is_some_and(|x| x != "out") {
            continue;
        }
        let name = f.path().file_stem().unwrap().to_string_lossy().into_owned();
        assert!(list.contains(&format!("  {} ", name)), "corfli add doesn't list {}:\n{}", name, list);
        names.push(name);
    }
    assert!(names.len() >= 6, "{:?}", names);
    for name in &names {
        // (a module another one uses came along with that one)
        if !p.join("modules").join(name).is_dir() {
            let r = run(&p, &["add", name]);
            assert!(r.status.success(), "add {}: {}", name, String::from_utf8_lossy(&r.stderr));
        }
        let want = fs::read_to_string(tests_dir().join("modules").join(format!("{}.out", name))).unwrap();
        let mut example = format!("modules/{}/example.cfl", name);
        // a module whose example opens a window has a test of its own
        let own = tests_dir().join("modules").join(format!("{}.cfl", name));
        if own.is_file() {
            for target in ["-l", "-w"] {
                let r = run(&p, &["build", example.as_str(), target, "-o", "out/example"]);
                assert!(r.status.success(), "{} example {}: {}", name, target, String::from_utf8_lossy(&r.stderr));
            }
            example = format!("{}_test.cfl", name);
            fs::copy(&own, p.join(&example)).unwrap();
        }
        for flags in [&[][..], &["-d"][..]] {
            let r = run(&p, &[&["run", example.as_str()][..], flags].concat());
            assert_eq!(String::from_utf8_lossy(&r.stdout), want, "{} {:?}: {}", name, flags, String::from_utf8_lossy(&r.stderr));
        }
    }
    // added twice: refused, and what's there stays
    assert!(!run(&p, &["add", "table"]).status.success());
    let r = run(&p, &["add", "tabel"]);
    assert!(String::from_utf8_lossy(&r.stderr).contains("did you mean `table`?"));
    // used from src/, and changed: the change counts, and remove keeps it
    fs::write(p.join("src").join("main.cfl"), "include modules/table\nt := Table(head = [\"a\", \"b\"])\nt.add([\"x\", \"1\"])\nt.print()\n").unwrap();
    assert_eq!(String::from_utf8_lossy(&run(&p, &["run"]).stdout), "a  b\n-  -\nx  1\n");
    let file = p.join("modules").join("table").join("table.cfl");
    fs::write(&file, fs::read_to_string(&file).unwrap().replace("lines.join(\"\\n\")", "lines.join(\"\\n\") + \"\\n(end)\"")).unwrap();
    assert_eq!(String::from_utf8_lossy(&run(&p, &["run"]).stdout), "a  b\n-  -\nx  1\n(end)\n");
    assert!(!run(&p, &["remove", "table"]).status.success());
    assert!(file.is_file());
    // fix puts corfli's copy back and keeps the changed one as table.old
    assert!(run(&p, &["fix", "table"]).status.success());
    assert_eq!(String::from_utf8_lossy(&run(&p, &["run"]).stdout), "a  b\n-  -\nx  1\n");
    assert!(fs::read_to_string(p.join("modules").join("table.old").join("table.cfl")).unwrap().contains("(end)"));
    assert!(run(&p, &["fix", "--check", "table"]).status.success());
    assert!(run(&p, &["remove", "table"]).status.success());
    assert!(run(&p, &["fix", "table"]).status.success());
    // search: alone it explains itself; "" finds every module
    assert!(String::from_utf8_lossy(&run(&p, &["search"]).stdout).contains("corfli search <word>"));
    let all = String::from_utf8_lossy(&run(&p, &["search", ""]).stdout).into_owned();
    assert!(names.iter().all(|n| all.contains(&format!("  {} ", n))), "{}", all);
    let tab = String::from_utf8_lossy(&run(&p, &["search", "TAB"]).stdout).into_owned();
    assert!(tab.starts_with("  table "), "{}", tab);
    assert!(!run(&p, &["search", "zzzz"]).status.success());
    assert!(run(&p, &["remove", "text"]).status.success());
    assert!(!p.join("modules").join("text").exists());
    // a module that isn't there says how to get it
    fs::write(p.join("src").join("main.cfl"), "include modules/text\nprint(center(\"x\", 3))\n").unwrap();
    let r = run(&p, &["run"]);
    assert!(String::from_utf8_lossy(&r.stderr).contains("corfli add text"), "{}", String::from_utf8_lossy(&r.stderr));
}

/// A case for an enum value the program never makes is left out, with what
/// only it calls: a program that makes one kind of part gets that part's
/// code only (see prune.rs).
#[test]
fn unmade_enum_cases_are_left_out() {
    let d = tmp().join("prune");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    let body: String = (0..150).map(|i| format!("    x += {} * n % 7\n", i)).collect();
    let mut lib = String::from("enum Part { label, button, slider }\n");
    for name in ["label", "button", "slider"] {
        lib += &format!("fn draw_{}(int n) -> int {{\n    x := 0\n{}    return x\n}}\n", name, body);
    }
    lib += "fn draw(Part p) -> int {\n    switch p {\n        case Part.label:\n            return draw_label(1)\n        case Part.button:\n            return draw_button(2)\n        case Part.slider:\n            return draw_slider(3)\n    }\n    return 0\n}\n";
    let one = d.join("one.cfl");
    fs::write(&one, format!("{}Part[] ps := [Part.button]\nprint(draw(ps[0]), ps[0] == Part.slider)\n", lib)).unwrap();
    let all = d.join("all.cfl");
    fs::write(&all, format!("{}Part[] ps := [Part.button, Part.slider, Part.label]\nfor p in ps {{\n    print(draw(p))\n}}\n", lib)).unwrap();
    for flags in [&[][..], &["-d".to_string()][..]] {
        let (o1, o2) = (d.join("one"), d.join("all"));
        assert!(build(&one, &o1, flags).status.success());
        assert!(build(&all, &o2, flags).status.success());
        assert_eq!(String::from_utf8_lossy(&Command::new(&o1).output().unwrap().stdout), "447 false\n");
        let (s1, s2) = (fs::metadata(&o1).unwrap().len(), fs::metadata(&o2).unwrap().len());
        assert!(s1 * 2 < s2, "{:?}: one part {} bytes, all three {}", flags, s1, s2);
    }
}

/// The Neovim plugin (editors/nvim): indenting gives back every test
/// program as corfli fmt lays it out, and formatting, errors and colors
/// work. Skipped without nvim.
#[test]
fn neovim_plugin() {
    // the plugin needs Neovim 0.11 or later
    let Ok(v) = Command::new("nvim").arg("--version").output() else { return };
    let v = String::from_utf8_lossy(&v.stdout);
    let ver: Vec<u32> = v.lines().next().unwrap_or("").trim_start_matches("NVIM v").split('.').take(2).filter_map(|x| x.parse().ok()).collect();
    if ver.len() < 2 || (ver[0], ver[1]) < (0, 11) {
        return;
    }
    let root = tests_dir().parent().unwrap().to_path_buf();
    let mut files: Vec<String> = vec![];
    for dir in [tests_dir().join("cases"), root.join("examples")] {
        for (_, f) in cases(&dir) {
            files.push(f.to_string_lossy().into_owned());
        }
    }
    let plugin = root.join("editors").join("nvim");
    let out = Command::new("nvim")
        .args(["--headless", "--clean", "--cmd"])
        .arg(format!("set rtp^={}", plugin.display()))
        .arg("-c")
        .arg(format!("luafile {}", plugin.join("test.lua").display()))
        .env("CORFLI", corfli())
        .env("FILES", files.join("\n"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("all good"), "{}", text);
}

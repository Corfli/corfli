// corfli: the build tool. `corfli build` makes a release build; add -d for
// a debug build. Everything (compiler, assembler, linker) is in this binary.

mod ast;
mod check;
mod codegen;
mod diag;
mod doubles;
mod effects;
mod elf;
mod files;
mod keys;
mod emit;
mod flow;
mod fmt;
mod ir;
mod lexer;
mod lir;
mod lists;
mod lower;
mod modules;
mod moves;
mod obf;
mod opt;
mod par;
mod parser;
mod prune;
mod random;
mod pe;
mod regalloc;
mod runtime;
mod strings;
mod structs;
mod system;
mod tasks;
mod term;
mod threads;
mod toml;
mod vector;
mod vfs;
mod wasm;
mod wasm_susp;
#[cfg(target_arch = "wasm32")]
mod web;
mod x86;

use std::collections::HashMap;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;

use codegen::Os;
use diag::{Diag, SourceFile, Style};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
Usage: corfli <command> [options] [file]

Commands:
  new <name>    Create a new project
  build         Build the program
  run           Build and run the program
  check         Check for errors without building
  test          Build and run the programs in tests/
  fmt           Lay out the code the standard way
  fix           Repair corfli.toml, or make one
  add <module>  Add a module to the project (alone: list them)
  remove <name> Remove a module
  search <word> Find modules
  update        Get the newest corfli
  clean         Remove the out folder

Options:
  -d, --debug       Debug build
  -w, --windows     Build a Windows .exe
  -l, --linux       Build a Linux executable
      --wasm        Build a WebAssembly module (runs in browsers and Node)
  -o, --out <path>  Output file
  -b[N], --obfuscate[=N]  Obfuscate the build (N = 1..6, default 3)
      --check       fmt, fix: say what would change, change nothing
  -h, --help        Print help
  -V, --version     Print version
";

/// `corfli --help`: everything, including what USAGE leaves out.
const HELP: &str = "\
The compiler and build tool for Corfli

Usage: corfli <command> [options] [file] [-- args]

Commands:
  new <name>    Create a new project in the folder <name>
  build         Build the program
  run           Build and run the program
  check         Check for errors without building
  test          Build and run the programs in tests/
  fmt           Lay out the code the standard way
  fix           Repair corfli.toml, or make one
  fix <module>  Put back corfli's copy of a module (yours: <module>.old)
  add <module>  Copy a module into modules/ (alone: list the modules)
  remove <name> Delete a module that's as corfli added it
  search <word> Find modules by name or what they do (\"\": all)
  update        Get the newest corfli now (Windows does it by itself too)
  clean         Remove the out folder
  help          Print this help

Without a file, corfli works on the project it's in: it looks for
corfli.toml here and in the folders above, and starts at src/main.cfl.
Name a .cfl file to work on just that. test and fmt also take a folder.

Options:
  -d, --debug          Debug build: builds faster, stops on overflow
                       (goes to out/debug/)
  -w, --windows        Build a Windows .exe (the default on Windows)
  -l, --linux          Build a Linux executable (the default on Linux)
      --wasm           Build a WebAssembly module, name.wasm, and the
                       name.js that runs it (in a browser, or `node name.js`)
  -t, --target <os>    Build for linux, windows or wasm
  -o, --out <path>     Write the program here instead of out/
  -j, --jobs <n>       Build on n threads (default: every core); the
                       program comes out the same either way
  -b[N], --obfuscate[=N]
                       Leave the built program encrypted on disk, with a
                       stub that unpacks it at startup, so a disassembler
                       sees nothing (for crackmes and the like). N picks how
                       hard it is to pick apart, 1 (fastest) to 6 (strongest:
                       the key isn't in the file, and tampering or a debugger
                       makes it decrypt to garbage). Bare -b means 3. Works
                       with build and run.
      --no-opt         Release build without the optimizer, to compare
      --check          fmt, fix: say what would change, change nothing
  -h, --help           Print this help
  -V, --version        Print the version
  -- <args>            run: pass everything after -- to the program

Environment:
  CORFLI_DUMP=1        Print each function's optimized code while
                       building (release builds)
  CORFLI_JOBS=n        The same as -j n
  CORFLI_TIME=1        Print how long each stage of a build takes

Examples:
  corfli new hello            make a project (then cd hello)
  corfli run                  build and run it
  corfli run game.cfl -- 3    run one file and give it the argument 3
  corfli build -w             build out/hello.exe for Windows
  corfli fmt --check          see which files need formatting
  corfli add table            copy the table module into modules/table/,
                              then: include modules/table
";

fn print_help() -> ! {
    print!("corfli {}\n{}", VERSION, HELP);
    process::exit(0);
}

struct Args {
    cmd: String,
    debug: bool,
    no_opt: bool,
    check: bool,
    os: Os,
    /// `--wasm`: a WebAssembly module (and the .js that runs it)
    wasm: bool,
    /// Obfuscation level (`-b<1..6>`); 0 = off.
    obf: u8,
    file: Option<PathBuf>,
    out: Option<PathBuf>,
    name: Option<String>,
    rest: Vec<String>,
}

struct Style2 {
    st: Style,
}

impl Style2 {
    fn green(&self, s: &str) -> String {
        self.st.paint("1;32", s)
    }
    fn red(&self, s: &str) -> String {
        self.st.paint("1;31", s)
    }
}

fn host() -> Os {
    if cfg!(windows) {
        Os::Windows
    } else {
        Os::Linux
    }
}

fn fail(msg: &str) -> ! {
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    eprintln!("{}: {}", st.red("error"), msg);
    process::exit(1);
}

/// Parses an obfuscation level (1-6), or stops with an error.
fn obf_level(s: &str) -> u8 {
    match s.parse::<u8>() {
        Ok(n) if (1..=6).contains(&n) => n,
        _ => fail(&format!("obfuscation level must be 1 to 6, not `{}` (1 = fastest, 6 = strongest)", s)),
    }
}

fn parse_args() -> Args {
    let mut it = std::env::args().skip(1).peekable();
    let mut a = Args { cmd: String::new(), debug: false, no_opt: false, check: false, os: host(), wasm: false, obf: 0, file: None, out: None, name: None, rest: vec![] };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--" => {
                a.rest = it.by_ref().collect();
                break;
            }
            "-h" | "--help" => print_help(),
            "-V" | "--version" => {
                println!("corfli {}", VERSION);
                process::exit(0);
            }
            "-d" | "--debug" => a.debug = true,
            // release build with the simple backend (for comparing backends)
            "--no-opt" => a.no_opt = true,
            "--check" => a.check = true,
            "-w" | "--windows" => a.os = Os::Windows,
            "-l" | "--linux" => a.os = Os::Linux,
            "--wasm" | "-wasm" => a.wasm = true,
            "-t" | "--target" => {
                let v = it.next().unwrap_or_else(|| fail("-t needs a target: linux, windows or wasm"));
                match v.to_ascii_lowercase().as_str() {
                    "linux" => a.os = Os::Linux,
                    "windows" | "win" => a.os = Os::Windows,
                    "wasm" | "web" => a.wasm = true,
                    _ => fail(&format!("unknown target `{}`; use linux, windows or wasm", v)),
                }
            }
            "-o" | "--out" => {
                let v = it.next().unwrap_or_else(|| fail("-o needs a path"));
                a.out = Some(PathBuf::from(v));
            }
            "-j" | "--jobs" => {
                let v = it.next().unwrap_or_else(|| fail("-j needs a number of threads"));
                let n = v.parse::<usize>().ok().filter(|&n| n > 0).unwrap_or_else(|| fail(&format!("-j needs a number of threads, not `{}`", v)));
                par::set_jobs(n);
            }
            // obfuscate the output: -b (level 3), -b6, or -b 6 (see obf.rs)
            "-b" | "--obfuscate" => {
                a.obf = match it.peek() {
                    Some(v) if !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()) => {
                        let v = it.next().unwrap();
                        obf_level(&v)
                    }
                    _ => 3,
                };
            }
            s if s.starts_with("-b") => a.obf = obf_level(&s[2..]),
            s if s.starts_with("--obfuscate=") => a.obf = obf_level(&s["--obfuscate=".len()..]),
            s if s.starts_with('-') => fail(&format!("unknown option `{}` (see corfli --help)", s)),
            s if a.cmd.is_empty() => a.cmd = s.to_string(),
            s if matches!(a.cmd.as_str(), "new" | "add" | "remove" | "search") && a.name.is_none() => a.name = Some(s.to_string()),
            s if a.file.is_none() => a.file = Some(PathBuf::from(s)),
            s => fail(&format!("unexpected `{}` (see corfli --help)", s)),
        }
    }
    a
}

/// `corfli __tokens file`: what the lexer makes of a file, one token a
/// line (to check the compiler written in Corfli, compiler/, against).
fn dump_tokens(path: &str) {
    let hex = |s: &str| s.bytes().map(|b| format!("{:02x}", b)).collect::<String>();
    let text = fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("can't read {}: {}", path, e)));
    let (toks, errs) = lexer::Lexer::new(&text, 0, 0).run();
    for t in &toks {
        let mut line = format!("{}-{} ", t.span.lo, t.span.hi);
        match &t.tok {
            lexer::Tok::Ident(s) => line.push_str(&format!("Ident {}", hex(s))),
            lexer::Tok::Float(s) => line.push_str(&format!("Float {}", hex(s))),
            lexer::Tok::Path(s) => line.push_str(&format!("Path {}", hex(s))),
            lexer::Tok::Int(v) => line.push_str(&format!("Int {}", v)),
            lexer::Tok::Char(v) => line.push_str(&format!("Char {}", v)),
            lexer::Tok::Str(pieces) => {
                line.push_str("Str");
                for p in pieces {
                    match p {
                        lexer::StrPiece::Text(t) => line.push_str(&format!(" T:{}", hex(t))),
                        lexer::StrPiece::Expr(src, at, fmt) => {
                            line.push_str(&format!(" E:{}:{}", at, hex(src)));
                            if let Some(f) = fmt {
                                line.push_str(&format!(":{},{},{},{}", f.align, f.zero, f.width, f.prec.map(|p| p as i32).unwrap_or(-1)));
                            }
                        }
                    }
                }
            }
            other => line.push_str(&format!("{:?}", other)),
        }
        println!("{}", line);
    }
    for e in &errs {
        let sp = e.span.unwrap_or(diag::Span::new(0, 0, 0));
        println!("error {}-{} {}", sp.lo, sp.hi, e.msg);
    }
}

/// `corfli __ast file`: the file as a tree, an item or statement a line
/// (compiler/dump.cfl prints the same from the Corfli-written parser).
mod dump_ast {
    use crate::ast::*;
    use crate::diag::Span;

    fn hex(s: &str) -> String {
        s.bytes().map(|b| format!("{:02x}", b)).collect()
    }
    fn sp(s: Span) -> String {
        format!("{}-{}", s.lo, s.hi)
    }
    fn ty(t: &TypeSyn) -> String {
        format!("(ty {} {})", sp(t.span), hex(&t.text()))
    }
    fn expr(e: &Expr) -> String {
        let at = sp(e.span);
        match &e.kind {
            ExprKind::Int(v) => format!("(int {} {})", at, v),
            ExprKind::Float(t) => format!("(float {} {})", at, hex(t)),
            ExprKind::Char(c) => format!("(char {} {})", at, c),
            ExprKind::Bool(b) => format!("(bool {} {})", at, b),
            ExprKind::Str(parts) => {
                let mut out = format!("(str {}", at);
                for p in parts {
                    match p {
                        StrPart::Text(t) => out.push_str(&format!(" t:{}", hex(t))),
                        StrPart::Expr(x, fmt) => {
                            out.push_str(&format!(" (val {}", expr(x)));
                            if let Some(f) = fmt {
                                out.push_str(&format!(" f:{},{},{},{}", f.align, f.zero, f.width, f.prec.map(|p| p as i32).unwrap_or(-1)));
                            }
                            out.push(')');
                        }
                    }
                }
                out + ")"
            }
            ExprKind::Ident(n) => format!("(id {} {})", at, n),
            ExprKind::Unary(op, x) => format!("(un {} {:?} {})", at, op, expr(x)),
            ExprKind::Binary(op, l, r) => format!("(bin {} {:?} {} {})", at, op, expr(l), expr(r)),
            ExprKind::Call(c, args) => {
                let mut out = format!("(call {} {}", at, expr(c));
                for a in args {
                    out.push_str(" (arg");
                    if let Some((n, nsp)) = &a.name {
                        out.push_str(&format!(" {}@{}", n, sp(*nsp)));
                    }
                    out.push_str(&format!(" {})", expr(&a.value)));
                }
                out + ")"
            }
            ExprKind::Field(b, n, nsp) => format!("(field {} {} {} {})", at, expr(b), n, sp(*nsp)),
            ExprKind::Await(x) => format!("(await {} {})", at, expr(x)),
            ExprKind::Try(x) => format!("(try {} {})", at, expr(x)),
            ExprKind::Thread(x) => format!("(thread {} {})", at, expr(x)),
            ExprKind::Unsafe(x) => format!("(unsafe {} {})", at, expr(x)),
            ExprKind::List(items) => format!("(list {}{})", at, items.iter().map(|x| format!(" {}", expr(x))).collect::<String>()),
            ExprKind::MapLit(pairs) => format!("(map {}{})", at, pairs.iter().map(|(k, v)| format!(" {} {}", expr(k), expr(v))).collect::<String>()),
            ExprKind::Tuple(items) => format!("(tuple {}{})", at, items.iter().map(|x| format!(" {}", expr(x))).collect::<String>()),
            ExprKind::Comp(c) => {
                let mut out = format!("(comp {} {} {} {} {}", at, expr(&c.item), c.var, sp(c.var_span), expr(&c.iter));
                if let Some((e, incl)) = &c.end {
                    out.push_str(&format!(" (end {} {})", expr(e), incl));
                }
                if let Some(e) = &c.cond {
                    out.push_str(&format!(" (if {})", expr(e)));
                }
                out + ")"
            }
            ExprKind::Index(b, i) => format!("(index {} {} {})", at, expr(b), expr(i)),
            ExprKind::Type(t) => format!("(type {} {})", at, ty(t)),
        }
    }
    fn block(b: &Block) -> String {
        format!("(block {}{})", sp(b.span), b.stmts.iter().map(|s| format!(" {}", stmt(s))).collect::<String>())
    }
    pub fn stmt(s: &Stmt) -> String {
        let at = sp(s.span);
        match &s.kind {
            StmtKind::Decl { ty: t, name, name_span, value } => {
                let mut out = format!("(decl {}", at);
                if let Some(t) = t {
                    out.push_str(&format!(" {}", ty(t)));
                }
                out.push_str(&format!(" {} {}", name, sp(*name_span)));
                if let Some(v) = value {
                    out.push_str(&format!(" {}", expr(v)));
                }
                out + ")"
            }
            StmtKind::Assign { target, op, value } => {
                let o = op.map(|o| format!("{:?}", o)).unwrap_or("-".into());
                format!("(assign {} {} {} {})", at, expr(target), o, expr(value))
            }
            StmtKind::IncDec { target, inc } => format!("(incdec {} {} {})", at, expr(target), inc),
            StmtKind::Unpack { names, value } => {
                format!("(unpack {}{} {})", at, names.iter().map(|(n, s)| format!(" {}@{}", n, sp(*s))).collect::<String>(), expr(value))
            }
            StmtKind::Expr(e) => format!("(expr {} {})", at, expr(e)),
            StmtKind::If { arms, els } => {
                let mut out = format!("(if {}", at);
                for (c, b) in arms {
                    out.push_str(&format!(" (arm {} {})", expr(c), block(b)));
                }
                if let Some(b) = els {
                    out.push_str(&format!(" (else {})", block(b)));
                }
                out + ")"
            }
            StmtKind::While { cond, body } => format!("(while {} {} {})", at, expr(cond), block(body)),
            StmtKind::For { var, var_span, start, end, inclusive, body } => {
                format!("(for {} {} {} {} {} {} {})", at, var, sp(*var_span), expr(start), expr(end), inclusive, block(body))
            }
            StmtKind::ForEach { index, var, var_span, list, body } => {
                let mut out = format!("(foreach {}", at);
                if let Some((n, s)) = index {
                    out.push_str(&format!(" {}@{}", n, sp(*s)));
                }
                out + &format!(" {} {} {} {})", var, sp(*var_span), expr(list), block(body))
            }
            StmtKind::Switch { subject, cases, default } => {
                let mut out = format!("(switch {}", at);
                if let Some(e) = subject {
                    out.push_str(&format!(" {}", expr(e)));
                }
                for c in cases {
                    out.push_str(" (case");
                    for p in &c.pats {
                        match p {
                            CasePat::Value(e) => out.push_str(&format!(" (value {})", expr(e))),
                            CasePat::Range(a, b) => out.push_str(&format!(" (range {} {})", expr(a), expr(b))),
                        }
                    }
                    out.push_str(&format!(" {})", block(&c.body)));
                }
                if let Some(b) = default {
                    out.push_str(&format!(" (default {})", block(b)));
                }
                out + ")"
            }
            StmtKind::Break => format!("(break {})", at),
            StmtKind::Continue => format!("(continue {})", at),
            StmtKind::Fallthrough => format!("(fallthrough {})", at),
            StmtKind::Return(Some(e)) => format!("(return {} {})", at, expr(e)),
            StmtKind::Return(None) => format!("(return {})", at),
        }
    }
    pub fn item(it: &Item) -> String {
        match it {
            Item::Fn(d) => {
                let mut out = format!("(fn {} {} {:?} {}", d.name, sp(d.name_span), d.vis, d.is_async);
                if let Some(r) = &d.recv {
                    out.push_str(&format!(" (recv {} {} {})", r.name, sp(r.span), r.is_mut));
                }
                for p in &d.params {
                    out.push_str(&format!(" (param {} {} {} {}", p.name, sp(p.span), ty(&p.ty), p.is_mut));
                    if let Some(e) = &p.default {
                        out.push_str(&format!(" {}", expr(e)));
                    }
                    out.push(')');
                }
                if let Some(t) = &d.ret {
                    out.push_str(&format!(" (ret {})", ty(t)));
                }
                out + &format!(" {})", block(&d.body))
            }
            Item::Include { path, span } => format!("(include {} {})", hex(path), sp(*span)),
            Item::Const(d) => {
                let mut out = format!("(const {} {} {:?}", d.name, sp(d.span), d.vis);
                if let Some(t) = &d.ty {
                    out.push_str(&format!(" {}", ty(t)));
                }
                out + &format!(" {})", expr(&d.value))
            }
            Item::Struct(d) => {
                let mut out = format!("(struct {} {}", d.name, sp(d.span));
                for f in &d.fields {
                    out.push_str(&format!(" (field {} {} {}", f.name, sp(f.span), ty(&f.ty)));
                    if let Some(e) = &f.default {
                        out.push_str(&format!(" {}", expr(e)));
                    }
                    out.push(')');
                }
                out + ")"
            }
            Item::Enum(d) => {
                let mut out = format!("(enum {} {}", d.name, sp(d.span));
                for (k, (m, msp)) in d.members.iter().enumerate() {
                    out.push_str(&format!(" (member {} {}", m, sp(*msp)));
                    for t in &d.payloads[k] {
                        out.push_str(&format!(" {}", ty(t)));
                    }
                    out.push(')');
                }
                out + ")"
            }
        }
    }
}

/// `corfli __ir file`: the checked program (its types, variables and
/// each function's typed tree) as text, a line each, before anything is
/// pruned or optimized. The compiler written in Corfli prints the same
/// from its checker (compiler/dump.cfl), and the two are compared.
mod dump_ir {
    use crate::ir::*;

    fn hex(s: &str) -> String {
        s.bytes().map(|b| format!("{:02x}", b)).collect()
    }
    fn sp(s: crate::diag::Span) -> String {
        format!("{}:{}-{}", s.file, s.lo, s.hi)
    }
    fn ty(t: Ty) -> String {
        hex(t.name())
    }
    fn key(k: VarKey) -> String {
        match k {
            VarKey::Local(i) => format!("l{}", i),
            VarKey::Global(i) => format!("g{}", i),
        }
    }
    fn vref(r: VarRef) -> String {
        format!("{}.{}", key(r.key), r.ver)
    }
    fn place(p: &Place) -> String {
        match p {
            Place::Var(r) => vref(*r),
            Place::Deref(r) => format!("*{}", vref(*r)),
        }
    }
    fn int(v: i128) -> String {
        format!("{:032x}", v as u128)
    }
    fn pieces(ps: &[Piece]) -> String {
        ps.iter()
            .map(|p| match p {
                Piece::Text(t) => format!(" t:{}", hex(t)),
                Piece::Val(e) => format!(" {}", expr(e)),
            })
            .collect()
    }
    fn args(xs: &[Arg]) -> String {
        xs.iter()
            .map(|a| match a {
                Arg::Val(e) => format!(" {}", expr(e)),
                Arg::Ref(p, s) => format!(" (ref {} {})", place(p), sp(*s)),
            })
            .collect()
    }
    fn exprs(xs: &[Expr]) -> String {
        xs.iter().map(|e| format!(" {}", expr(e))).collect()
    }
    fn slot(s: &Slot) -> String {
        let mut out = format!("(slot {} {}", place(&s.root), sp(s.span));
        for st in &s.path {
            match st {
                Step::Field(i) => out.push_str(&format!(" .{}", i)),
                Step::Item(e) => out.push_str(&format!(" [{}]", expr(e))),
            }
        }
        out + ")"
    }
    fn meth(m: &Meth) -> String {
        // the routine's name, then the numbers that say which one it is
        let (a, b): (i64, i64) = match *m {
            Meth::Sort(size, signed) => (size as i64, signed as i64),
            Meth::ListEq(i) | Meth::FindNested(i) | Meth::ListSlice(i) | Meth::ListRepeat(i) => (i as i64, 0),
            Meth::StructEq(i) | Meth::FindStruct(i) | Meth::WinFn(i) => (i as i64, 0),
            Meth::Reverse(n) | Meth::Shuffle(n) => (n as i64, 0),
            Meth::SortBy(s, f) => (s as i64, f as i64),
            Meth::Win(i, n) => (i as i64, n as i64),
            _ => (0, 0),
        };
        let name = format!("{:?}", m);
        let name = name.split('(').next().unwrap().to_string();
        format!("{}/{}/{}", name, a, b)
    }
    pub fn expr(e: &Expr) -> String {
        let head = |k: &str| format!("({}:{} {}", k, ty(e.ty), sp(e.span));
        match &e.kind {
            EK::Int(v) => format!("{} {})", head("int"), int(*v)),
            EK::Float(b) => format!("{} {:016x})", head("float"), b),
            EK::Bool(b) => format!("{} {})", head("bool"), b),
            EK::Str(s) => format!("{} {})", head("str"), hex(s)),
            EK::Load(p) => format!("{} {})", head("load"), place(p)),
            EK::Take(p) => format!("{} {})", head("take"), place(p)),
            EK::TakeField(p, s, i) => format!("{} {} {} {})", head("takefield"), place(p), s, i),
            EK::Unary(op, a) => format!("{} {:?} {})", head("un"), op, expr(a)),
            EK::Binary(op, a, b) => format!("{} {:?} {} {})", head("bin"), op, expr(a), expr(b)),
            EK::Cast(a) => format!("{} {})", head("cast"), expr(a)),
            EK::Call(f, xs) => format!("{} {}{})", head("call"), f, args(xs)),
            EK::StrLen(a) => format!("{} {})", head("strlen"), expr(a)),
            EK::StrEq(a, b) => format!("{} {} {})", head("streq"), expr(a), expr(b)),
            EK::StrAt(a, b) => format!("{} {} {})", head("strat"), expr(a), expr(b)),
            EK::OptValue(a) => format!("{} {})", head("optvalue"), expr(a)),
            EK::OptOr(a, b) => format!("{} {} {})", head("optor"), expr(a), expr(b)),
            EK::StrDecode(a, b) => format!("{} {} {})", head("strdecode"), expr(a), expr(b)),
            EK::StrNext(a, b) => format!("{} {} {})", head("strnext"), expr(a), expr(b)),
            EK::RandRange(a, b) => format!("{} {} {})", head("randrange"), expr(a), expr(b)),
            EK::Method(m, xs) => format!("{} {}{})", head("method"), meth(m), exprs(xs)),
            EK::Concat(ps) => format!("{}{})", head("concat"), pieces(ps)),
            EK::Address(p) => format!("{} {})", head("address"), place(p)),
            EK::Input { prompt, place: p, secret } => {
                format!("{}{} {} {})", head("input"), pieces(prompt), p.as_ref().map(place).unwrap_or("-".into()), secret)
            }
            EK::Exit(a) => format!("{} {})", head("exit"), expr(a)),
            EK::File(op, xs) => format!("{} {:?}{})", head("file"), op, exprs(xs)),
            EK::Key(a) => format!("{} {})", head("key"), expr(a)),
            EK::Spawn(f, xs) => format!("{} {}{})", head("spawn"), f, args(xs)),
            EK::Thread(f, xs) => format!("{} {}{})", head("thread"), f, args(xs)),
            EK::Await(p) => format!("{} {})", head("await"), place(p)),
            EK::AwaitAll(p) => format!("{} {})", head("awaitall"), place(p)),
            EK::TaskDone(p) => format!("{} {})", head("taskdone"), place(p)),
            EK::Wait(a, w) => format!("{} {} {:?})", head("wait"), expr(a), w),
            EK::Clock => format!("{})", head("clock")),
            EK::ListLit(xs) => format!("{}{})", head("listlit"), exprs(xs)),
            EK::Index(a, b) => format!("{} {} {})", head("index"), expr(a), expr(b)),
            EK::ListLen(a) => format!("{} {})", head("listlen"), expr(a)),
            EK::StructNew(id, xs) => format!("{} {}{})", head("structnew"), id, exprs(xs)),
            EK::Field(a, i) => format!("{} {} {})", head("field"), expr(a), i),
            EK::ListPop(s) => format!("{} {})", head("listpop"), slot(s)),
            EK::Args => format!("{})", head("args")),
            EK::ListRemove(s, i) => format!("{} {} {})", head("listremove"), slot(s), expr(i)),
            EK::Parse(a) => format!("{} {})", head("parse"), expr(a)),
        }
    }
    fn block(ss: &[Stmt]) -> String {
        format!("{{{}}}", ss.iter().map(|s| format!(" {}", stmt(s))).collect::<String>())
    }
    pub fn stmt(s: &Stmt) -> String {
        match s {
            Stmt::Decl(r, e) => format!("(decl {} {})", vref(*r), expr(e)),
            Stmt::Replace(r, e) => format!("(replace {} {})", vref(*r), expr(e)),
            Stmt::Assign(p, e, s) => format!("(assign {} {} {})", place(p), expr(e), sp(*s)),
            Stmt::OpAssign(p, op, e, s) => format!("(opassign {} {:?} {} {})", place(p), op, expr(e), sp(*s)),
            Stmt::IncDec(p, inc, s) => format!("(incdec {} {} {})", place(p), inc, sp(*s)),
            Stmt::Expr(e) => format!("(do {})", expr(e)),
            Stmt::If(arms, els) => {
                let mut out = String::from("(if");
                for (c, b) in arms {
                    out.push_str(&format!(" (arm {} {})", expr(c), block(b)));
                }
                if let Some(b) = els {
                    out.push_str(&format!(" (else {})", block(b)));
                }
                out + ")"
            }
            Stmt::While(c, b) => format!("(while {} {})", expr(c), block(b)),
            Stmt::For { var, ty: t, start, end, inclusive, body, fits } => {
                let fits: Vec<String> = fits.iter().map(|k| key(*k)).collect();
                format!("(for {} {} {} {} {} [{}] {})", vref(*var), ty(*t), expr(start), expr(end), inclusive, fits.join(","), block(body))
            }
            Stmt::Switch { subject, cases, default } => {
                let mut out = String::from("(switch");
                if let Some(e) = subject {
                    out.push_str(&format!(" {}", expr(e)));
                }
                for c in cases {
                    out.push_str(" (case");
                    for p in &c.pats {
                        match p {
                            Pat::Int(v) => out.push_str(&format!(" (int {})", int(*v))),
                            Pat::Range(a, b) => out.push_str(&format!(" (range {} {})", int(*a), int(*b))),
                            Pat::Str(s) => out.push_str(&format!(" (str {})", hex(s))),
                            Pat::Cond(e) => out.push_str(&format!(" (cond {})", expr(e))),
                        }
                    }
                    out.push_str(&format!(" {} {})", c.falls, block(&c.body)));
                }
                if let Some(b) = default {
                    out.push_str(&format!(" (default {})", block(b)));
                }
                out + ")"
            }
            Stmt::Break => "(break)".into(),
            Stmt::Continue => "(continue)".into(),
            Stmt::Return(Some(e)) => format!("(return {})", expr(e)),
            Stmt::Return(None) => "(return)".into(),
            Stmt::Destroy(r, t, s) => format!("(destroy {} {} {})", vref(*r), ty(*t), sp(*s)),
            Stmt::Print(ps) => format!("(print{})", pieces(ps)),
            Stmt::SetField { at, op, value, span } => {
                format!("(setfield {} {} {} {})", slot(at), op.map(|o| format!("{:?}", o)).unwrap_or("-".into()), expr(value), sp(*span))
            }
            Stmt::ListAdd(s, e) => format!("(listadd {} {})", slot(s), expr(e)),
            Stmt::ListClear(s) => format!("(listclear {})", slot(s)),
            Stmt::ListInsert { list, index, value, span } => format!("(listinsert {} {} {} {})", slot(list), expr(index), expr(value), sp(*span)),
            Stmt::Assert(c, ps) => format!("(assert {}{})", expr(c), pieces(ps)),
        }
    }
    fn var(v: &Var) -> String {
        let vers: Vec<String> = v.vers.iter().map(|t| ty(*t)).collect();
        let kind = match v.kind {
            LocalKind::Normal => "normal".to_string(),
            LocalKind::Param(i) => format!("param{}", i),
            LocalKind::MutParam(i) => format!("mutparam{}", i),
            LocalKind::LoopVar => "loopvar".to_string(),
            LocalKind::Borrowed => "borrowed".to_string(),
        };
        format!("{} block={} vers={} dynamic={} {} {}", hex(&v.name), v.decl_block, vers.join(","), v.dynamic, kind, sp(v.span))
    }
    pub fn program(p: &Program) {
        for id in 0..enum_count() as u16 {
            let d = enum_def(id);
            println!("enum {} {} {}", id, d.name, d.members.join(" "));
        }
        for id in 0..struct_count() as u16 {
            let d = struct_def(id);
            let made = if map_parts(id).is_some() { 1 } else if is_tuple(id) { 2 } else { 0 };
            let fields: Vec<String> = d.fields.iter().map(|f| format!("{}:{}@{}", hex(&f.name), ty(f.ty), f.off)).collect();
            let variants: Vec<String> = d.variants.iter().map(|(n, fs)| format!("{}({})", n, fs.iter().map(|(i, _)| i.to_string()).collect::<Vec<_>>().join(","))).collect();
            println!("struct {} {} size={} made={} | {} | {}", id, hex(d.name), d.size, made, fields.join(" "), variants.join(" "));
        }
        for (i, g) in p.globals.iter().enumerate() {
            println!("global {} {}", i, var(g));
        }
        println!("main {} unicode={} screen={}", p.main, p.unicode_output, p.screen);
        for (id, f) in p.funcs.iter().enumerate() {
            let params: Vec<String> = f.params.iter().map(|(t, m)| format!("{}:{}", ty(*t), m)).collect();
            println!("fn {} {} self_mut={} params={} ret={} {}", id, hex(&f.name), f.self_mut, params.join(","), ty(f.ret), sp(f.span));
            for (i, l) in f.locals.iter().enumerate() {
                println!("  local {} {}", i, var(l));
            }
            for s in &f.body {
                println!("  {}", stmt(s));
            }
        }
    }
}

/// `corfli __ir file [windows|web]`: see dump_ir. `__moved`: the same
/// after flow, prune and moves, the passes between the checker and
/// lowering.
fn dump_checked(path: &str, target: &str, passes: bool) {
    check::set_target(target == "windows");
    check::set_target_web(target == "web");
    let entry = PathBuf::from(path);
    let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let l = load(&entry, &root);
    let mut diags = l.diags;
    let mut prog = None;
    if diags.is_empty() {
        let (pr, mut d) = check::Checker::new(&l.unit, &l.srcs).run();
        diags.append(&mut d);
        prog = pr;
        if passes {
            if let Some(pr) = &mut prog {
                for f in &pr.funcs {
                    diags.extend(flow::check(f, &pr.globals, &l.srcs));
                }
                prune::enum_cases(pr);
                moves::run(pr);
            }
        }
    }
    if let Some(p) = &prog {
        dump_ir::program(p);
    }
    for e in &diags {
        let sp = e.span.unwrap_or(diag::Span::new(0, 0, 0));
        println!("error {}:{}-{} {}", sp.file, sp.lo, sp.hi, e.msg);
        if !e.label.is_empty() {
            println!("| label {}", e.label);
        }
        for n in &e.notes {
            println!("| note {}", n);
        }
    }
}

fn dump_tree(path: &str) {
    let text = fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("can't read {}: {}", path, e)));
    let (ast, errs) = parser::parse_file(&text, 0);
    for it in &ast.items {
        println!("{}", dump_ast::item(it));
    }
    println!("--");
    for s in &ast.top {
        println!("{}", dump_ast::stmt(s));
    }
    for e in &errs {
        let sp = e.span.unwrap_or(diag::Span::new(0, 0, 0));
        println!("error {}-{} {}", sp.lo, sp.hi, e.msg);
        if !e.label.is_empty() {
            println!("| label {}", e.label);
        }
        for n in &e.notes {
            println!("| note {}", n);
        }
    }
}

fn main() {
    {
        let raw: Vec<String> = std::env::args().collect();
        if raw.len() == 3 && raw[1] == "__tokens" {
            dump_tokens(&raw[2]);
            return;
        }
        if raw.len() == 3 && raw[1] == "__bench" {
            // how long each stage takes on a file (the best of five), to
            // compare with `corflic bench`
            let text = fs::read_to_string(&raw[2]).unwrap_or_else(|e| fail(&format!("can't read {}: {}", raw[2], e)));
            let (mut bl, mut bp) = (u128::MAX, u128::MAX);
            for _ in 0..5 {
                let t0 = std::time::Instant::now();
                let (toks, _) = lexer::Lexer::new(&text, 0, 0).run();
                let lex = t0.elapsed().as_micros();
                let n = toks.len();
                drop(toks);
                let t1 = std::time::Instant::now();
                let (ast, _) = parser::parse_file(&text, 0);
                let both = t1.elapsed().as_micros();
                std::hint::black_box((&ast, n));
                bl = bl.min(lex);
                bp = bp.min(both.saturating_sub(lex));
            }
            println!("lex {} us, parse {} us", bl, bp);
            return;
        }
        if raw.len() == 4 && raw[1] == "__checkonly" {
            // loads and checks a program so many times (to measure from outside)
            let entry = PathBuf::from(&raw[2]);
            let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            for _ in 0..raw[3].parse::<usize>().unwrap_or(1) {
                let l = load(&entry, &root);
                let r = check::Checker::new(&l.unit, &l.srcs).run();
                std::hint::black_box(&r);
            }
            return;
        }
        if raw.len() == 3 && raw[1] == "__checkbench" {
            // loading and checking a program (the best of five), to
            // compare with `corflic checkbench`
            let entry = PathBuf::from(&raw[2]);
            let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let (mut bl, mut bc) = (u128::MAX, u128::MAX);
            for _ in 0..9 {
                let t0 = std::time::Instant::now();
                let l = load(&entry, &root);
                bl = bl.min(t0.elapsed().as_micros());
                let t1 = std::time::Instant::now();
                let r = check::Checker::new(&l.unit, &l.srcs).run();
                bc = bc.min(t1.elapsed().as_micros());
                std::hint::black_box(&r);
            }
            println!("load {} us, check {} us", bl, bc);
            return;
        }
        if raw.len() == 3 && raw[1] == "__prelude" {
            // the Corfli text built into the compiler (compiler/prelude/
            // holds the same, for the compiler written in Corfli)
            print!("{}", match raw[2].as_str() {
                "term" => TERM_PRELUDE.to_string(),
                "timer" => TIMER_PRELUDE.to_string(),
                "bytes" => BYTES_PRELUDE.to_string(),
                "lists" => format!("{}{}", LIST_TEMPLATES, map_templates()),
                _ => String::new(),
            });
            return;
        }
        if raw.len() == 3 && raw[1] == "__files" {
            // what the loader makes of a program: its files and includes
            let entry = PathBuf::from(&raw[2]);
            let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let l = load(&entry, &root);
            for (i, s) in l.srcs.iter().enumerate() {
                let inc: Vec<String> = l.unit.includes[i].iter().map(|x| x.to_string()).collect();
                println!("file {} {} {} bytes, {} items, includes {}", i, s.display, s.text.len(), l.unit.files[i].items.len(), inc.join(","));
            }
            for e in &l.diags {
                let sp = e.span.unwrap_or(diag::Span::new(0, 0, 0));
                println!("error {}:{}-{} {}", sp.file, sp.lo, sp.hi, e.msg);
                for n in &e.notes {
                    println!("| note {}", n);
                }
            }
            return;
        }
        if raw.len() >= 3 && raw[1] == "__decls" {
            let target = raw.get(3).map(|s| s.as_str()).unwrap_or("linux");
            check::set_target(target == "windows");
            check::set_target_web(target == "web");
            let entry = PathBuf::from(&raw[2]);
            let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let l = load(&entry, &root);
            let diags = if l.diags.is_empty() { check::Checker::new(&l.unit, &l.srcs).dump_decls() } else { l.diags };
            for e in &diags {
                let sp = e.span.unwrap_or(diag::Span::new(0, 0, 0));
                println!("error {}:{}-{} {}", sp.file, sp.lo, sp.hi, e.msg);
                if !e.label.is_empty() {
                    println!("| label {}", e.label);
                }
                for n in &e.notes {
                    println!("| note {}", n);
                }
            }
            return;
        }
        if raw.len() >= 3 && (raw[1] == "__ir" || raw[1] == "__moved") {
            dump_checked(&raw[2], raw.get(3).map(|s| s.as_str()).unwrap_or("linux"), raw[1] == "__moved");
            return;
        }
        if raw.len() == 3 && raw[1] == "__ast" {
            dump_tree(&raw[2]);
            return;
        }
    }
    let a = parse_args();
    check::set_target(a.os == Os::Windows);
    check::set_target_web(a.wasm);
    if matches!(a.cmd.as_str(), "build" | "run" | "check" | "test" | "new" | "add") {
        check_for_update();
    }
    match a.cmd.as_str() {
        "" => print!("{}", USAGE),
        "help" => print_help(),
        "new" => cmd_new(&a),
        "build" => {
            build(&a);
        }
        "run" => cmd_run(&a),
        "check" => cmd_check(&a),
        "clean" => cmd_clean(&a),
        "test" => cmd_test(&a),
        "fmt" => cmd_fmt(&a),
        "fix" => cmd_fix(&a),
        "add" => cmd_add(&a),
        "search" => cmd_search(&a),
        "update" => cmd_update(),
        "remove" => cmd_remove(&a),
        "lsp" => fail("`corfli lsp` arrives in phase 2"),
        c => fail(&format!("unknown command `{}` (see corfli --help)", c)),
    }
}

// ---------- projects ----------

struct Project {
    name: String,
    root: PathBuf,
    entry: PathBuf,
    out_dir: PathBuf,
}

fn project(a: &Args) -> Project {
    if let Some(f) = &a.file {
        if !f.is_file() {
            fail(&format!("can't find {}", f.display()));
        }
        let root = f.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new(".")).to_path_buf();
        let name = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "main".into());
        let out_dir = root.join("out");
        return Project { name, root, entry: f.clone(), out_dir };
    }
    let mut dir = std::env::current_dir().unwrap_or_else(|_| fail("can't read the current folder"));
    loop {
        let toml = dir.join("corfli.toml");
        if toml.is_file() {
            let text = fs::read_to_string(&toml).unwrap_or_else(|e| fail(&format!("can't read {}: {}", toml.display(), e)));
            let keys = toml::project(&text);
            let name = keys.get("name").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "main".into()));
            let entry = match keys.get("main") {
                Some(m) => dir.join(m.replace('\\', "/")),
                None => dir.join("src").join("main.cfl"),
            };
            if !entry.is_file() {
                fail(&format!("this project has no {}\n  set main = \"file.cfl\" in corfli.toml to start somewhere else (corfli fix can look for it)", entry.display()));
            }
            return Project { name, out_dir: dir.join("out"), entry, root: dir };
        }
        if !dir.pop() {
            fail("there's no corfli.toml in this folder or any folder above it\n  make a project with: corfli new <name>\n  or name a file: corfli run hello.cfl");
        }
    }
}

fn cmd_new(a: &Args) {
    let name = a.name.clone().unwrap_or_else(|| fail("give the project a name: corfli new hello"));
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        fail("a project name can have letters, digits, - and _");
    }
    let dir = PathBuf::from(&name);
    if dir.exists() {
        fail(&format!("{} already exists", dir.display()));
    }
    let write = |p: PathBuf, s: &str| fs::write(&p, s).unwrap_or_else(|e| fail(&format!("can't write {}: {}", p.display(), e)));
    fs::create_dir_all(dir.join("src")).unwrap_or_else(|e| fail(&format!("can't make {}: {}", dir.display(), e)));
    write(dir.join("corfli.toml"), &format!("[project]\nname = \"{}\"\nversion = \"0.1.0\"\n", name));
    write(dir.join("src").join("main.cfl"), "print(\"hello, world\")\n");
    write(dir.join(".gitignore"), "out/\n");
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    eprintln!("  {} {}/  (corfli.toml, src/main.cfl)", st.green("created"), name);
}

fn cmd_clean(a: &Args) {
    if a.file.is_some() {
        fail("clean works on projects; delete the out/ folder next to your file instead");
    }
    let p = project(a);
    if p.out_dir.exists() {
        fs::remove_dir_all(&p.out_dir).unwrap_or_else(|e| fail(&format!("can't delete {}: {}", p.out_dir.display(), e)));
    }
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    eprintln!("  {} {}", st.green("cleaned"), p.out_dir.display());
}

fn cmd_fmt(a: &Args) {
    let (root, files) = match &a.file {
        Some(f) if f.is_file() => (f.parent().unwrap_or(Path::new(".")).to_path_buf(), vec![f.clone()]),
        Some(f) if f.is_dir() => (f.clone(), cfl_files(f)),
        Some(f) => fail(&format!("can't find {}", f.display())),
        None => {
            let p = project(a);
            let files = cfl_files(&p.root);
            (p.root, files)
        }
    };
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let (mut changed, mut bad) = (0, 0);
    for f in &files {
        let name = display_path(f, &root);
        let text = fs::read_to_string(f).unwrap_or_else(|e| fail(&format!("can't read {}: {}", f.display(), e)));
        match fmt::format(&text) {
            Ok(s) if s == text => {}
            Ok(s) => {
                changed += 1;
                if a.check {
                    eprintln!("  {} {}", st.red("unformatted"), name);
                } else {
                    fs::write(f, s).unwrap_or_else(|e| fail(&format!("can't write {}: {}", f.display(), e)));
                    eprintln!("  {} {}", st.green("formatted"), name);
                }
            }
            Err(why) => {
                bad += 1;
                eprintln!("  {} {}: {}", st.red("skipped"), name, why);
            }
        }
    }
    let n = files.len();
    let files_word = if n == 1 { "file" } else { "files" };
    let skipped = if bad > 0 { format!(", {} skipped", bad) } else { String::new() };
    if changed == 0 {
        eprintln!("  {} {} {}, all formatted{}", st.green("checked"), n, files_word, skipped);
    } else if a.check {
        eprintln!("  {} of {} {} need formatting{} (run corfli fmt)", changed, n, files_word, skipped);
    } else {
        eprintln!("  formatted {} of {} {}{}", changed, n, files_word, skipped);
    }
    if bad > 0 || (a.check && changed > 0) {
        process::exit(1);
    }
}

/// `corfli fix`: corfli.toml as it should be. Finds the project's folder
/// like the other commands; without one it's the current folder, and the
/// file is made there.
fn cmd_fix(a: &Args) {
    // `corfli fix table`: a module, unless there's a folder of that name
    if let Some(f) = &a.file {
        let name = f.to_string_lossy();
        if !f.is_dir() && !name.contains(['/', '\\']) && (modules::builtin(&name).is_some() || modules::folder().join(&*name).is_dir()) {
            return cmd_fix_module(a, &name);
        }
    }
    let start = match &a.file {
        Some(f) if f.is_dir() => f.clone(),
        Some(f) => fail(&format!("corfli fix works on a project's folder, not {}", f.display())),
        None => std::env::current_dir().unwrap_or_else(|_| fail("can't read the current folder")),
    };
    let mut root = start.clone();
    while !root.join("corfli.toml").is_file() {
        if !root.pop() {
            root = start.clone();
            break;
        }
    }
    let path = root.join("corfli.toml");
    let has_code = |d: &Path| fs::read_dir(d).map(|rd| rd.flatten().any(|e| e.path().extension().map(|x| x == "cfl").unwrap_or(false))).unwrap_or(false);
    if !path.is_file() && !has_code(&root) && !has_code(&root.join("src")) {
        fail(&format!("there's no corfli.toml and no .cfl files in {}\n  make a project with: corfli new <name>", root.display()));
    }
    let old = if path.is_file() { Some(fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("can't read {}: {}", path.display(), e)))) } else { None };
    // (tests and modules aren't where a program starts)
    let files: Vec<PathBuf> = cfl_files(&root).into_iter().filter(|f| !f.strip_prefix(&root).map(|r| r.starts_with("tests") || r.starts_with("modules")).unwrap_or(false)).collect();
    let (text, notes) = toml::fix(old.as_deref(), &root, &files);
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let shown = display_path(&path, &std::env::current_dir().unwrap_or_default());
    let changed = old.as_deref() != Some(text.as_str());
    if !changed {
        eprintln!("  {} {}: nothing to fix", st.green("checked"), shown);
    } else if a.check {
        eprintln!("  {} {} needs fixing (run corfli fix):", st.red("broken"), shown);
    } else {
        fs::write(&path, &text).unwrap_or_else(|e| fail(&format!("can't write {}: {}", path.display(), e)));
        eprintln!("  {} {}", st.green(if old.is_some() { "fixed" } else { "wrote" }), shown);
    }
    for n in &notes {
        eprintln!("      {}", n);
    }
    if a.check && changed {
        process::exit(1);
    }
}

fn cmd_add(a: &Args) {
    let Some(what) = &a.name else {
        print!("{}", modules::list());
        return;
    };
    let (name, files) = modules::source(what).unwrap_or_else(|e| fail(&e));
    let dir = modules::folder().join(&name);
    let here = std::env::current_dir().unwrap_or_default();
    let shown = display_path(&dir, &here);
    if dir.exists() {
        fail(&format!("{} is already there, with any changes you made to it
  to start over from corfli's copy, delete that folder and add it again", shown));
    }
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&format!("can't make {}: {}", shown, e)));
    for (f, text) in &files {
        let p = dir.join(f);
        fs::write(&p, text).unwrap_or_else(|e| fail(&format!("can't write {}: {}", p.display(), e)));
    }
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let names: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
    eprintln!("  {} {}{}  ({})", st.green("added"), shown, std::path::MAIN_SEPARATOR, names.join(", "));
    // the modules it includes come along (unless they're already there)
    for need in modules::needs(&name) {
        let ndir = modules::folder().join(need);
        if ndir.exists() {
            continue;
        }
        let Some(m) = modules::builtin(need) else { continue };
        fs::create_dir_all(&ndir).unwrap_or_else(|e| fail(&format!("can't make {}: {}", ndir.display(), e)));
        for (f, text) in m.files {
            let p = ndir.join(f);
            fs::write(&p, text).unwrap_or_else(|e| fail(&format!("can't write {}: {}", p.display(), e)));
        }
        eprintln!("  {} {}{}  ({} uses it)", st.green("added"), display_path(&ndir, &here), std::path::MAIN_SEPARATOR, name);
    }
    eprintln!("      use it: include modules/{}", name);
    if names.contains(&"example.cfl") {
        eprintln!("      try it: corfli run {}", display_path(&dir.join("example.cfl"), &here));
    }
}

/// `corfli fix <module>`: corfli's copy of the module again; one with
/// changes is kept as modules/<name>.old/.
fn cmd_fix_module(a: &Args, name: &str) {
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let Some(m) = modules::builtin(name) else {
        fail(&format!("{} isn't one of corfli's modules, so there's no copy of it to put back", name));
    };
    let dir = modules::folder().join(name);
    let here = std::env::current_dir().unwrap_or_default();
    let shown = display_path(&dir, &here);
    let state = if dir.is_dir() { modules::unchanged(&dir, name) } else { None };
    if state == Some(true) {
        eprintln!("  {} {}{}: as corfli made it, nothing to fix", st.green("checked"), shown, std::path::MAIN_SEPARATOR);
        return;
    }
    if a.check {
        eprintln!("  {} {}{} {}", st.red("differs"), shown, std::path::MAIN_SEPARATOR, if dir.is_dir() { "has changes (corfli fix would put back corfli's copy)" } else { "isn't there (corfli fix would add it)" });
        process::exit(1);
    }
    let mut kept = None;
    if dir.is_dir() {
        let old = dir.with_file_name(format!("{}.old", name));
        if old.exists() {
            fs::remove_dir_all(&old).unwrap_or_else(|e| fail(&format!("can't delete {}: {}", old.display(), e)));
        }
        fs::rename(&dir, &old).unwrap_or_else(|e| fail(&format!("can't move {} aside: {}", shown, e)));
        kept = Some(display_path(&old, &here));
    }
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&format!("can't make {}: {}", shown, e)));
    for (f, text) in m.files {
        let p = dir.join(f);
        fs::write(&p, text).unwrap_or_else(|e| fail(&format!("can't write {}: {}", p.display(), e)));
    }
    eprintln!("  {} {}{} is corfli's copy again", st.green("fixed"), shown, std::path::MAIN_SEPARATOR);
    if let Some(old) = kept {
        eprintln!("      the one you had is in {}{}", old, std::path::MAIN_SEPARATOR);
    }
}

/// Installed with corfli-setup.exe on Windows, corfli keeps itself up to
/// date: once a day, using corfli starts corfli-update.exe (next to it)
/// in the background, which installs a newer corfli if the site has one.
/// CORFLI_NO_UPDATE=1 turns that off.
fn check_for_update() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if std::env::var_os("CORFLI_NO_UPDATE").is_some() {
            return;
        }
        let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return };
        let updater = dir.join("corfli-update.exe");
        let stamp = dir.join("last-update-check");
        let due = fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|e| e.as_secs() >= 24 * 3600);
        if !updater.is_file() || !due {
            return;
        }
        // (the stamp first, so builds started meanwhile don't start another)
        let _ = fs::write(&stamp, "");
        let _ = process::Command::new(&updater)
            .arg("/update")
            .stdin(process::Stdio::null())
            .stdout(process::Stdio::null())
            .stderr(process::Stdio::null())
            .creation_flags(0x8)
            .spawn();
    }
}

fn cmd_update() {
    if cfg!(windows) {
        let updater = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("corfli-update.exe")));
        let Some(updater) = updater.filter(|u| u.is_file()) else {
            fail("this corfli wasn't installed with corfli-setup.exe, so it can't update itself\n  get the newest from https://corfli.nitaimaarek.com/download/");
        };
        eprintln!("  checking https://corfli.nitaimaarek.com for a newer corfli...");
        match process::Command::new(&updater).arg("/update").output() {
            Ok(out) => {
                print!("{}", String::from_utf8_lossy(&out.stdout));
                if let Some(other) = shadowing_corfli() {
                    println!("note: typing corfli runs {} instead of this one; corfli-setup.exe removes it", other.display());
                }
                process::exit(out.status.code().unwrap_or(1));
            }
            Err(e) => fail(&format!("can't run {}: {}", updater.display(), e)),
        }
    }
    println!("corfli {}: on Linux, update it the way you installed it", VERSION);
    println!("  the Arch package: download the newest from https://corfli.nitaimaarek.com/download/ and pacman -U it");
    println!("  the plain binary: download corfli from there again");
}

/// Another corfli.exe that typing corfli would run before this one: in
/// the home folder (where terminals start) or earlier on the PATH.
fn shadowing_corfli() -> Option<PathBuf> {
    let me = std::env::current_exe().ok().and_then(|m| fs::canonicalize(m).ok())?;
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in home.into_iter().chain(std::env::split_paths(&path)) {
        let exe = dir.join("corfli.exe");
        match fs::canonicalize(&exe) {
            Ok(c) if c == me => return None,
            Ok(_) => return Some(exe),
            Err(_) => {}
        }
    }
    None
}

fn cmd_search(a: &Args) {
    let Some(word) = &a.name else {
        print!("{}", modules::SEARCH_HELP);
        return;
    };
    let found = modules::search(word);
    if found.is_empty() {
        println!("no module matches \"{}\" (corfli search \"\" lists them all)", word);
        process::exit(1);
    }
    for m in found {
        println!("  {:<10} {}", m.name, m.about());
    }
}

fn cmd_remove(a: &Args) {
    let name = a.name.clone().unwrap_or_else(|| fail("say which module: corfli remove <name>"));
    let dir = modules::folder().join(&name);
    let shown = display_path(&dir, &std::env::current_dir().unwrap_or_default());
    if !dir.is_dir() {
        fail(&format!("there's no {} here", shown));
    }
    match modules::unchanged(&dir, &name) {
        Some(true) => {}
        Some(false) => fail(&format!("{} has changes of yours, so corfli leaves it
  delete the folder yourself if you're sure", shown)),
        None => fail(&format!("{} isn't one of corfli's modules, so corfli can't tell what's yours in it
  delete the folder yourself if you're sure", shown)),
    }
    fs::remove_dir_all(&dir).unwrap_or_else(|e| fail(&format!("can't delete {}: {}", shown, e)));
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    eprintln!("  {} {}{}", st.green("removed"), shown, std::path::MAIN_SEPARATOR);
}

/// Every .cfl file in a folder and the folders in it, but not out/ or
/// hidden folders.
fn cfl_files(dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                if !name.starts_with('.') && name != "out" {
                    todo.push(p);
                }
            } else if p.extension().map(|x| x == "cfl").unwrap_or(false) {
                v.push(p);
            }
        }
    }
    v.sort();
    v
}

// ---------- compiling ----------

fn display_path(p: &Path, root: &Path) -> String {
    let rel = p.strip_prefix(root).unwrap_or(p);
    rel.to_string_lossy().into_owned()
}

struct Loaded {
    srcs: Vec<SourceFile>,
    unit: check::Unit,
    diags: Vec<Diag>,
}

/// Reads the entry file and everything it includes.
fn load(entry: &Path, root: &Path) -> Loaded {
    let root = vfs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut srcs: Vec<SourceFile> = vec![];
    let mut asts = vec![];
    let mut includes: Vec<Vec<u32>> = vec![];
    let mut ids: HashMap<PathBuf, u32> = HashMap::new();
    let mut diags = vec![];
    let first = vfs::canonicalize(entry).unwrap_or_else(|e| fail(&format!("can't read {}: {}", entry.display(), e)));
    let mut queue = vec![first.clone()];
    ids.insert(first, 0);
    let mut i = 0;
    while i < queue.len() {
        // the files found so far are read and parsed at once, on all cores;
        // their includes are then taken in order, so ids come out as before
        let batch: Vec<(usize, PathBuf)> = (i..queue.len()).map(|k| (k, queue[k].clone())).collect();
        let parsed = par::map(batch, |(k, path)| {
            let mut bad = None;
            let text = match vfs::read(&path) {
                Ok(b) => String::from_utf8(b).unwrap_or_else(|e| {
                    bad = Some(Diag::plain(format!("{} isn't valid UTF-8 text", display_path(&path, &root))));
                    String::from_utf8_lossy(e.as_bytes()).into_owned()
                }),
                Err(e) => fail(&format!("can't read {}: {}", path.display(), e)),
            };
            let (ast, errs) = parser::parse_file(&text, k as u32);
            (path, text, ast, errs, bad)
        });
        for (path, text, ast, mut errs, bad) in parsed {
            let fid = i as u32;
            diags.extend(bad);
            srcs.push(SourceFile::new(display_path(&path, &root), text));
            diags.append(&mut errs);
            let mut inc = vec![];
            let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            srcs.last_mut().unwrap().dir = dir.to_string_lossy().into_owned();
            for it in &ast.items {
                if let ast::Item::Include { path: p, span } = it {
                    let found = modules::resolve(&dir, p);
                    match found.as_ref().map(|f| vfs::canonicalize(f)) {
                        Ok(Ok(c)) if vfs::is_file(&c) => {
                            let id = match ids.get(&c) {
                                Some(&id) => id,
                                None => {
                                    let id = queue.len() as u32;
                                    ids.insert(c.clone(), id);
                                    queue.push(c);
                                    id
                                }
                            };
                            if id != fid && !inc.contains(&id) {
                                inc.push(id);
                            }
                        }
                        _ => {
                            let full = found.unwrap_or_else(|f| f);
                            let looked = if p.replace('\\', "/").starts_with("modules/") {
                                format!("looked in the modules/ folder of {} and of the folders above it", display_path(&dir, &root))
                            } else {
                                format!("looked for {}", full.display())
                            };
                            let d = Diag::new(*span, format!("can't find {}", p)).note(looked);
                            diags.push(match modules::missing_hint(p) {
                                Some(h) => d.note(h),
                                None => d,
                            });
                        }
                    }
                }
            }
            asts.push(ast);
            includes.push(inc);
            i += 1;
        }
    }
    // `term` and `timer` come from a few lines of Corfli each, there for
    // every file (unless the program has its own)
    for (word, prelude) in [("term", TERM_PRELUDE), ("timer", TIMER_PRELUDE)] {
        let own = asts.iter().any(|a| {
            a.items.iter().any(|it| match it {
                ast::Item::Struct(s) => s.name == word,
                ast::Item::Fn(f) => f.name == word && f.recv.is_none(),
                ast::Item::Enum(e) => e.name == word,
                _ => false,
            })
        });
        if own || !srcs.iter().any(|s| has_word(&s.text, word)) {
            continue;
        }
        let fid = srcs.len() as u32;
        let (ast, errs) = parser::parse_file(prelude, fid);
        diags.extend(errs);
        let name = format!("<{}>", word);
        srcs.push(SourceFile::new(name, prelude.into()));
        asts.push(ast);
        for inc in includes.iter_mut() {
            inc.push(fid);
        }
        includes.push(vec![]);
    }
    // bytes, and a few more helpers: Corfli as well, there when a file
    // uses one of their names (and the program hasn't its own)
    {
        let fid = srcs.len() as u32;
        let (mut ast, errs) = parser::parse_file(BYTES_PRELUDE, fid);
        let mine = |name: &str| {
            asts.iter().any(|a| a.items.iter().any(|it| matches!(it, ast::Item::Fn(f) if f.name == name && f.recv.is_none())))
        };
        let names: Vec<String> = ast.items.iter().filter_map(|it| match it {
            ast::Item::Fn(f) if f.vis != ast::Vis::Priv && !mine(&f.name) => Some(f.name.clone()),
            _ => None,
        }).collect();
        if names.iter().any(|n| srcs.iter().any(|s| has_word(&s.text, n))) {
            ast.items.retain(|it| match it {
                ast::Item::Fn(f) => f.vis == ast::Vis::Priv || names.contains(&f.name),
                _ => true,
            });
            diags.extend(errs);
            srcs.push(SourceFile::new("<bytes>".to_string(), BYTES_PRELUDE.into()));
            asts.push(ast);
            for inc in includes.iter_mut() {
                inc.push(fid);
            }
            includes.push(vec![]);
        }
    }
    // the list helpers (xs.sum(), xs + ys...): Corfli too, each made for
    // the list types a program uses it with (see Checker::template)
    {
        let fid = srcs.len() as u32;
        // (its text only: the checker parses it the first time a program
        // needs one of them, and most small programs never do)
        let _ = fid;
        let text = format!("{}{}", LIST_TEMPLATES, map_templates());
        srcs.push(SourceFile::new("<lists>".to_string(), text));
        asts.push(ast::FileAst { items: vec![], top: vec![] });
        includes.push(vec![]);
    }
    Loaded { srcs, unit: check::Unit { files: asts, includes, entry: 0 }, diags }
}

/// Bytes to and from strings and files, the program's environment, and
/// what kind of letter a char is.
const BYTES_PRELUDE: &str = "\
// A string's bytes (UTF-8).
fn to_bytes(string s) -> byte[] {
    byte[] out := []
    for c in s {
        v := int(c)
        if v < 0x80 {
            out.add(byte(v))
        } else if v < 0x800 {
            out.add(byte(0xC0 | v >> 6))
            out.add(byte(0x80 | v & 63))
        } else if v < 0x10000 {
            out.add(byte(0xE0 | v >> 12))
            out.add(byte(0x80 | v >> 6 & 63))
            out.add(byte(0x80 | v & 63))
        } else {
            out.add(byte(0xF0 | v >> 18))
            out.add(byte(0x80 | v >> 12 & 63))
            out.add(byte(0x80 | v >> 6 & 63))
            out.add(byte(0x80 | v & 63))
        }
    }
    return out
}

// The string that bytes (UTF-8) spell; a byte that isn't part of a
// letter becomes the replacement mark. With `from` and `upto`: only
// those bytes (from the first, up to but not the second).
fn from_bytes(byte[] b, int from := 0, int upto := -1) -> string {
    end := upto
    if end < 0 or end > b.len {
        end = b.len
    }
    start := max(from, 0)
    if start >= end {
        return \"\"
    }
    if os != \"web\" {
        // plain English letters, digits and signs need no working out:
        // the bytes are the string
        plain := true
        for k in start..end {
            if b[k] >= 128 {
                plain = false
                break
            }
        }
        if plain {
            return unsafe memory_text(unsafe memory(b) + start, end - start)
        }
    }
    out := \"\"
    i := start
    while i < end {
        v := int(b[i])
        more := 0
        if v < 0x80 {
            more = 0
        } else if v >= 0xC2 and v < 0xE0 {
            v = v & 31
            more = 1
        } else if v >= 0xE0 and v < 0xF0 {
            v = v & 15
            more = 2
        } else if v >= 0xF0 and v < 0xF5 {
            v = v & 7
            more = 3
        } else {
            v = 0xFFFD
        }
        i += 1
        k := 0
        while k < more {
            if i >= end or int(b[i]) & 0xC0 != 0x80 {
                v = 0xFFFD
                break
            }
            v = v << 6 | int(b[i]) & 63
            i += 1
            k += 1
        }
        out += \"{char(v)}\"
    }
    return out
}

priv fn __bytes_path(string path) -> byte[] {
    byte[] out := []
    if os == \"windows\" {
        for c in path {
            v := int(c)
            if v >= 0x10000 {
                v -= 0x10000
                hi := 0xD800 + (v >> 10)
                lo := 0xDC00 + (v & 0x3FF)
                out.add(byte(hi & 255))
                out.add(byte(hi >> 8))
                out.add(byte(lo & 255))
                out.add(byte(lo >> 8))
            } else {
                out.add(byte(v & 255))
                out.add(byte(v >> 8))
            }
        }
        out.add(0)
        out.add(0)
        return out
    }
    out := to_bytes(path)
    out.add(0)
    return out
}

// A file's bytes as they are (read_file is for text). Stops with an
// error if the file can't be read.
fn read_bytes(string path) -> byte[] {
    byte[] out := []
    name := __bytes_path(path)
    byte[] buf := [0].repeat(65536)
    if os == \"windows\" {
        h := unsafe win(\"CreateFileW\", unsafe memory(name), 0x80000000, 1, 0, 3, 0x80, 0)
        if h == -1 {
            fail(\"can't read {path}\")
        }
        while true {
            byte[] got := [0].repeat(8)
            r := unsafe win(\"ReadFile\", h, unsafe memory(buf), buf.len, unsafe memory(got), 0) & 0xFFFFFFFF
            n := int(got[0]) | int(got[1]) << 8 | int(got[2]) << 16
            if r == 0 or n <= 0 {
                break
            }
            out.extend(buf.slice(0, n))
        }
        unsafe win(\"CloseHandle\", h)
        return out
    }
    fd := unsafe sys(2, unsafe memory(name), 0, 0)
    if fd < 0 {
        fail(\"can't read {path}\")
    }
    while true {
        r := unsafe sys(0, fd, unsafe memory(buf), buf.len)
        if r == -4 {
            continue
        }
        if r <= 0 {
            break
        }
        out.extend(buf.slice(0, int(r)))
    }
    unsafe sys(3, fd)
    return out
}

// Writes bytes to a file as they are (write_file is for text); runnable:
// the file can be run as a program (Linux). Stops with an error if the
// file can't be written.
fn write_bytes(string path, byte[] data, bool runnable := false) {
    name := __bytes_path(path)
    done := 0
    if os == \"windows\" {
        h := unsafe win(\"CreateFileW\", unsafe memory(name), 0x40000000, 0, 0, 2, 0x80, 0)
        if h == -1 {
            fail(\"can't write {path}\")
        }
        while done < data.len {
            byte[] wrote := [0].repeat(8)
            r := unsafe win(\"WriteFile\", h, unsafe memory(data) + done, data.len - done, unsafe memory(wrote), 0) & 0xFFFFFFFF
            n := int(wrote[0]) | int(wrote[1]) << 8 | int(wrote[2]) << 16 | int(wrote[3]) << 24
            if r == 0 or n <= 0 {
                unsafe win(\"CloseHandle\", h)
                fail(\"can't write {path}\")
            }
            done += n
        }
        unsafe win(\"CloseHandle\", h)
        return
    }
    mode := 0x1a4
    if runnable {
        mode = 0x1ed
    }
    fd := unsafe sys(2, unsafe memory(name), 0x241, mode)
    if fd < 0 {
        fail(\"can't write {path}\")
    }
    while done < data.len {
        r := unsafe sys(1, fd, unsafe memory(data) + done, data.len - done)
        if r == -4 {
            continue
        }
        if r <= 0 {
            unsafe sys(3, fd)
            fail(\"can't write {path}\")
        }
        done += int(r)
    }
    unsafe sys(3, fd)
    if runnable {
        unsafe sys(90, unsafe memory(name), 0x1ed)
    }
}

// An environment variable's value (\"\" if there's none by that name).
fn env(string name) -> string {
    if os == \"windows\" {
        wide := __bytes_path(name)
        byte[] buf := [0].repeat(65536)
        n := int(unsafe win(\"GetEnvironmentVariableW\", unsafe memory(wide), unsafe memory(buf), 32768) & 0xFFFFFFFF)
        out := \"\"
        if n > 0 and n < 32768 {
            k := 0
            while k < n {
                v := int(buf[2 * k]) | int(buf[2 * k + 1]) << 8
                if v >= 0xD800 and v < 0xDC00 and k + 1 < n {
                    lo := int(buf[2 * k + 2]) | int(buf[2 * k + 3]) << 8
                    v = 0x10000 + ((v - 0xD800) << 10) + (lo - 0xDC00)
                    k += 1
                }
                out += \"{char(v)}\"
                k += 1
            }
        }
        return out
    }
    text := try read_bytes(\"/proc/self/environ\")
    if text == none {
        return \"\"
    }
    for entry in from_bytes(text.value).split(\"\\0\") {
        if entry.starts_with(\"{name}=\") {
            return entry.slice(name.len + 1, entry.len)
        }
    }
    return \"\"
}

// What kind of letter a char is (English letters and digits).
fn is_digit(char c) -> bool {
    return c >= '0' and c <= '9'
}

fn is_upper(char c) -> bool {
    return c >= 'A' and c <= 'Z'
}

fn is_lower(char c) -> bool {
    return c >= 'a' and c <= 'z'
}

fn is_letter(char c) -> bool {
    return (c >= 'a' and c <= 'z') or (c >= 'A' and c <= 'Z')
}

fn is_space(char c) -> bool {
    return c == ' ' or c == '\\t' or c == '\\n' or c == '\\r'
}
";

/// The map helpers, in Corfli like the list ones: a map is a struct of
/// three lists, its keys and values in the order they were added, and
/// `slots`, a hash table (open addressing, a power of two long, at most
/// half full) of each key's place + 1 (0: empty). One set for each kind
/// of key, which differ in how a key is hashed: strings (FNV-1a over the
/// letters), whole numbers, and chars and enums (as their numbers). The
/// sums stay inside int.long, so a debug build's overflow checks pass.
fn map_templates() -> String {
    // A map is its keys and its values, in the order they were added, and
    // slots: a hash table of where each key is (0 empty, else its place +
    // 1). A removed key stays in the lists, marked in `gone` (made the first
    // time one is removed, as long as keys), and counted in `dead`, until
    // the lists are next made bigger: then they're tidied up. Removing the
    // key added last takes it out at once. Its slot is emptied and the keys
    // after it in its run move up where they can (Knuth's algorithm R), so
    // no slot is left marked: a table filling up with marks would let a
    // search for a missing key go round for ever.
    let mix = "h = ((h ^ (h >> 32)) & 4294967295) * 165998001\n h = h ^ (h >> 29)";
    let kinds = [
        ("s", "h = __hash(KEY)".to_string()),
        ("i", format!("h = int.long(KEY)\n {}", mix)),
        ("c", format!("h = int.long(int(KEY))\n {}", mix)),
    ];
    // sets idx to where KEY is in m.keys (-1: nowhere), `at` to its slot
    // (or the empty one it would take)
    let find = "idx = -1
 n = m.slots.len
 if n > 0 {
  HASH
  at = int(h & (n - 1))
  s = m.slots[at]
  while s != 0 {
   if s > 0 and m.keys[s - 1] == KEY {
    idx = s - 1
    break
   }
   at = (at + 1) & (n - 1)
   s = m.slots[at]
  }
 }
";
    // a new table for the keys there are, the removed ones left out
    let place = "if m.dead > 0 {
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
   HASHKEY
   at = int(h & (n - 1))
   while m.slots[at] != 0 { at = (at + 1) & (n - 1) }
   m.slots[at] = j + 1
  }
";
    let set = "FIND
 if idx >= 0 {
  m.values[idx] = VAL
 } else {
  m.keys.add(KEY)
  m.values.add(VAL)
  if m.dead > 0 { m.gone.add(0) }
  if m.keys.len * 2 > n {
   PLACE
  } else {
   m.slots[at] = m.keys.len
  }
 }
";
    let remove = "FIND
 if idx >= 0 {
  i := at
  j := at
  while true {
   j = (j + 1) & (n - 1)
   s = m.slots[j]
   if s == 0 { break }
   HASHAT
   r := int(h & (n - 1))
   if (j > i and (r <= i or r > j)) or (j < i and r <= i and r > j) {
    m.slots[i] = s
    i = j
   }
  }
  m.slots[i] = 0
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
";
    let head = "int.long h := 0\n idx := -1\n n := 0\n at := 0\n s := 0\n";
    let mut out = String::from(
        "fn __map_clear(mut int m) {\n m.keys.clear()\n m.values.clear()\n m.slots.clear()\n m.gone.clear()\n m.dead = 0\n}\n\
fn __map_len(int m) {\n return m.keys.len - m.dead\n}\n\
fn __map_keys(int m) {\n if m.dead == 0 { return m.keys }\n out := m.keys.slice(0, 0)\n for i, k in m.keys {\n  if m.gone[i] == 0 { out.add(k) }\n }\n return out\n}\n\
fn __map_values(int m) {\n if m.dead == 0 { return m.values }\n out := m.values.slice(0, 0)\n for i, v in m.values {\n  if m.gone[i] == 0 { out.add(v) }\n }\n return out\n}\n",
    );
    for (kind, hash) in kinds {
        let find_k = find.replace("HASH", &hash).replace("KEY", "k");
        let place_k = place.replace("HASHKEY", &hash.replace("KEY", "key"));
        let set_k = |key: &str, val: &str| set.replace("FIND", &find.replace("HASH", &hash)).replace("PLACE", &place_k).replace("KEY", key).replace("VAL", val);
        out.push_str(&format!("fn __map_find_{kind}(int m, int k) {{\n {head} {find_k} return idx\n}}\n"));
        out.push_str(&format!("fn __map_has_{kind}(int m, int k) {{\n {head} {find_k} return idx >= 0\n}}\n"));
        out.push_str(&format!("fn __map_at_{kind}(int m, int k) {{\n {head} {find_k} if idx < 0 {{ fail(\"this map has no key {{k}}\") }}\n return m.values[idx]\n}}\n"));
        out.push_str(&format!("fn __map_get_{kind}(int m, int k, int d) {{\n {head} {find_k} if idx < 0 {{ return d }}\n return m.values[idx]\n}}\n"));
        out.push_str(&format!("fn __map_set_{kind}(mut int m, int k, int v) {{\n {head} {}}}\n", set_k("k", "v")));
        out.push_str(&format!("fn __map_from_{kind}(int ks, int vs, int m0) {{\n m := m0\n {head} for q, k in ks {{\n {} }}\n return m\n}}\n", set_k("k", "vs[q]")));
        out.push_str(&format!("fn __map_remove_{kind}(mut int m, int k) {{\n {head} {}}}\n", remove.replace("FIND", &find_k).replace("HASHAT", &hash.replace("KEY", "m.keys[s - 1]"))));
        // two maps are equal when they have the same keys, each with an
        // equal value (in any order)
        out.push_str(&format!(
            "fn __map_eq_{kind}(int o, int m) {{\n {head} if o.keys.len - o.dead != m.keys.len - m.dead {{ return false }}\n for q, k in o.keys {{\n  if o.dead > 0 and o.gone[q] != 0 {{ continue }}\n {find_k}  if idx < 0 {{ return false }}\n  if m.values[idx] != o.values[q] {{ return false }}\n }}\n return true\n}}\n"
        ));
    }
    out
}

/// The types written here are stand-ins: each helper is checked with the
/// types it's used with.
const LIST_TEMPLATES: &str = "\
fn __sum_i(int xs) {
    int.long t := 0
    for x in xs { t += x }
    return t
}
fn __sum_u(int xs) {
    unsigned int.long t := 0
    for x in xs { t += x }
    return t
}
fn __sum_d(int xs) {
    t := 0.0
    for x in xs { t += x }
    return t
}
fn __min(int xs) {
    best := xs[0]
    for x in xs {
        if x < best { best = x }
    }
    return best
}
fn __max(int xs) {
    best := xs[0]
    for x in xs {
        if x > best { best = x }
    }
    return best
}
fn __count(int xs, int v) {
    n := 0
    for x in xs {
        if x == v { n++ }
    }
    return n
}
fn __sorted(int xs) {
    out := xs.slice(0, xs.len)
    out.sort()
    return out
}
fn __reversed(int xs) {
    out := xs.slice(0, xs.len)
    out.reverse()
    return out
}
fn __concat(int xs, int ys) {
    out := xs.slice(0, xs.len)
    for y in ys { out.add(y) }
    return out
}
fn __delete(mut int xs, int v) {
    i := xs.find(v)
    if i < 0 { return false }
    gone := xs.remove(i)
    return true
}
";

/// `t := term` is a terminal of its own: `t.run(cmd)` keeps what the
/// command prints in `t.output`, where no other term sees it.
const TERM_PRELUDE: &str = "\
struct term {
    string output
}

fn term.run(mut self, string command) -> int {
    self.output += __term_capture(command)
    return __term_code()
}

fn term.clear(mut self) {
    self.output = \"\"
}
";

/// `t := timer` is a stopwatch of its own; `timer` alone is one for the
/// whole program (a global the checker adds, see Checker::timer_global).
/// stop() works out how long it ran since start(), from clock().
const TIMER_PRELUDE: &str = "\
struct timer {
    int.long ns
    double us
    double ms
    double s
    string output
    int.long started
    bool running
}

fn timer.start(mut self) {
    self.running = true
    self.started = clock()
}

fn timer.stop(mut self) {
    now := clock()
    if self.running {
        self.ns = now - self.started
        self.running = false
    }
    self.us = double(self.ns) / 1000.0
    self.ms = double(self.ns) / 1000000.0
    self.s = double(self.ns) / 1000000000.0
    self.output = __timer_text(self.ns)
}

fn __timer_text(int.long ns) -> string {
    if ns < 1000 {
        return \"{ns} ns\"
    }
    if ns < 1000000 {
        return \"{double(ns) / 1000.0:.3} µs\"
    }
    if ns < 1000000000 {
        return \"{double(ns) / 1000000.0:.3} ms\"
    }
    return \"{double(ns) / 1000000000.0:.3} s\"
}
";

/// `word` in `text`, not as part of a longer name.
fn has_word(text: &str, word: &str) -> bool {
    let b = text.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    text.match_indices(word).any(|(i, _)| (i == 0 || !ident(b[i - 1])) && b.get(i + word.len()).map(|&c| !ident(c)).unwrap_or(true))
}

fn report(diags: &[Diag], srcs: &[SourceFile]) {
    let st = Style { color: std::io::stderr().is_terminal() };
    for d in diags {
        eprint!("{}", diag::render(d, srcs, &st));
        eprintln!();
    }
}

/// Front end: returns the checked program or prints the errors and stops.
/// CORFLI_TIME=1: how long each stage of a build took, on stderr.
pub(crate) fn stage(name: &str) {
    use std::sync::Mutex;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if std::env::var_os("CORFLI_TIME").is_none() {
        return;
    }
    let mut last = LAST.lock().unwrap();
    let now = Instant::now();
    if let Some(t) = *last {
        eprintln!("  {:>8.1} ms  {}", (now - t).as_secs_f64() * 1000.0, name);
    }
    *last = Some(now);
}

fn front(p: &Project) -> (ir::Program, Vec<SourceFile>) {
    match compile(p) {
        Ok(r) => r,
        Err(()) => process::exit(1),
    }
}

/// Front end: the checked program, or Err after printing the errors.
fn compile(p: &Project) -> Result<(ir::Program, Vec<SourceFile>), ()> {
    stage("start");
    let l = load(&p.entry, &p.root);
    stage("read and parse");
    let mut diags = l.diags;
    let mut prog = None;
    if diags.is_empty() {
        let (pr, mut d) = check::Checker::new(&l.unit, &l.srcs).run();
        stage("check");
        diags.append(&mut d);
        if let Some(mut pr) = pr {
            for f in &pr.funcs {
                diags.extend(flow::check(f, &pr.globals, &l.srcs));
            }
            stage("flow");
            prune::enum_cases(&mut pr);
            moves::run(&mut pr);
            prog = Some(pr);
        }
    }
    if !diags.is_empty() {
        report(&diags, &l.srcs);
        let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
        let n = diags.len();
        eprintln!("{}: couldn't compile {} ({} error{})", st.red("error"), p.name, n, if n == 1 { "" } else { "s" });
        return Err(());
    }
    Ok((prog.unwrap(), l.srcs))
}

/// Makes the executable for a checked program; gives back its size.
fn write_exe(prog: &ir::Program, srcs: &[SourceFile], a: &Args, out: &Path) -> usize {
    let mut img = codegen::generate(prog, srcs, &codegen::Opts { os: a.os, debug: a.debug, optimize: !a.debug && !a.no_opt, obf: a.obf });
    let bytes = match a.os {
        Os::Linux => elf::write(&mut img),
        Os::Windows => pe::write(&mut img),
    };
    stage("runtime and file");
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).unwrap_or_else(|e| fail(&format!("can't make {}: {}", parent.display(), e)));
        }
    }
    let _ = fs::remove_file(out);
    fs::write(out, &bytes).unwrap_or_else(|e| fail(&format!("can't write {}: {}", out.display(), e)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(out, fs::Permissions::from_mode(0o755));
    }
    bytes.len()
}

fn build(a: &Args) -> PathBuf {
    let t0 = Instant::now();
    let p = project(a);
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let mode = if a.debug { "debug" } else { "release" };
    let target = if a.wasm {
        ", wasm".to_string()
    } else if a.os == host() {
        String::new()
    } else {
        format!(", {}", a.os.name())
    };
    eprintln!("  {} {} ({}{})", st.green("compiling"), p.name, mode, target);
    let (prog, srcs) = front(&p);
    if a.wasm {
        return build_wasm(a, &p, &prog, &srcs, t0);
    }
    let out = match &a.out {
        // a Windows program named without an extension gets .exe, or
        // Windows won't run it by that name
        Some(o) if a.os == Os::Windows && o.extension().is_none() => o.with_extension("exe"),
        Some(o) => o.clone(),
        None => {
            let dir = if a.debug { p.out_dir.join("debug") } else { p.out_dir.clone() };
            let file = if a.os == Os::Windows { format!("{}.exe", p.name) } else { p.name.clone() };
            dir.join(file)
        }
    };
    let size = write_exe(&prog, &srcs, a, &out);
    let shown = out.strip_prefix(std::env::current_dir().unwrap_or_default()).unwrap_or(&out).display().to_string();
    eprintln!("   {} {}  {} bytes  ({:.2}s)", st.green("->"), shown, size, t0.elapsed().as_secs_f64());
    out
}

/// `corfli build --wasm`: name.wasm, and name.js beside it: the runtime,
/// which runs the program under Node (`node name.js`) and is what a web
/// page loads to run it in a browser.
fn build_wasm(a: &Args, p: &Project, prog: &ir::Program, srcs: &[SourceFile], t0: Instant) -> PathBuf {
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let bytes = match wasm::generate(prog, srcs, a.debug) {
        Ok(b) => b,
        Err(diags) => {
            report(&diags, srcs);
            let n = diags.len();
            eprintln!("{}: couldn't build {} for wasm ({} error{})", st.red("error"), p.name, n, if n == 1 { "" } else { "s" });
            process::exit(1);
        }
    };
    let out = match &a.out {
        Some(o) => o.with_extension("wasm"),
        None => (if a.debug { p.out_dir.join("debug") } else { p.out_dir.clone() }).join(format!("{}.wasm", p.name)),
    };
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).unwrap_or_else(|e| fail(&format!("can't make {}: {}", parent.display(), e)));
        }
    }
    fs::write(&out, &bytes).unwrap_or_else(|e| fail(&format!("can't write {}: {}", out.display(), e)));
    let js = out.with_extension("js");
    let file = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let loader = format!(
        "{}\nif (typeof require !== \"undefined\" && typeof module !== \"undefined\" && require.main === module) {{\n  corfliNode(require(\"path\").join(__dirname, {:?}), process.argv.slice(2));\n}}\n",
        wasm::RUNTIME,
        file
    );
    fs::write(&js, loader).unwrap_or_else(|e| fail(&format!("can't write {}: {}", js.display(), e)));
    let shown = out.strip_prefix(std::env::current_dir().unwrap_or_default()).unwrap_or(&out).display().to_string();
    eprintln!("   {} {}  {} bytes, with its .js  ({:.2}s)", st.green("->"), shown, bytes.len(), t0.elapsed().as_secs_f64());
    // a program that draws on a page (the corgame module): the page too,
    // all in one file, to open in a browser
    if bytes.windows(4).any(|w| w == b"web$") {
        let html = out.with_extension("html");
        let page = format!(
            "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>html, body {{ height: 100%; margin: 0; background: #111; }} body {{ display: grid; place-items: center; }} canvas {{ outline: 0; max-width: 100vw; max-height: 100vh; }}</style>\n</head>\n<body>\n<canvas id=\"game\"></canvas>\n<button id=\"full\" style=\"position: fixed; top: 8px; right: 8px; font: 13px system-ui, sans-serif; color: #ccc; background: #222; border: 1px solid #444; border-radius: 4px; padding: 4px 9px; cursor: pointer;\">Full screen</button>\n<script>\n{}</script>\n<script>\ncorfliPlay(\"{}\", document.getElementById(\"game\"));\ndocument.getElementById(\"full\").onclick = () => corfliFullscreen(document.getElementById(\"game\"));\n</script>\n</body>\n</html>\n",
            p.name,
            wasm::RUNTIME,
            base64(&bytes)
        );
        fs::write(&html, page).unwrap_or_else(|e| fail(&format!("can't write {}: {}", html.display(), e)));
        let shown = html.strip_prefix(std::env::current_dir().unwrap_or_default()).unwrap_or(&html).display().to_string();
        eprintln!("   {} {}  the whole game in one page: open it in a browser", st.green("->"), shown);
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for c in bytes.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(ABC[(v >> 18) as usize] as char);
        out.push(ABC[(v >> 12 & 63) as usize] as char);
        out.push(if c.len() > 1 { ABC[(v >> 6 & 63) as usize] as char } else { '=' });
        out.push(if c.len() > 2 { ABC[(v & 63) as usize] as char } else { '=' });
    }
    out
}

// ---------- tests ----------

/// The test programs: a file, every .cfl in a folder, or the project's tests/.
fn test_files(a: &Args) -> (PathBuf, Vec<PathBuf>) {
    let dir = match &a.file {
        Some(f) if f.is_file() => return (f.parent().unwrap_or(Path::new(".")).to_path_buf(), vec![f.clone()]),
        Some(f) if f.is_dir() => f.clone(),
        Some(f) => fail(&format!("can't find {}", f.display())),
        None => {
            let mut dir = std::env::current_dir().unwrap_or_else(|_| fail("can't read the current folder"));
            loop {
                if dir.join("corfli.toml").is_file() {
                    break dir.join("tests");
                }
                if !dir.pop() {
                    fail("there's no corfli.toml here or above; name a test file or folder: corfli test tests/");
                }
            }
        }
    };
    let mut files = vec![];
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "cfl").unwrap_or(false) {
                files.push(p);
            } else if p.is_dir() && p.join("main.cfl").is_file() {
                files.push(p.join("main.cfl"));
            }
        }
    }
    files.sort();
    (dir, files)
}

/// `corfli test`: builds and runs each test program. A test passes when it
/// ends with code 0 and, if there's a NAME.out next to it, prints exactly
/// that. NAME.in, if there is one, is its input.
fn cmd_test(a: &Args) {
    if a.os != host() {
        fail(&format!("tests run on this computer; build a {} program with `corfli build {}` instead", a.os.name(), if a.os == Os::Windows { "-w" } else { "-l" }));
    }
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    let (dir, files) = test_files(a);
    if files.is_empty() {
        fail(&format!(
            "no tests in {}\n  a test is a .cfl program there; it passes when it ends without an error\n  (use assert(...) to check things)",
            dir.display()
        ));
    }
    // a project's test programs go to out/tests, others next to them in out/
    let out_dir = match dir.parent() {
        Some(p) if p.join("corfli.toml").is_file() && dir.file_name().map(|n| n == "tests").unwrap_or(false) => p.join("out").join("tests"),
        _ => dir.join("out"),
    };
    let t0 = Instant::now();
    eprintln!("  {} {} program{} in {}", st.green("testing"), files.len(), if files.len() == 1 { "" } else { "s" }, dir.display());
    let (mut passed, mut failed) = (0, 0);
    for f in &files {
        let is_main = f.file_name().map(|n| n == "main.cfl").unwrap_or(false);
        let base = if is_main { f.parent().unwrap().to_path_buf() } else { f.with_extension("") };
        let name = base.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let root = f.parent().unwrap_or(Path::new(".")).to_path_buf();
        let p = Project { name: name.clone(), out_dir: out_dir.clone(), entry: f.clone(), root };
        let exe = out_dir.join(if a.os == Os::Windows { format!("{}.exe", name) } else { name.clone() });
        let problem = match compile(&p) {
            Err(()) => Some(String::from("it doesn't compile (see above)")),
            Ok((prog, srcs)) => {
                write_exe(&prog, &srcs, a, &exe);
                let input = fs::read(base.with_extension("in")).unwrap_or_default();
                match process::Command::new(&exe).stdin(process::Stdio::piped()).stdout(process::Stdio::piped()).stderr(process::Stdio::piped()).spawn() {
                    Err(e) => Some(format!("couldn't start it: {}", e)),
                    Ok(mut child) => {
                        use std::io::Write;
                        let _ = child.stdin.take().unwrap().write_all(&input);
                        let r = child.wait_with_output().unwrap_or_else(|e| fail(&format!("couldn't run {}: {}", name, e)));
                        let out = String::from_utf8_lossy(&r.stdout);
                        let err = String::from_utf8_lossy(&r.stderr);
                        let want = fs::read_to_string(base.with_extension("out")).ok();
                        if !r.status.success() {
                            let code = r.status.code().map(|c| format!("code {}", c)).unwrap_or_else(|| "a signal".into());
                            Some(format!("it ended with {}\n{}", code, err.trim_end()))
                        } else if let Some(w) = want.filter(|w| *w != out) {
                            let line = w.lines().zip(out.lines()).position(|(x, y)| x != y).unwrap_or(w.lines().count().min(out.lines().count()));
                            Some(format!(
                                "its output differs from {}.out at line {}\n  want: {}\n  got:  {}",
                                name,
                                line + 1,
                                w.lines().nth(line).unwrap_or("(nothing)"),
                                out.lines().nth(line).unwrap_or("(nothing)")
                            ))
                        } else {
                            None
                        }
                    }
                }
            }
        };
        match problem {
            None => {
                passed += 1;
                eprintln!("    {}      {}", st.green("ok"), name);
            }
            Some(why) => {
                failed += 1;
                eprintln!("    {}  {}", st.red("FAILED"), name);
                for l in why.lines() {
                    eprintln!("            {}", l);
                }
            }
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    if failed > 0 {
        eprintln!("  {} {} of {} ({:.2}s)", st.red("failed"), failed, passed + failed, secs);
        process::exit(1);
    }
    eprintln!("  {} all {} ({:.2}s)", st.green("passed"), passed, secs);
}

fn cmd_run(a: &Args) {
    if a.wasm {
        // a wasm program runs under Node here
        let out = build(a);
        let js = out.with_extension("js");
        if out.with_extension("html").is_file() && fs::read(&out).is_ok_and(|b| b.windows(4).any(|w| w == b"web$")) {
            eprintln!("  this program draws on a web page: open {} in a browser to run it", out.with_extension("html").display());
            return;
        }
        match process::Command::new("node").arg(&js).args(&a.rest).status() {
            Ok(s) => process::exit(s.code().unwrap_or(1)),
            Err(_) => fail(&format!("a wasm program needs Node to run here (it's built: {}); or open it from a web page", js.display())),
        }
    }
    if a.os != host() {
        fail(&format!("a {} program can't run on this computer; build it with `corfli build {}` and copy it over", a.os.name(), if a.os == Os::Windows { "-w" } else { "-l" }));
    }
    let out = build(a);
    let exe = if out.is_absolute() || out.components().count() > 1 { out.clone() } else { Path::new(".").join(&out) };
    match process::Command::new(&exe).args(&a.rest).status() {
        Ok(s) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = s.signal() {
                    process::exit(128 + sig);
                }
            }
            process::exit(s.code().unwrap_or(1));
        }
        Err(e) => fail(&format!("couldn't start {}: {}", exe.display(), e)),
    }
}

fn cmd_check(a: &Args) {
    let p = project(a);
    let _ = front(&p);
    let st = Style2 { st: Style { color: std::io::stderr().is_terminal() } };
    eprintln!("  {} {}: no errors", st.green("checked"), p.name);
}

// The compiler as a WebAssembly module, for a web page (the sandbox on
// corfli's site): the page hands over source files, asks for a build, and
// gets back a wasm program (see wasm.rs) or the errors as text. Built with
// `cargo build --release --target wasm32-unknown-unknown` (tools/web.sh).
//
//   corfli_alloc(n) -> ptr                 room for n bytes (to pass text in)
//   corfli_file(path, plen, text, tlen)    a source file, kept in memory
//   corfli_compile(entry, len) -> 1 or 0   builds; 1: a program, 0: errors
//   corfli_compile_for(entry, len, target) the same for a target: 0 wasm,
//                                          1 a Linux program, 2 a Windows .exe
//   corfli_out() / corfli_out_len()        the program's bytes, or the errors
//   corfli_reset()                         forgets the files (not the modules)
//
// The modules that come with corfli are there from the start, under
// /modules, so `include modules/table` works with nothing added.

use std::path::Path;
use std::sync::Mutex;

use crate::diag::Style;

static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static READY: Mutex<bool> = Mutex::new(false);

fn modules_in() {
    let mut ready = READY.lock().unwrap();
    if *ready {
        return;
    }
    for m in crate::modules::BUILTIN {
        for (file, text) in m.files {
            crate::vfs::add(&format!("/modules/{}/{}", m.name, file), text.to_string());
        }
    }
    *ready = true;
}

unsafe fn text(ptr: *const u8, len: usize) -> String {
    String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
}

#[no_mangle]
pub extern "C" fn corfli_alloc(n: usize) -> *mut u8 {
    let mut v: Vec<u8> = Vec::with_capacity(n.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// The pointers come from corfli_alloc, with these lengths.
#[no_mangle]
pub unsafe extern "C" fn corfli_file(path: *const u8, plen: usize, body: *const u8, blen: usize) {
    modules_in();
    crate::vfs::add(&text(path, plen), text(body, blen));
}

#[no_mangle]
pub extern "C" fn corfli_reset() {
    crate::vfs::clear_except("/modules");
}

/// What to build: a wasm program (0), a Linux one (1) or a Windows .exe (2).
fn build(entry: &str, target: i32) -> Result<Vec<u8>, String> {
    modules_in();
    crate::check::set_target(target == 2);
    crate::check::set_target_web(target == 0);
    let l = crate::load(Path::new(entry), Path::new("/"));
    let st = Style { color: false };
    let mut diags = l.diags;
    let mut prog = None;
    if diags.is_empty() {
        let (pr, mut d) = crate::check::Checker::new(&l.unit, &l.srcs).run();
        diags.append(&mut d);
        if let Some(mut pr) = pr {
            for f in &pr.funcs {
                diags.extend(crate::flow::check(f, &pr.globals, &l.srcs));
            }
            crate::prune::enum_cases(&mut pr);
            crate::moves::run(&mut pr);
            prog = Some(pr);
        }
    }
    if diags.is_empty() && target != 0 {
        // the same program the corfli tool makes: its machine code and
        // the file around it are written here, by this compiler alone
        let os = if target == 2 { crate::codegen::Os::Windows } else { crate::codegen::Os::Linux };
        let mut img = crate::codegen::generate(prog.as_ref().unwrap(), &l.srcs, &crate::codegen::Opts { os, debug: false, optimize: true, obf: 0 });
        return Ok(match os {
            crate::codegen::Os::Linux => crate::elf::write(&mut img),
            crate::codegen::Os::Windows => crate::pe::write(&mut img),
        });
    }
    if diags.is_empty() {
        match crate::wasm::generate(prog.as_ref().unwrap(), &l.srcs, false) {
            Ok(bytes) => return Ok(bytes),
            Err(d) => diags = d,
        }
    }
    let mut out = String::new();
    for d in &diags {
        out.push_str(&crate::diag::render(d, &l.srcs, &st));
        out.push('\n');
    }
    let n = diags.len();
    out.push_str(&format!("error: couldn't compile ({} error{})\n", n, if n == 1 { "" } else { "s" }));
    Err(out)
}

/// # Safety
/// The pointer comes from corfli_alloc, with this length.
#[no_mangle]
pub unsafe extern "C" fn corfli_compile(entry: *const u8, len: usize) -> i32 {
    corfli_compile_for(entry, len, 0)
}

/// As corfli_compile, for a target: 0 wasm, 1 Linux, 2 Windows.
///
/// # Safety
/// The pointer comes from corfli_alloc, with this length.
#[no_mangle]
pub unsafe extern "C" fn corfli_compile_for(entry: *const u8, len: usize, target: i32) -> i32 {
    let entry = text(entry, len);
    let (ok, bytes) = match build(&entry, target) {
        Ok(b) => (1, b),
        Err(e) => (0, e.into_bytes()),
    };
    *OUT.lock().unwrap() = bytes;
    ok
}

#[no_mangle]
pub extern "C" fn corfli_out() -> *const u8 {
    OUT.lock().unwrap().as_ptr()
}

#[no_mangle]
pub extern "C" fn corfli_out_len() -> usize {
    OUT.lock().unwrap().len()
}

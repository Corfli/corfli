// The WebAssembly target: `corfli build --wasm` turns a checked program
// into a .wasm module, run by the small JavaScript runtime in wasm_rt.js
// (in a browser, or with Node).
//
// Numbers are wasm's own (i32, i64, f64) and arithmetic is done in wasm.
// Strings, lists, structs and optionals are values of the runtime's
// (externref): a string is a JavaScript string, a list or a struct an
// array. The runtime's garbage collector frees them, so nothing here
// tracks who owns what; a list or struct is copied where Corfli copies it
// (`b := a`), which keeps every variable its own value.
//
// A `mut` parameter goes in as a value and comes back as one more result
// of the call (wasm functions can give back several), stored into the
// caller's variable again. An error is a JavaScript exception thrown by
// the runtime; `try` catches it with wasm's catch_all.
//
// Not in this target yet: tasks (async / await), key(), term, the gui
// module and `unsafe` calls to the system. Using one is a compile error
// that says so. Threads run one after the other (they share nothing, so
// the results are the same).

use std::collections::HashMap;

use crate::ast::{BinOp, UnOp};
use crate::diag::{Diag, SourceFile, Span};
use crate::ir::*;
use crate::wasm_susp::{is_point, stmt_has};

/// The JavaScript that runs a wasm program (written next to it).
pub const RUNTIME: &str = include_str!("wasm_rt.js");

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const F64: u8 = 0x7C;
const REF: u8 = 0x6F;

/// One wasm instruction (calls keep their target by name until every
/// import is known).
#[derive(Clone, Debug)]
enum W {
    Op(u8),
    I32(i32),
    I64(i64),
    F64(f64),
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    CallRt(usize),
    CallFn(usize),
    /// block / loop / if / try with a result type (0x40: none)
    Block(u8),
    Loop,
    If(u8),
    Try,
    Else,
    CatchAll,
    End,
    Br(u32),
    BrIf(u32),
    Return,
    Unreachable,
    Drop,
    RefNull,
    RefIsNull,
    Select,
    /// in a state machine: back to its top, to run the state just set
    /// (the number: how many blocks are open around this, in its state)
    Dispatch(u32),
    Table(Vec<u32>, u32),
    /// the global that says whether the program is pausing or going on
    ModeGet,
    /// every variable of the function to the runtime, and back
    SaveFrame,
    RestoreFrame,
}

#[derive(Clone, Copy, PartialEq)]
enum Lbl {
    Other,
    Break,
    Continue,
}

fn vt(t: Ty) -> Option<u8> {
    Some(match t {
        Ty::Void | Ty::Never => return None,
        Ty::Str | Ty::List(_) | Ty::Struct(_) | Ty::Task(_) => REF,
        Ty::I64 | Ty::U64 | Ty::Addr => I64,
        Ty::F64 => F64,
        _ => I32,
    })
}

fn heap(t: Ty) -> bool {
    matches!(t, Ty::List(_) | Ty::Struct(_))
}

fn signed(t: Ty) -> bool {
    t.is_signed()
}

/// A value made fresh by the expression (nobody else holds it).
/// A list item that is a plain number in the runtime's lists as it is in
/// wasm (an int, a short, a byte, a char, an enum: 'i'; a double: 'd'),
/// read with an index that is 32 bits: the item's kind and wasm type.
fn plain_item(item: Ty, index: Ty) -> Option<(char, u8)> {
    if !matches!(index, Ty::I32 | Ty::I16 | Ty::U8 | Ty::U16) {
        return None;
    }
    match item {
        Ty::I32 | Ty::I16 | Ty::U8 | Ty::U16 | Ty::Char | Ty::Enum(_) => Some(('i', I32)),
        Ty::F64 => Some(('d', F64)),
        _ => None,
    }
}

/// An index as the program wrote it: the checker widens every index to
/// 64 bits, which a call out of wasm pays for; a 32-bit one goes as it is.
fn narrow_index(i: &Expr) -> &Expr {
    match &i.kind {
        EK::Cast(inner) if matches!(inner.ty, Ty::I32 | Ty::I16 | Ty::U8 | Ty::U16) => inner,
        _ => i,
    }
}

fn is_temp(e: &Expr) -> bool {
    match &e.kind {
        EK::Index(l, _) | EK::Field(l, _) | EK::OptValue(l) => is_temp(l),
        EK::Take(_) | EK::TakeField(..) | EK::ListLit(_) | EK::StructNew(..) | EK::Call(..) | EK::Method(..) | EK::AwaitAll(_) | EK::Await(_) | EK::ListPop(_) | EK::ListRemove(..) | EK::Concat(_) => true,
        _ => false,
    }
}

struct Module<'a> {
    prog: &'a Program,
    srcs: &'a [SourceFile],
    writes: Vec<crate::effects::Writes>,
    diags: Vec<Diag>,
    /// runtime imports: name (with its signature), parameter and result types
    imports: Vec<(String, Vec<u8>, Vec<u8>)>,
    import_ids: HashMap<String, usize>,
    /// string literals -> the global that holds each
    lits: Vec<String>,
    lit_ids: HashMap<String, u32>,
    /// wasm globals: types (the program's globals first, then literals)
    globals: Vec<u8>,
    /// (global, version) -> wasm global
    global_at: HashMap<(u32, u32), u32>,
    lit_base: u32,
    /// functions made: wasm function order -> program function
    order: Vec<usize>,
    fn_index: HashMap<usize, usize>,
    /// a debug build: a result that doesn't fit its type stops the program
    debug: bool,
    /// the functions that can pause (see wasm_susp.rs)
    susp: Vec<bool>,
    /// the functions started as tasks or threads: the runtime runs them
    /// by their number here
    spawned: Vec<usize>,
}

struct FnCx {
    code: Vec<W>,
    /// locals after the parameters
    locals: Vec<u8>,
    nparams: u32,
    local_at: HashMap<(u32, u32), u32>,
    labels: Vec<Lbl>,
    fid: usize,
    /// the mut parameters' locals, in order: given back with every return
    muts: Vec<u32>,
    /// a pausing function: built as a state machine. Its code so far by
    /// state (`code` is the state being written, `cur`), the local that
    /// holds the state, how many labels were open when it started, and
    /// for each loop that's part of the machine: where break and continue go
    machine: bool,
    segs: Vec<Vec<W>>,
    cur: usize,
    state: u32,
    base: usize,
    loops: Vec<(usize, usize)>,
}

impl FnCx {
    fn new_local(&mut self, t: u8) -> u32 {
        self.locals.push(t);
        self.nparams + self.locals.len() as u32 - 1
    }
    fn op(&mut self, b: u8) {
        self.code.push(W::Op(b));
    }
    fn push(&mut self, w: W) {
        self.code.push(w);
    }
    fn open(&mut self, w: W, l: Lbl) {
        self.code.push(w);
        self.labels.push(l);
    }
    fn close(&mut self) {
        self.code.push(W::End);
        self.labels.pop();
    }
    fn depth_of(&self, idx: usize) -> u32 {
        (self.labels.len() - 1 - idx) as u32
    }
    fn nearest(&self, l: Lbl) -> Option<u32> {
        self.labels.iter().rposition(|x| *x == l).map(|i| self.depth_of(i))
    }
}

impl<'a> Module<'a> {
    fn rt(&mut self, name: &str, params: &[u8], results: &[u8]) -> W {
        let code = |ts: &[u8]| -> String {
            ts.iter()
                .map(|t| match *t {
                    I32 => 'i',
                    I64 => 'l',
                    F64 => 'd',
                    _ => 'r',
                })
                .collect()
        };
        let key = format!("{}${}_{}", name, code(params), code(results));
        if let Some(&i) = self.import_ids.get(&key) {
            return W::CallRt(i);
        }
        let i = self.imports.len();
        self.imports.push((key.clone(), params.to_vec(), results.to_vec()));
        self.import_ids.insert(key, i);
        W::CallRt(i)
    }

    fn lit(&mut self, s: &str) -> W {
        if let Some(&g) = self.lit_ids.get(s) {
            return W::GlobalGet(g);
        }
        let g = self.lit_base + self.lits.len() as u32;
        self.lits.push(s.to_string());
        self.lit_ids.insert(s.to_string(), g);
        W::GlobalGet(g)
    }

    fn place_text(&self, sp: Span) -> String {
        let f = &self.srcs[sp.file as usize];
        let (line, col) = f.line_col(sp.lo as usize);
        format!("  --> {}:{}:{}\n", f.display, line, col)
    }

    fn error_text(&self, sp: Span, msg: &str) -> String {
        format!("error: {}\n{}", msg, self.place_text(sp))
    }

    fn unsupported(&mut self, sp: Span, what: &str) {
        self.diags.push(Diag::new(sp, format!("{} isn't in the wasm target yet", what)).note("build it for Linux or Windows, or leave this part out of the wasm build"));
    }

    /// The description of a type the runtime prints values by.
    fn desc(&self, t: Ty) -> String {
        match t {
            Ty::I64 | Ty::U64 => "l".into(),
            Ty::Bool => "b".into(),
            Ty::Char => "c".into(),
            Ty::Str => "s".into(),
            Ty::F64 => "d".into(),
            Ty::Addr => "a".into(),
            Ty::Enum(id) => format!("E{};", id),
            Ty::Struct(id) => format!("S{};", id),
            Ty::List(_) if t.is_opt() => format!("O{}", self.desc(t.elem())),
            Ty::List(_) => format!("L{}", self.desc(t.elem())),
            _ => "i".into(),
        }
    }

    /// Every struct and enum the runtime may have to print: one per line.
    fn type_table(&self) -> String {
        let mut out = String::new();
        for id in 0..struct_count() as u16 {
            let def = struct_def(id);
            out.push_str(&format!("S{}|{}", id, def.name));
            for f in &def.fields {
                out.push_str(&format!("|{}={}", f.name, self.desc(f.ty)));
            }
            out.push('\n');
            if crate::ir::is_tuple(id) {
                out.push_str(&format!("T{}\n", id));
            }
            if crate::ir::map_parts(id).is_some() {
                out.push_str(&format!("M{}\n", id));
            }
            // an enum that carries values: each value's name and fields
            if !def.variants.is_empty() {
                out.push_str(&format!("V{}", id));
                for (name, slots) in &def.variants {
                    out.push_str(&format!("|{}", name));
                    for (fi, _) in slots {
                        out.push_str(&format!(":{}", fi));
                    }
                }
                out.push('\n');
            }
        }
        for id in 0..enum_count() as u16 {
            let def = enum_def(id);
            out.push_str(&format!("E{}|{}|{}\n", id, def.name, def.members.join("|")));
        }
        out
    }
}

struct Gen<'m, 'a> {
    m: &'m mut Module<'a>,
    f: FnCx,
}

impl<'m, 'a> Gen<'m, 'a> {
    fn func(&self) -> &'a Func {
        &self.m.prog.funcs[self.f.fid]
    }

    fn var_ty(&self, r: VarRef) -> Ty {
        let v = match r.key {
            VarKey::Local(i) => &self.func().locals[i as usize],
            VarKey::Global(g) => &self.m.prog.globals[g as usize],
        };
        v.vers.get(r.ver as usize).or(v.vers.first()).copied().unwrap_or(Ty::I32)
    }

    fn place_ty(&self, p: &Place) -> Ty {
        self.var_ty(p.var())
    }

    fn get(&mut self, r: VarRef) {
        match r.key {
            VarKey::Local(i) => {
                let l = self.local(i, r.ver);
                self.f.push(W::LocalGet(l));
            }
            VarKey::Global(g) => {
                let l = self.global(g, r.ver);
                self.f.push(W::GlobalGet(l));
            }
        }
    }

    fn set(&mut self, r: VarRef) {
        match r.key {
            VarKey::Local(i) => {
                let l = self.local(i, r.ver);
                self.f.push(W::LocalSet(l));
            }
            VarKey::Global(g) => {
                let l = self.global(g, r.ver);
                self.f.push(W::GlobalSet(l));
            }
        }
    }

    fn local(&mut self, i: u32, ver: u32) -> u32 {
        // a variable replaced from an inner block is one variable at run
        // time: its versions share a local (one per kind of value)
        let v = &self.func().locals[i as usize];
        let t = v.vers.get(ver as usize).or(v.vers.first()).copied().unwrap_or(Ty::I32);
        let kind = vt(t).unwrap_or(I32);
        let key = if v.dynamic { (i, 1_000_000 + kind as u32) } else { (i, ver) };
        if let Some(&l) = self.f.local_at.get(&key) {
            return l;
        }
        if v.dynamic {
            // (a parameter's first version is the parameter itself)
            if let (Some(&l), Some(t0)) = (self.f.local_at.get(&(i, 0)), v.vers.first()) {
                if vt(*t0).unwrap_or(I32) == kind {
                    self.f.local_at.insert(key, l);
                    return l;
                }
            }
        }
        let l = self.f.new_local(kind);
        self.f.local_at.insert(key, l);
        l
    }

    fn global(&mut self, g: u32, ver: u32) -> u32 {
        let v = &self.m.prog.globals[g as usize];
        let ver = (ver as usize).min(v.vers.len().saturating_sub(1)) as u32;
        self.m.global_at[&(g, ver)]
    }

    fn rt(&mut self, name: &str, params: &[u8], results: &[u8]) {
        let w = self.m.rt(name, params, results);
        self.f.push(w);
    }

    fn lit(&mut self, s: &str) {
        let w = self.m.lit(s);
        self.f.push(w);
    }

    /// Stops with this error (the message, then the place).
    fn fail(&mut self, sp: Span, msg: &str) {
        let text = self.m.error_text(sp, msg);
        self.lit(&text);
        self.rt("fail", &[REF], &[]);
        self.f.push(W::Unreachable);
    }

    /// The i32 on the stack is a condition: stops with this error if it's true.
    fn fail_if(&mut self, sp: Span, msg: &str) {
        self.f.open(W::If(0x40), Lbl::Other);
        self.fail(sp, msg);
        self.f.close();
    }

    /// The value on the stack (of type t) as a runtime value, and back.
    fn boxv(&mut self, t: Ty) {
        match t {
            Ty::Str | Ty::List(_) | Ty::Struct(_) | Ty::Task(_) | Ty::Void | Ty::Never => {}
            Ty::I64 | Ty::Addr => self.rt("box_l", &[I64], &[REF]),
            Ty::U64 => self.rt("box_ul", &[I64], &[REF]),
            Ty::F64 => self.rt("box_d", &[F64], &[REF]),
            Ty::U32 => self.rt("box_u", &[I32], &[REF]),
            Ty::Bool => self.rt("box_b", &[I32], &[REF]),
            _ => self.rt("box_i", &[I32], &[REF]),
        }
    }

    fn unbox(&mut self, t: Ty) {
        match t {
            Ty::Str | Ty::List(_) | Ty::Struct(_) | Ty::Task(_) => {}
            Ty::Void | Ty::Never => self.f.push(W::Drop),
            Ty::I64 | Ty::U64 | Ty::Addr => self.rt("unbox_l", &[REF], &[I64]),
            Ty::F64 => self.rt("unbox_d", &[REF], &[F64]),
            _ => self.rt("unbox_i", &[REF], &[I32]),
        }
    }

    /// Keeps a narrow number inside its type after arithmetic.
    fn norm(&mut self, t: Ty) {
        match t {
            Ty::I16 => self.f.op(0xC1),
            Ty::U8 => {
                self.f.push(W::I32(0xFF));
                self.f.op(0x71);
            }
            Ty::U16 => {
                self.f.push(W::I32(0xFFFF));
                self.f.op(0x71);
            }
            _ => {}
        }
    }

    /// The expression's value, as one this side owns: a list or struct
    /// read from a variable (or from inside one) is copied.
    fn stored(&mut self, e: &Expr) {
        self.expr(e);
        if heap(e.ty) && !is_temp(e) {
            self.rt("copy", &[REF], &[REF]);
        }
    }

    /// A whole number as 64 bits (an index, a position).
    fn expr64(&mut self, e: &Expr) {
        self.expr(e);
        match vt(e.ty) {
            Some(I64) => {}
            Some(F64) => self.f.op(0xB0),
            _ => self.f.op(if signed(e.ty) { 0xAC } else { 0xAD }),
        }
    }

    fn konst(&mut self, t: Ty, v: i128) {
        match vt(t) {
            Some(I64) => self.f.push(W::I64(v as i64)),
            Some(F64) => self.f.push(W::F64(v as f64)),
            _ => self.f.push(W::I32(v as i64 as i32)),
        }
    }

    // ---------- state machines (pausing functions) ----------

    fn new_seg(&mut self) -> usize {
        self.f.segs.push(vec![]);
        self.f.segs.len() - 1
    }

    /// From here on, the code belongs to state k.
    fn start_seg(&mut self, k: usize) {
        let done = std::mem::take(&mut self.f.code);
        let cur = self.f.cur;
        self.f.segs[cur] = done;
        self.f.code = std::mem::take(&mut self.f.segs[k]);
        self.f.cur = k;
    }

    /// Go on with state k.
    fn goto(&mut self, k: usize) {
        self.f.push(W::I32(k as i32));
        let st = self.f.state;
        self.f.push(W::LocalSet(st));
        let inner = (self.f.labels.len() - self.f.base) as u32;
        self.f.push(W::Dispatch(inner));
    }

    /// A new state, entered right here: where a pause comes back to.
    fn split(&mut self) -> usize {
        let k = self.new_seg();
        self.goto(k);
        self.start_seg(k);
        k
    }

    /// After something that may have paused (in state k): if the program
    /// is pausing, this function's variables are saved and it returns;
    /// called again later, it starts state k over.
    fn pause_check(&mut self, k: usize) {
        self.f.push(W::ModeGet);
        self.f.push(W::I32(1));
        self.f.op(0x46);
        self.f.open(W::If(0x40), Lbl::Other);
        self.f.push(W::I32(k as i32));
        let st = self.f.state;
        self.f.push(W::LocalSet(st));
        self.f.push(W::SaveFrame);
        let (_, results) = self.m.sig(self.f.fid);
        for t in results {
            match t {
                I64 => self.f.push(W::I64(0)),
                F64 => self.f.push(W::F64(0.0)),
                REF => self.f.push(W::RefNull),
                _ => self.f.push(W::I32(0)),
            }
        }
        self.f.push(W::Return);
        self.f.close();
    }

    /// An expression where the program can pause, with nothing half done
    /// around it (wasm_susp::hoist sees to that). Its value ends up on
    /// the stack, in a new state.
    fn point(&mut self, e: &Expr) {
        if !self.f.machine {
            // (can't happen: a function with a pause in it is a machine)
            self.m.unsupported(e.span, "pausing here");
            self.push_zero(e.ty);
            return;
        }
        match &e.kind {
            EK::Call(fid, args) => {
                let self_mut = self.m.prog.funcs[*fid].self_mut;
                let mut temps = vec![];
                for (ai, a) in args.iter().enumerate() {
                    let t = match a {
                        Arg::Val(v) => {
                            self.expr(v);
                            let copy = heap(v.ty)
                                && crate::effects::borrowed_global(v).is_some_and(|g| if ai == 0 && self_mut { self.m.writes[*fid].changes_itself(g) } else { self.m.writes[*fid].changes(g) });
                            if copy {
                                self.rt("copy", &[REF], &[REF]);
                            }
                            vt(v.ty)
                        }
                        Arg::Ref(p, _) => {
                            self.get(p.var());
                            vt(self.place_ty(p))
                        }
                    };
                    if let Some(t) = t {
                        let l = self.f.new_local(t);
                        self.f.push(W::LocalSet(l));
                        temps.push(l);
                    }
                }
                let k = self.split();
                for l in temps {
                    self.f.push(W::LocalGet(l));
                }
                let fi = self.m.fn_slot(*fid);
                self.f.push(W::CallFn(fi));
                self.pause_check(k);
                for a in args.iter().rev() {
                    if let Arg::Ref(p, _) = a {
                        self.set(p.var());
                    }
                }
            }
            EK::Wait(v, kind) => {
                self.expr(v);
                match kind {
                    WaitIn::Ns => {
                        self.f.op(0xB9);
                        self.f.push(W::F64(1e6));
                        self.f.op(0xA3);
                    }
                    WaitIn::Ms => match vt(v.ty) {
                        Some(I64) => self.f.op(0xB9),
                        Some(F64) => {}
                        _ => self.f.op(0xB7),
                    },
                    WaitIn::MsDouble => {}
                }
                let ms = self.f.new_local(F64);
                self.f.push(W::LocalSet(ms));
                let k = self.split();
                self.f.push(W::LocalGet(ms));
                self.rt("wait", &[F64], &[]);
                self.pause_check(k);
            }
            EK::Await(p) => {
                let thread = self.place_ty(p).is_thread();
                let gone = self.m.error_text(e.span, if thread { "there's no thread here to await (it was awaited already)" } else { "there's no task here to await (it was awaited already)" });
                let k = self.split();
                self.get(p.var());
                self.lit(&gone);
                self.rt("await", &[REF, REF], &[REF]);
                self.pause_check(k);
                let res = self.f.new_local(REF);
                self.f.push(W::LocalSet(res));
                self.f.push(W::RefNull);
                self.set(p.var());
                if vt(e.ty).is_some() {
                    self.f.push(W::LocalGet(res));
                    self.unbox(e.ty);
                }
            }
            EK::AwaitAll(p) => {
                let k = self.split();
                self.get(p.var());
                self.rt("await_all", &[REF], &[REF]);
                self.pause_check(k);
                let res = self.f.new_local(REF);
                self.f.push(W::LocalSet(res));
                self.rt("list_new", &[], &[REF]);
                self.set(p.var());
                if vt(e.ty).is_some() {
                    self.f.push(W::LocalGet(res));
                }
            }
            EK::Input { prompt, place, secret } => {
                self.concat(prompt);
                let text = self.f.new_local(REF);
                self.f.push(W::LocalSet(text));
                let k = self.split();
                self.f.push(W::LocalGet(text));
                self.input(place.as_ref(), *secret, k);
            }
            EK::Key(ms) => {
                self.expr(ms);
                match vt(ms.ty) {
                    Some(I64) => self.f.op(0xB9),
                    Some(F64) => {}
                    _ => self.f.op(0xB7),
                }
                let t = self.f.new_local(F64);
                self.f.push(W::LocalSet(t));
                let k = self.split();
                self.f.push(W::LocalGet(t));
                self.rt("key", &[F64], &[REF]);
                self.pause_check(k);
            }
            _ => self.expr(e),
        }
    }

    /// An expression that may be a pause itself (its parts aren't).
    fn root(&mut self, e: &Expr) {
        if is_point(e, &self.m.susp) {
            self.point(e);
        } else {
            self.expr(e);
        }
    }

    fn mstmts(&mut self, ss: &[Stmt]) {
        for s in ss {
            self.mstmt(s);
        }
    }

    /// A statement of a state machine: one with no pause in it is built
    /// as usual, inside the state it falls in; one with pauses is cut
    /// into states.
    fn mstmt(&mut self, s: &Stmt) {
        if !stmt_has(s, &self.m.susp) {
            self.stmt(s);
            return;
        }
        match s {
            Stmt::Decl(r, e) | Stmt::Replace(r, e) => {
                let borrowed = matches!(r.key, VarKey::Local(i) if matches!(self.func().locals[i as usize].kind, LocalKind::Borrowed));
                self.root(e);
                if heap(e.ty) && !is_temp(e) && !borrowed {
                    self.rt("copy", &[REF], &[REF]);
                }
                if vt(e.ty).is_some() {
                    self.set(*r);
                }
            }
            Stmt::Assign(p, e, _) => {
                self.root(e);
                if heap(e.ty) && !is_temp(e) {
                    self.rt("copy", &[REF], &[REF]);
                }
                if vt(e.ty).is_some() {
                    self.set(p.var());
                }
            }
            Stmt::Expr(e) => {
                self.root(e);
                if vt(e.ty).is_some() {
                    self.f.push(W::Drop);
                }
            }
            Stmt::Return(Some(e)) => {
                self.root(e);
                self.return_value(e);
            }
            Stmt::If(arms, els) => {
                let join = self.new_seg();
                let mut at = vec![];
                for (c, _) in arms {
                    self.expr(c);
                    self.f.open(W::If(0x40), Lbl::Other);
                    let t = self.new_seg();
                    self.goto(t);
                    self.f.close();
                    at.push(t);
                }
                let other = if els.is_some() { self.new_seg() } else { join };
                self.goto(other);
                for ((_, body), t) in arms.iter().zip(at) {
                    self.start_seg(t);
                    self.mstmts(body);
                    self.goto(join);
                }
                if let Some(b) = els {
                    self.start_seg(other);
                    self.mstmts(b);
                    self.goto(join);
                }
                self.start_seg(join);
            }
            Stmt::While(c, body) => {
                let (head, exit) = (self.new_seg(), self.new_seg());
                self.goto(head);
                self.start_seg(head);
                self.expr(c);
                self.f.op(0x45);
                self.f.open(W::If(0x40), Lbl::Other);
                self.goto(exit);
                self.f.close();
                self.f.loops.push((exit, head));
                self.mstmts(body);
                self.f.loops.pop();
                self.goto(head);
                self.start_seg(exit);
            }
            Stmt::For { var, ty, start, end, inclusive, body, fits: _ } => {
                let class = vt(*ty).unwrap_or(I32);
                let wide = class == I64;
                let stop = self.f.new_local(class);
                self.expr(start);
                self.set(*var);
                self.expr(end);
                self.f.push(W::LocalSet(stop));
                let (head, step, exit) = (self.new_seg(), self.new_seg(), self.new_seg());
                self.goto(head);
                self.start_seg(head);
                self.get(*var);
                self.f.push(W::LocalGet(stop));
                self.f.op(past_end(wide, signed(*ty), *inclusive));
                self.f.open(W::If(0x40), Lbl::Other);
                self.goto(exit);
                self.f.close();
                self.f.loops.push((exit, step));
                self.mstmts(body);
                self.f.loops.pop();
                self.goto(step);
                self.start_seg(step);
                if *inclusive {
                    self.get(*var);
                    self.f.push(W::LocalGet(stop));
                    self.f.op(if wide { 0x51 } else { 0x46 });
                    self.f.open(W::If(0x40), Lbl::Other);
                    self.goto(exit);
                    self.f.close();
                }
                self.get(*var);
                if wide {
                    self.f.push(W::I64(1));
                    self.f.op(0x7C);
                } else {
                    self.f.push(W::I32(1));
                    self.f.op(0x6A);
                }
                self.set(*var);
                self.goto(head);
                self.start_seg(exit);
            }
            Stmt::Switch { subject, cases, default } => {
                let st = subject.as_ref().map(|s| s.ty).unwrap_or(Ty::Bool);
                let subj = self.f.new_local(vt(st).unwrap_or(I32));
                if let Some(s) = subject {
                    self.expr(s);
                    self.f.push(W::LocalSet(subj));
                }
                let end = self.new_seg();
                let dflt = if default.is_some() { self.new_seg() } else { end };
                let at: Vec<usize> = cases.iter().map(|_| self.new_seg()).collect();
                for (i, c) in cases.iter().enumerate() {
                    for p in &c.pats {
                        self.pat_cond(subj, st, p);
                        self.f.open(W::If(0x40), Lbl::Other);
                        self.goto(at[i]);
                        self.f.close();
                    }
                }
                self.goto(dflt);
                for (i, c) in cases.iter().enumerate() {
                    self.start_seg(at[i]);
                    self.mstmts(&c.body);
                    let next = if !c.falls {
                        end
                    } else if i + 1 < cases.len() {
                        at[i + 1]
                    } else {
                        dflt
                    };
                    self.goto(next);
                }
                if let Some(b) = default {
                    self.start_seg(dflt);
                    self.mstmts(b);
                    self.goto(end);
                }
                self.start_seg(end);
            }
            _ => self.stmt(s),
        }
    }

    /// The value on the stack is what the function gives back.
    fn return_value(&mut self, e: &Expr) {
        // a list or struct that isn't this function's own to hand over is
        // copied
        let own = match &e.kind {
            EK::Load(Place::Var(VarRef { key: VarKey::Local(i), .. })) => matches!(self.func().locals[*i as usize].kind, LocalKind::Normal),
            _ => is_temp(e),
        };
        if heap(e.ty) && !own {
            self.rt("copy", &[REF], &[REF]);
        }
        for l in self.f.muts.clone() {
            self.f.push(W::LocalGet(l));
        }
        self.f.push(W::Return);
    }

    /// Is the subject (in a local) what this case names? An i32 on the stack.
    fn pat_cond(&mut self, subj: u32, st: Ty, p: &Pat) {
        let wide = vt(st) == Some(I64);
        let s = signed(st);
        match p {
            Pat::Int(v) => {
                self.f.push(W::LocalGet(subj));
                self.konst(st, *v);
                self.f.op(if wide { 0x51 } else { 0x46 });
            }
            Pat::Range(a, b) => {
                self.f.push(W::LocalGet(subj));
                self.konst(st, *a);
                self.f.op(match (wide, s) {
                    (true, true) => 0x59,
                    (true, false) => 0x5A,
                    (false, true) => 0x4E,
                    _ => 0x4F,
                });
                self.f.push(W::LocalGet(subj));
                self.konst(st, *b);
                self.f.op(match (wide, s) {
                    (true, true) => 0x57,
                    (true, false) => 0x58,
                    (false, true) => 0x4C,
                    _ => 0x4D,
                });
                self.f.op(0x71);
            }
            Pat::Str(text) => {
                self.f.push(W::LocalGet(subj));
                self.lit(text);
                self.rt("str_eq", &[REF, REF], &[I32]);
            }
            Pat::Cond(e) => self.expr(e),
        }
    }

    // ---------- expressions ----------

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            // (a struct an enum's value doesn't carry now: nothing)
            EK::Int(_) if e.ty.is_struct() => self.rt("nothing", &[], &[REF]),
            EK::Int(v) => self.konst(e.ty, *v),
            EK::Float(bits) => self.f.push(W::F64(f64::from_bits(*bits))),
            EK::Bool(b) => self.f.push(W::I32(*b as i32)),
            EK::Str(s) => self.lit(s),
            EK::Load(p) | EK::Take(p) => self.get(p.var()),
            EK::TakeField(p, _, i) => {
                self.get(p.var());
                self.f.push(W::I32(*i as i32));
                self.rt("get", &[REF, I32], &[REF]);
                self.unbox(e.ty);
            }
            EK::Unary(op, a) => {
                match op {
                    UnOp::Not => {
                        self.expr(a);
                        self.f.op(0x45);
                    }
                    UnOp::Neg => match vt(a.ty) {
                        Some(F64) => {
                            self.expr(a);
                            self.f.op(0x9A);
                        }
                        Some(I64) => {
                            self.f.push(W::I64(0));
                            self.expr(a);
                            self.f.op(0x7D);
                        }
                        _ => {
                            self.f.push(W::I32(0));
                            self.expr(a);
                            self.f.op(0x6B);
                            self.norm(e.ty);
                        }
                    },
                    UnOp::BitNot => {
                        self.expr(a);
                        if vt(a.ty) == Some(I64) {
                            self.f.push(W::I64(-1));
                            self.f.op(0x85);
                        } else {
                            self.f.push(W::I32(-1));
                            self.f.op(0x73);
                            self.norm(e.ty);
                        }
                    }
                }
            }
            EK::Binary(op, a, b) => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    self.expr(a);
                    self.f.open(W::If(I32), Lbl::Other);
                    if *op == BinOp::And {
                        self.expr(b);
                        self.f.push(W::Else);
                        self.f.push(W::I32(0));
                    } else {
                        self.f.push(W::I32(1));
                        self.f.push(W::Else);
                        self.expr(b);
                    }
                    self.f.close();
                    return;
                }
                // dividing by a number written out (not 0, not -1): nothing
                // to check, and the engine turns it into a multiplication
                if let (BinOp::Div | BinOp::Rem, EK::Int(v)) = (op, &b.kind) {
                    let class = vt(a.ty);
                    if *v != 0 && *v != -1 && a.ty.is_int() && class == vt(b.ty) && (class == Some(I32) || class == Some(I64)) {
                        self.expr(a);
                        self.expr(b);
                        let code = match (op, class == Some(I64), signed(a.ty)) {
                            (BinOp::Div, true, true) => 0x7F,
                            (BinOp::Div, true, false) => 0x80,
                            (BinOp::Rem, true, true) => 0x81,
                            (BinOp::Rem, true, false) => 0x82,
                            (BinOp::Div, false, true) => 0x6D,
                            (BinOp::Div, false, false) => 0x6E,
                            (BinOp::Rem, false, true) => 0x6F,
                            _ => 0x70,
                        };
                        self.f.op(code);
                        self.norm(a.ty);
                        return;
                    }
                }
                self.expr(a);
                self.expr(b);
                self.binop(*op, a.ty, b.ty, e.span);
            }
            EK::Cast(a) => self.cast(a, e.ty, e.span),
            EK::Call(fid, args) => self.call(*fid, args),
            EK::StrLen(s) => {
                self.expr(s);
                self.rt("str_len", &[REF], &[I32]);
            }
            EK::StrEq(a, b) => {
                self.expr(a);
                self.expr(b);
                self.rt("str_eq", &[REF, REF], &[I32]);
            }
            EK::StrAt(s, i) => {
                self.expr(s);
                self.expr64(i);
                let text = self.m.error_text(e.span, "this index is outside the string");
                self.lit(&text);
                self.rt("str_at", &[REF, I64, REF], &[I32]);
            }
            EK::OptValue(o) => {
                self.expr(o);
                let text = self.m.error_text(e.span, "this has no value: it's none");
                self.lit(&text);
                self.rt("opt_value", &[REF, REF], &[REF]);
                self.unbox(e.ty);
            }
            EK::OptOr(o, d) => {
                let t = self.f.new_local(REF);
                self.expr(o);
                self.f.push(W::LocalTee(t));
                self.rt("len", &[REF], &[I32]);
                self.f.open(W::If(vt(e.ty).unwrap_or(I32)), Lbl::Other);
                self.f.push(W::LocalGet(t));
                self.f.push(W::I32(0));
                self.rt("get", &[REF, I32], &[REF]);
                self.unbox(e.ty);
                self.f.push(W::Else);
                self.expr(d);
                self.f.close();
            }
            EK::StrDecode(s, at) => {
                self.expr(s);
                self.expr64(at);
                self.rt("str_decode", &[REF, I64], &[I32]);
            }
            EK::StrNext(s, at) => {
                self.expr(s);
                self.expr64(at);
                self.rt("str_next", &[REF, I64], &[I64]);
            }
            EK::RandRange(a, b) => {
                let (ta, tb) = (self.f.new_local(I64), self.f.new_local(I64));
                self.expr64(a);
                self.f.push(W::LocalSet(ta));
                self.expr64(b);
                self.f.push(W::LocalSet(tb));
                self.f.push(W::LocalGet(ta));
                self.f.push(W::LocalGet(tb));
                self.f.op(0x55);
                self.fail_if(e.span, "random(a, b) needs a to be at most b");
                self.f.push(W::LocalGet(ta));
                self.f.push(W::LocalGet(tb));
                self.rt("rand_range", &[I64, I64], &[I64]);
                if vt(e.ty) != Some(I64) {
                    self.f.op(0xA7);
                }
            }
            EK::Method(m, args) => self.method(*m, args, e),
            EK::Concat(ps) => self.concat(ps),
            EK::Address(p) => {
                // no real addresses here: each variable gets a number of its own
                let r = p.var();
                let n = match r.key {
                    VarKey::Local(i) => 0x7ffd_0000_0000i64 + ((i as i64) << 12) + r.ver as i64 * 16,
                    VarKey::Global(g) => 0x0060_0000i64 + ((g as i64) << 12) + r.ver as i64 * 16,
                };
                self.f.push(W::I64(n));
            }
            EK::Input { .. } | EK::Key(_) | EK::Await(_) | EK::AwaitAll(_) | EK::Wait(..) => self.point(e),
            EK::Exit(code) => {
                self.expr(code);
                if vt(code.ty) == Some(I64) {
                    self.f.op(0xA7);
                }
                self.rt("exit", &[I32], &[]);
                self.f.push(W::Unreachable);
            }
            EK::File(op, args) => {
                for a in args {
                    self.expr(a);
                }
                let place = self.m.place_text(e.span);
                match op {
                    FileOp::Read => {
                        self.lit(&place);
                        self.rt("file_read", &[REF, REF], &[REF]);
                    }
                    FileOp::Write => {
                        self.lit(&place);
                        self.rt("file_write", &[REF, REF, REF], &[]);
                    }
                    FileOp::Append => {
                        self.lit(&place);
                        self.rt("file_append", &[REF, REF, REF], &[]);
                    }
                    FileOp::Exists => self.rt("file_exists", &[REF], &[I32]),
                    FileOp::Delete => {
                        self.lit(&place);
                        self.rt("file_delete", &[REF, REF], &[]);
                    }
                }
            }
            EK::Spawn(fid, args) | EK::Thread(fid, args) => {
                // the runtime starts it right away, with its own copies
                // of what it's given; the handle is the runtime's
                let list = self.f.new_local(REF);
                self.rt("list_new", &[], &[REF]);
                self.f.push(W::LocalSet(list));
                for a in args {
                    let Arg::Val(v) = a else { continue };
                    self.f.push(W::LocalGet(list));
                    self.expr(v);
                    if heap(v.ty) {
                        self.rt("copy", &[REF], &[REF]);
                    }
                    self.boxv(v.ty);
                    self.rt("push", &[REF, REF], &[]);
                }
                let n = self.m.spawn_slot(*fid);
                self.f.push(W::I32(n as i32));
                self.f.push(W::LocalGet(list));
                self.rt("spawn", &[I32, REF], &[REF]);
            }
            EK::TaskDone(p) => {
                self.get(p.var());
                self.rt("task_done", &[REF], &[I32]);
            }
            EK::Clock => self.rt("clock", &[], &[I64]),
            EK::ListLit(items) => {
                let t = self.f.new_local(REF);
                self.rt("list_new", &[], &[REF]);
                self.f.push(W::LocalSet(t));
                for it in items {
                    self.f.push(W::LocalGet(t));
                    self.stored(it);
                    self.boxv(it.ty);
                    self.rt("push", &[REF, REF], &[]);
                }
                self.f.push(W::LocalGet(t));
            }
            EK::StructNew(_, vals) => {
                let t = self.f.new_local(REF);
                self.rt("list_new", &[], &[REF]);
                self.f.push(W::LocalSet(t));
                for v in vals {
                    self.f.push(W::LocalGet(t));
                    self.stored(v);
                    self.boxv(v.ty);
                    self.rt("push", &[REF, REF], &[]);
                }
                self.f.push(W::LocalGet(t));
            }
            EK::Index(l, i) => {
                let i = narrow_index(i);
                if let Some((kind, class)) = plain_item(e.ty, i.ty) {
                    // a list of plain numbers, a plain index: the number
                    // itself comes back (nothing wrapped on the way)
                    self.expr(l);
                    self.expr(i);
                    let place = self.m.place_text(e.span);
                    self.lit(&place);
                    self.rt(if kind == 'd' { "at_d" } else { "at_i" }, &[REF, I32, REF], &[class]);
                    return;
                }
                self.expr(l);
                self.expr64(i);
                let place = self.m.place_text(e.span);
                self.lit(&place);
                self.rt("at", &[REF, I64, REF], &[REF]);
                self.unbox(e.ty);
            }
            EK::ListLen(l) => {
                self.expr(l);
                self.rt("len", &[REF], &[I32]);
            }
            EK::Field(s, i) => {
                self.expr(s);
                self.f.push(W::I32(*i as i32));
                self.rt("get", &[REF, I32], &[REF]);
                self.unbox(e.ty);
            }
            EK::ListPop(slot) => {
                self.slot_value(slot, slot.path.len());
                let text = self.m.error_text(e.span, "pop() on an empty list");
                self.lit(&text);
                self.rt("pop", &[REF, REF], &[REF]);
                self.unbox(e.ty);
            }
            EK::ListRemove(slot, i) => {
                self.slot_value(slot, slot.path.len());
                self.expr64(i);
                let place = self.m.place_text(e.span);
                self.lit(&place);
                self.rt("remove", &[REF, I64, REF], &[REF]);
                self.unbox(e.ty);
            }
            EK::Args => self.rt("args", &[], &[REF]),
            EK::Parse(s) => {
                self.expr(s);
                let text = self.m.error_text(e.span, &crate::codegen::parse_msg(e.ty));
                if e.ty == Ty::F64 {
                    self.lit(&text);
                    self.rt("parse_d", &[REF, REF], &[F64]);
                } else {
                    self.lit(&e.ty.min().to_string());
                    self.lit(&e.ty.max().to_string());
                    self.lit(&text);
                    self.rt("parse_l", &[REF, REF, REF, REF], &[I64]);
                    if vt(e.ty) != Some(I64) {
                        self.f.op(0xA7);
                    }
                }
            }
        }
    }

    /// Both operands are on the stack.
    fn binop(&mut self, op: BinOp, t: Ty, bt: Ty, sp: Span) {
        let class = vt(t).unwrap_or(I32);
        let s = signed(t);
        // (a char and a whole number: the number comes as the char's size)
        if !matches!(op, BinOp::Shl | BinOp::Shr) {
            match (class, vt(bt)) {
                (I32, Some(I64)) => self.f.op(0xA7),
                (I64, Some(I32)) => self.f.op(if signed(bt) { 0xAC } else { 0xAD }),
                _ => {}
            }
        }
        if class == F64 {
            match op {
                BinOp::Add => self.f.op(0xA0),
                BinOp::Sub => self.f.op(0xA1),
                BinOp::Mul => self.f.op(0xA2),
                BinOp::Div => self.f.op(0xA3),
                BinOp::Rem => self.rt("fmod", &[F64, F64], &[F64]),
                BinOp::Eq => self.f.op(0x61),
                BinOp::Ne => self.f.op(0x62),
                BinOp::Lt => self.f.op(0x63),
                BinOp::Gt => self.f.op(0x64),
                BinOp::Le => self.f.op(0x65),
                BinOp::Ge => self.f.op(0x66),
                _ => {}
            }
            return;
        }
        if class == REF {
            // (strings are compared by StrEq and Cmp; this is == on handles)
            self.rt("eq", &[REF, REF], &[I32]);
            if op == BinOp::Ne {
                self.f.op(0x45);
            }
            return;
        }
        let wide = class == I64;
        if matches!(op, BinOp::Shl | BinOp::Shr) {
            // the count is 64 bits; a 32-bit value is shifted as 64 and cut
            let count_wide = vt(bt) == Some(I64);
            if wide {
                if !count_wide {
                    self.f.op(0xAD);
                }
                self.f.op(match (op, s) {
                    (BinOp::Shl, _) => 0x86,
                    (_, true) => 0x87,
                    _ => 0x88,
                });
            } else {
                let c = self.f.new_local(I64);
                if !count_wide {
                    self.f.op(0xAD);
                }
                self.f.push(W::LocalSet(c));
                self.f.op(if s { 0xAC } else { 0xAD });
                self.f.push(W::LocalGet(c));
                self.f.op(match (op, s) {
                    (BinOp::Shl, _) => 0x86,
                    (_, true) => 0x87,
                    _ => 0x88,
                });
                self.f.op(0xA7);
                self.norm(t);
            }
            return;
        }
        if matches!(op, BinOp::Div | BinOp::Rem) {
            let (a, b) = (self.f.new_local(class), self.f.new_local(class));
            self.f.push(W::LocalSet(b));
            self.f.push(W::LocalSet(a));
            self.f.push(W::LocalGet(b));
            self.f.op(if wide { 0x50 } else { 0x45 });
            self.fail_if(sp, "dividing by zero");
            if op == BinOp::Div && s {
                // the smallest number / -1 doesn't fit: it wraps, as on x86
                // it would stop; here it gives the smallest number back
                self.f.push(W::LocalGet(b));
                if wide {
                    self.f.push(W::I64(-1));
                    self.f.op(0x51);
                } else {
                    self.f.push(W::I32(-1));
                    self.f.op(0x46);
                }
                self.f.open(W::If(class), Lbl::Other);
                if wide {
                    self.f.push(W::I64(0));
                    self.f.push(W::LocalGet(a));
                    self.f.op(0x7D);
                } else {
                    self.f.push(W::I32(0));
                    self.f.push(W::LocalGet(a));
                    self.f.op(0x6B);
                }
                self.f.push(W::Else);
                self.f.push(W::LocalGet(a));
                self.f.push(W::LocalGet(b));
                self.f.op(if wide { 0x7F } else { 0x6D });
                self.f.close();
                self.norm(t);
                return;
            }
            self.f.push(W::LocalGet(a));
            self.f.push(W::LocalGet(b));
            let code = match (op, wide, s) {
                (BinOp::Div, true, false) => 0x80,
                (BinOp::Rem, true, true) => 0x81,
                (BinOp::Rem, true, false) => 0x82,
                (BinOp::Div, false, false) => 0x6E,
                (BinOp::Rem, false, true) => 0x6F,
                _ => 0x70,
            };
            self.f.op(code);
            self.norm(t);
            return;
        }
        if self.m.debug && t.is_int() && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
            self.checked(op, t, sp);
            return;
        }
        let (arith, code) = match (op, wide) {
            (BinOp::Add, true) => (true, 0x7C),
            (BinOp::Sub, true) => (true, 0x7D),
            (BinOp::Mul, true) => (true, 0x7E),
            (BinOp::BitAnd, true) => (true, 0x83),
            (BinOp::BitOr, true) => (true, 0x84),
            (BinOp::BitXor, true) => (true, 0x85),
            (BinOp::Add, false) => (true, 0x6A),
            (BinOp::Sub, false) => (true, 0x6B),
            (BinOp::Mul, false) => (true, 0x6C),
            (BinOp::BitAnd, false) => (true, 0x71),
            (BinOp::BitOr, false) => (true, 0x72),
            (BinOp::BitXor, false) => (true, 0x73),
            (BinOp::Eq, true) => (false, 0x51),
            (BinOp::Ne, true) => (false, 0x52),
            (BinOp::Lt, true) => (false, if s { 0x53 } else { 0x54 }),
            (BinOp::Gt, true) => (false, if s { 0x55 } else { 0x56 }),
            (BinOp::Le, true) => (false, if s { 0x57 } else { 0x58 }),
            (BinOp::Ge, true) => (false, if s { 0x59 } else { 0x5A }),
            (BinOp::Eq, false) => (false, 0x46),
            (BinOp::Ne, false) => (false, 0x47),
            (BinOp::Lt, false) => (false, if s { 0x48 } else { 0x49 }),
            (BinOp::Gt, false) => (false, if s { 0x4A } else { 0x4B }),
            (BinOp::Le, false) => (false, if s { 0x4C } else { 0x4D }),
            (BinOp::Ge, false) => (false, if s { 0x4E } else { 0x4F }),
            _ => (false, 0x01),
        };
        self.f.op(code);
        if arith {
            self.norm(t);
            if t == Ty::Char {
                let c = self.f.new_local(I32);
                self.f.push(W::LocalTee(c));
                self.f.push(W::I32(0x10FFFF));
                self.f.op(0x4B);
                self.fail_if(sp, "this isn't a valid char (chars go from 0 to 1114111)");
                self.f.push(W::LocalGet(c));
            }
        }
    }

    /// + - * in a debug build: the program stops if the result doesn't
    /// fit the type. Both operands are on the stack.
    fn checked(&mut self, op: BinOp, t: Ty, sp: Span) {
        let msg = format!("the result doesn't fit in {} ({} to {})", t.name(), t.min(), t.max());
        let s = signed(t);
        if vt(t) != Some(I64) {
            // worked out in 64 bits, where it always fits, then looked at
            let (b, r) = (self.f.new_local(I64), self.f.new_local(I64));
            self.f.op(if s { 0xAC } else { 0xAD });
            self.f.push(W::LocalSet(b));
            self.f.op(if s { 0xAC } else { 0xAD });
            self.f.push(W::LocalGet(b));
            self.f.op(match op {
                BinOp::Add => 0x7C,
                BinOp::Sub => 0x7D,
                _ => 0x7E,
            });
            self.f.push(W::LocalTee(r));
            self.f.push(W::I64(t.min() as i64));
            self.f.op(0x53);
            self.f.push(W::LocalGet(r));
            self.f.push(W::I64(t.max() as i64));
            self.f.op(0x55);
            self.f.op(0x72);
            self.fail_if(sp, &msg);
            self.f.push(W::LocalGet(r));
            self.f.op(0xA7);
            return;
        }
        let (a, b, r) = (self.f.new_local(I64), self.f.new_local(I64), self.f.new_local(I64));
        self.f.push(W::LocalSet(b));
        self.f.push(W::LocalSet(a));
        match op {
            BinOp::Mul => {
                // (the runtime multiplies with numbers of any size)
                self.f.push(W::LocalGet(a));
                self.f.push(W::LocalGet(b));
                self.f.push(W::I32(s as i32));
                self.rt("mul_fits", &[I64, I64, I32], &[I32]);
                self.f.op(0x45);
                self.fail_if(sp, &msg);
                self.f.push(W::LocalGet(a));
                self.f.push(W::LocalGet(b));
                self.f.op(0x7E);
            }
            _ => {
                let add = op == BinOp::Add;
                self.f.push(W::LocalGet(a));
                self.f.push(W::LocalGet(b));
                self.f.op(if add { 0x7C } else { 0x7D });
                self.f.push(W::LocalSet(r));
                if s {
                    // signs: a + b went wrong if a and b agree and r doesn't;
                    // a - b if a and b differ and r isn't like a
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::LocalGet(if add { r } else { b }));
                    self.f.op(0x85);
                    self.f.push(W::LocalGet(if add { b } else { a }));
                    self.f.push(W::LocalGet(r));
                    self.f.op(0x85);
                    self.f.op(0x83);
                    self.f.push(W::I64(0));
                    self.f.op(0x53);
                } else if add {
                    self.f.push(W::LocalGet(r));
                    self.f.push(W::LocalGet(a));
                    self.f.op(0x54);
                } else {
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::LocalGet(b));
                    self.f.op(0x54);
                }
                self.fail_if(sp, &msg);
                self.f.push(W::LocalGet(r));
            }
        }
    }

    fn cast(&mut self, a: &Expr, to: Ty, sp: Span) {
        self.expr(a);
        let from = a.ty;
        if from == to || from == Ty::Never {
            return;
        }
        let (fc, tc) = (vt(from).unwrap_or(I32), vt(to).unwrap_or(I32));
        if fc == REF || tc == REF {
            return;
        }
        if to == Ty::F64 {
            self.f.op(match (fc, from) {
                (I64, Ty::U64) => 0xBA,
                (I64, _) => 0xB9,
                (_, t) if signed(t) => 0xB7,
                _ => 0xB8,
            });
            return;
        }
        let msg = format!("this value doesn't fit in {} ({} to {})", to.name(), to.min(), to.max());
        if from == Ty::F64 {
            let (lo, hi) = crate::codegen::double_range(to);
            let d = self.f.new_local(F64);
            self.f.push(W::LocalSet(d));
            // must fit once cut toward zero (nan fails both tests)
            self.f.push(W::LocalGet(d));
            self.f.push(W::F64(lo));
            self.f.op(if to == Ty::I64 { 0x66 } else { 0x64 });
            self.f.push(W::LocalGet(d));
            self.f.push(W::F64(hi));
            self.f.op(0x63);
            self.f.op(0x71);
            self.f.op(0x45);
            self.fail_if(sp, &msg);
            self.f.push(W::LocalGet(d));
            self.f.op(match (tc, to) {
                (I64, Ty::U64) => 0xB1,
                (I64, _) => 0xB0,
                (_, t) if signed(t) => 0xAA,
                _ => 0xAB,
            });
            return;
        }
        // whole number to whole number (or char, enum, bool): through 64 bits
        let v = self.f.new_local(I64);
        if fc != I64 {
            self.f.op(if signed(from) { 0xAC } else { 0xAD });
        }
        self.f.push(W::LocalSet(v));
        if to == Ty::Char {
            self.f.push(W::LocalGet(v));
            self.f.push(W::I64(0x10FFFF));
            self.f.op(0x56);
            self.fail_if(sp, &format!("this value isn't a char (chars go from 0 to {})", 0x10FFFF));
        } else if to.is_int() && !(from == Ty::Bool || (from.min() >= to.min() && from.max() <= to.max())) {
            if (from == Ty::U64 && to.is_signed()) || (from.is_signed() && to == Ty::U64) {
                self.f.push(W::LocalGet(v));
                self.f.push(W::I64(0));
                self.f.op(0x53);
                self.fail_if(sp, &msg);
            }
            if to.bits() < 64 {
                self.f.push(W::LocalGet(v));
                self.f.push(W::I64(to.min() as i64));
                self.f.op(0x53);
                self.f.push(W::LocalGet(v));
                self.f.push(W::I64(to.max() as i64));
                self.f.op(0x55);
                self.f.op(0x72);
                self.fail_if(sp, &msg);
            }
        }
        self.f.push(W::LocalGet(v));
        if tc != I64 {
            self.f.op(0xA7);
        }
    }

    fn call(&mut self, fid: usize, args: &[Arg]) {
        let self_mut = self.m.prog.funcs[fid].self_mut;
        for (ai, a) in args.iter().enumerate() {
            match a {
                Arg::Val(v) => {
                    self.expr(v);
                    // a global the callee may change goes as a copy
                    let copy = heap(v.ty)
                        && crate::effects::borrowed_global(v).is_some_and(|g| if ai == 0 && self_mut { self.m.writes[fid].changes_itself(g) } else { self.m.writes[fid].changes(g) });
                    if copy {
                        self.rt("copy", &[REF], &[REF]);
                    }
                }
                Arg::Ref(p, _) => self.get(p.var()),
            }
        }
        let fi = self.m.fn_slot(fid);
        self.f.push(W::CallFn(fi));
        // what the mut parameters hold now goes back into the variables
        for a in args.iter().rev() {
            if let Arg::Ref(p, _) = a {
                self.set(p.var());
            }
        }
    }

    fn to_str(&mut self, p: &Piece) {
        match p {
            Piece::Text(t) => self.lit(t),
            Piece::Val(e) if e.ty == Ty::Str => self.expr(e),
            Piece::Val(e) => {
                self.expr(e);
                self.boxv(e.ty);
                let d = self.m.desc(e.ty);
                self.lit(&d);
                self.rt("show", &[REF, REF], &[REF]);
            }
        }
    }

    fn concat(&mut self, ps: &[Piece]) {
        if ps.is_empty() {
            self.lit("");
            return;
        }
        self.to_str(&ps[0]);
        for p in &ps[1..] {
            self.to_str(p);
            self.rt("cat", &[REF, REF], &[REF]);
        }
    }

    /// The prompt is on the stack (state k: an input can pause).
    fn input(&mut self, place: Option<&Place>, secret: bool, k: usize) {
        let Some(p) = place else {
            self.f.push(W::I32(secret as i32));
            self.rt("input_line", &[REF, I32], &[REF]);
            self.pause_check(k);
            return;
        };
        let t = self.place_ty(p);
        let kind = match t {
            Ty::Str => 0,
            Ty::Char => 3,
            Ty::Bool => 4,
            Ty::F64 => 5,
            t if t.is_signed() => 1,
            _ => 2,
        };
        self.f.push(W::I32(kind));
        let (lo, hi) = if t.is_int() { (t.min().to_string(), t.max().to_string()) } else { (String::new(), String::new()) };
        self.lit(&lo);
        self.lit(&hi);
        self.f.push(W::I32(secret as i32));
        self.rt("input_typed", &[REF, I32, REF, REF, I32], &[REF]);
        self.pause_check(k);
        let line = self.f.new_local(REF);
        self.f.push(W::LocalTee(line));
        self.f.push(W::RefIsNull);
        self.f.open(W::If(I32), Lbl::Other);
        self.f.push(W::I32(0));
        self.f.push(W::Else);
        self.f.push(W::LocalGet(line));
        match t {
            Ty::Str => {}
            Ty::Char => self.rt("in_c", &[REF], &[I32]),
            Ty::Bool => self.rt("in_b", &[REF], &[I32]),
            Ty::F64 => self.rt("in_d", &[REF], &[F64]),
            _ => {
                self.rt("in_l", &[REF], &[I64]);
                if vt(t) != Some(I64) {
                    self.f.op(0xA7);
                }
            }
        }
        self.set(p.var());
        self.f.push(W::I32(1));
        self.f.close();
    }

    fn method(&mut self, m: Meth, args: &[Expr], e: &Expr) {
        match m {
            Meth::Sqrt | Meth::Floor | Meth::Ceil | Meth::AbsF => {
                self.expr(&args[0]);
                self.f.op(match m {
                    Meth::Sqrt => 0x9F,
                    Meth::Floor => 0x9C,
                    Meth::Ceil => 0x9B,
                    _ => 0x99,
                });
                if matches!(m, Meth::Floor | Meth::Ceil) {
                    // never -0: native code gives 0 there (-0 + 0 is 0)
                    self.f.push(W::F64(0.0));
                    self.f.op(0xA0);
                }
            }
            Meth::MinF | Meth::MaxF | Meth::MinI | Meth::MaxI | Meth::MinU | Meth::MaxU => {
                // b < a ? b : a (or >), by the numbers' own compare
                let t = args[0].ty;
                let c = vt(t).unwrap_or(I32);
                let (a, b) = (self.f.new_local(c), self.f.new_local(c));
                self.expr(&args[0]);
                self.f.push(W::LocalSet(a));
                self.expr(&args[1]);
                self.f.push(W::LocalSet(b));
                // (the second if it's smaller / bigger, else the first: so
                // with a NaN the first stays, as in native code)
                self.f.push(W::LocalGet(b));
                self.f.push(W::LocalGet(a));
                self.f.push(W::LocalGet(b));
                self.f.push(W::LocalGet(a));
                let less = matches!(m, Meth::MinF | Meth::MinI | Meth::MinU);
                let s = !matches!(m, Meth::MinU | Meth::MaxU);
                self.f.op(match (c, less, s) {
                    (F64, true, _) => 0x63,
                    (F64, false, _) => 0x64,
                    (I64, true, true) => 0x53,
                    (I64, true, false) => 0x54,
                    (I64, false, true) => 0x55,
                    (I64, false, false) => 0x56,
                    (_, true, true) => 0x48,
                    (_, true, false) => 0x49,
                    (_, false, true) => 0x4A,
                    _ => 0x4B,
                });
                self.f.push(W::Select);
            }
            Meth::AbsI => {
                let c = vt(args[0].ty).unwrap_or(I32);
                let a = self.f.new_local(c);
                self.expr(&args[0]);
                self.f.push(W::LocalSet(a));
                if c == I64 {
                    self.f.push(W::I64(0));
                    self.f.push(W::LocalGet(a));
                    self.f.op(0x7D);
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::I64(0));
                    self.f.op(0x53);
                } else {
                    self.f.push(W::I32(0));
                    self.f.push(W::LocalGet(a));
                    self.f.op(0x6B);
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::LocalGet(a));
                    self.f.push(W::I32(0));
                    self.f.op(0x48);
                }
                self.f.push(W::Select);
            }
            Meth::FindInt | Meth::FindStr | Meth::FindStruct(_) | Meth::FindNested(_) => {
                self.expr(&args[0]);
                self.expr(&args[1]);
                self.boxv(args[1].ty);
                self.rt("find", &[REF, REF], &[I32]);
            }
            Meth::ListEq(_) | Meth::StructEq(_) => {
                // (with the type: a map inside skips its hash table)
                self.expr(&args[0]);
                self.expr(&args[1]);
                let d = self.m.desc(args[0].ty);
                self.lit(&d);
                self.rt("eq_t", &[REF, REF, REF], &[I32]);
            }
            Meth::Sort(..) | Meth::SortS | Meth::SortF => {
                self.expr(&args[0]);
                self.rt("sort", &[REF], &[]);
            }
            Meth::SortBy(_, field) => {
                self.expr(&args[0]);
                self.f.push(W::I32(field as i32));
                self.rt("sort_by", &[REF, I32], &[]);
            }
            Meth::Reverse(_) => {
                self.expr(&args[0]);
                self.rt("reverse", &[REF], &[]);
            }
            Meth::Shuffle(_) => {
                self.expr(&args[0]);
                self.rt("shuffle", &[REF], &[]);
            }
            Meth::Cores => self.f.push(W::I32(1)),
            Meth::WrapAdd | Meth::WrapSub | Meth::WrapMul => {
                self.expr(&args[0]);
                self.expr(&args[1]);
                let wide = vt(args[0].ty) == Some(I64);
                self.f.op(match (m, wide) {
                    (Meth::WrapAdd, true) => 0x7C,
                    (Meth::WrapSub, true) => 0x7D,
                    (_, true) => 0x7E,
                    (Meth::WrapAdd, false) => 0x6A,
                    (Meth::WrapSub, false) => 0x6B,
                    _ => 0x6C,
                });
                self.norm(args[0].ty);
            }
            Meth::StrHash => {
                self.expr(&args[0]);
                self.rt("str_hash", &[REF], &[I64]);
            }
            Meth::Bits => {
                // i64.reinterpret_f64 / f64.reinterpret_i64
                self.expr(&args[0]);
                self.f.op(if e.ty == Ty::F64 { 0xBF } else { 0xBD });
            }
            Meth::Web => {
                // the page's own call: its name, and the values as a list
                self.expr(&args[0]);
                let list = self.f.new_local(REF);
                self.rt("list_new", &[], &[REF]);
                self.f.push(W::LocalSet(list));
                for a in &args[1..] {
                    self.f.push(W::LocalGet(list));
                    self.expr(a);
                    self.boxv(a.ty);
                    self.rt("push", &[REF, REF], &[]);
                }
                self.f.push(W::LocalGet(list));
                self.rt("web", &[REF, REF], &[I64]);
            }
            Meth::Sys | Meth::Win(..) | Meth::WinFn(_) | Meth::Memory | Meth::MemoryText => {
                self.m.unsupported(e.span, "an unsafe call to the system");
                self.push_zero(e.ty);
            }
            _ => {
                // one runtime routine, named after the method: the values
                // as they are
                let mut params = vec![];
                for a in args {
                    self.expr(a);
                    if let Some(t) = vt(a.ty) {
                        params.push(t);
                    }
                }
                let results: Vec<u8> = vt(e.ty).into_iter().collect();
                let name = format!("{:?}", m);
                let name = name.split('(').next().unwrap().to_string();
                self.rt(&format!("m_{}", name), &params, &results);
            }
        }
    }

    fn push_zero(&mut self, t: Ty) {
        match vt(t) {
            Some(I64) => self.f.push(W::I64(0)),
            Some(F64) => self.f.push(W::F64(0.0)),
            Some(REF) => self.f.push(W::RefNull),
            Some(_) => self.f.push(W::I32(0)),
            None => {}
        }
    }

    /// The value a slot's first `upto` steps lead to (a list or struct).
    fn slot_value(&mut self, s: &Slot, upto: usize) {
        self.get(s.root.var());
        for st in &s.path[..upto] {
            match st {
                Step::Field(i) => {
                    self.f.push(W::I32(*i as i32));
                    self.rt("get", &[REF, I32], &[REF]);
                }
                Step::Item(i) => {
                    self.expr64(i);
                    let place = self.m.place_text(s.span);
                    self.lit(&place);
                    self.rt("at", &[REF, I64, REF], &[REF]);
                }
            }
        }
    }

    fn slot_ty(&self, s: &Slot) -> Ty {
        s.ty(self.place_ty(&s.root))
    }

    // ---------- statements ----------

    fn stmts(&mut self, ss: &[Stmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Decl(r, e) | Stmt::Replace(r, e) => {
                let borrowed = matches!(r.key, VarKey::Local(i) if matches!(self.func().locals[i as usize].kind, LocalKind::Borrowed));
                if borrowed {
                    self.expr(e);
                } else {
                    self.stored(e);
                }
                if vt(e.ty).is_some() {
                    self.set(*r);
                }
            }
            Stmt::Assign(p, e, _) => {
                self.stored(e);
                if vt(e.ty).is_some() {
                    self.set(p.var());
                }
            }
            Stmt::OpAssign(p, op, e, sp) => {
                let t = self.place_ty(p);
                self.get(p.var());
                self.expr(e);
                self.binop(*op, t, e.ty, *sp);
                self.set(p.var());
            }
            Stmt::IncDec(p, inc, sp) => {
                let t = self.place_ty(p);
                self.get(p.var());
                self.konst(t, 1);
                self.binop(if *inc { BinOp::Add } else { BinOp::Sub }, t, t, *sp);
                self.set(p.var());
            }
            Stmt::Expr(e) => {
                self.expr(e);
                if vt(e.ty).is_some() {
                    self.f.push(W::Drop);
                }
            }
            Stmt::If(arms, els) => {
                for (c, body) in arms {
                    self.expr(c);
                    self.f.open(W::If(0x40), Lbl::Other);
                    self.stmts(body);
                    self.f.push(W::Else);
                }
                if let Some(b) = els {
                    self.stmts(b);
                }
                for _ in arms {
                    self.f.close();
                }
            }
            Stmt::While(c, body) => {
                self.f.open(W::Block(0x40), Lbl::Break);
                self.f.open(W::Loop, Lbl::Other);
                self.expr(c);
                self.f.op(0x45);
                self.f.push(W::BrIf(1));
                self.f.open(W::Block(0x40), Lbl::Continue);
                self.stmts(body);
                self.f.close();
                self.f.push(W::Br(0));
                self.f.close();
                self.f.close();
            }
            Stmt::For { var, ty, start, end, inclusive, body, fits: _ } => {
                let class = vt(*ty).unwrap_or(I32);
                let wide = class == I64;
                let s = signed(*ty);
                let stop = self.f.new_local(class);
                self.expr(start);
                self.set(*var);
                self.expr(end);
                self.f.push(W::LocalSet(stop));
                self.f.open(W::Block(0x40), Lbl::Break);
                self.f.open(W::Loop, Lbl::Other);
                // past the end: out
                self.get(*var);
                self.f.push(W::LocalGet(stop));
                self.f.op(past_end(wide, s, *inclusive));
                self.f.push(W::BrIf(1));
                self.f.open(W::Block(0x40), Lbl::Continue);
                self.stmts(body);
                self.f.close();
                if *inclusive {
                    // the last round was the end itself: done (adding one
                    // could wrap around)
                    self.get(*var);
                    self.f.push(W::LocalGet(stop));
                    self.f.op(if wide { 0x51 } else { 0x46 });
                    self.f.push(W::BrIf(1));
                }
                self.get(*var);
                if wide {
                    self.f.push(W::I64(1));
                    self.f.op(0x7C);
                } else {
                    self.f.push(W::I32(1));
                    self.f.op(0x6A);
                }
                self.set(*var);
                self.f.push(W::Br(0));
                self.f.close();
                self.f.close();
            }
            Stmt::Switch { subject, cases, default } => self.switch(subject.as_ref(), cases, default.as_deref()),
            // (a loop built in wasm is always inside the machine's loops)
            Stmt::Break => match (self.f.nearest(Lbl::Break), self.f.loops.last().copied()) {
                (Some(d), _) => self.f.push(W::Br(d)),
                (None, Some((out, _))) => self.goto(out),
                _ => self.f.push(W::Unreachable),
            },
            Stmt::Continue => match (self.f.nearest(Lbl::Continue), self.f.loops.last().copied()) {
                (Some(d), _) => self.f.push(W::Br(d)),
                (None, Some((_, next))) => self.goto(next),
                _ => self.f.push(W::Unreachable),
            },
            Stmt::Return(Some(e)) => {
                self.expr(e);
                self.return_value(e);
            }
            Stmt::Return(None) => {
                for l in self.f.muts.clone() {
                    self.f.push(W::LocalGet(l));
                }
                self.f.push(W::Return);
            }
            Stmt::Destroy(r, t, _) => {
                self.push_zero(*t);
                if vt(*t).is_some() {
                    self.set(*r);
                }
            }
            Stmt::Print(ps) => {
                self.concat(ps);
                self.rt("print", &[REF], &[]);
            }
            Stmt::SetField { at, op, value, span } => {
                let n = at.path.len();
                let t = self.slot_ty(at);
                let cont = self.f.new_local(REF);
                self.slot_value(at, n - 1);
                self.f.push(W::LocalSet(cont));
                match &at.path[n - 1] {
                    Step::Field(i) => {
                        self.f.push(W::LocalGet(cont));
                        self.f.push(W::I32(*i as i32));
                        if let Some(op) = op {
                            self.f.push(W::LocalGet(cont));
                            self.f.push(W::I32(*i as i32));
                            self.rt("get", &[REF, I32], &[REF]);
                            self.unbox(t);
                            self.expr(value);
                            self.binop(*op, t, value.ty, *span);
                        } else {
                            self.stored(value);
                        }
                        self.boxv(t);
                        self.rt("set", &[REF, I32, REF], &[]);
                    }
                    Step::Item(i) if plain_item(t, narrow_index(i).ty).is_some() => {
                        // (as below, for a list of plain numbers: see EK::Index)
                        let i = narrow_index(i);
                        let (kind, class) = plain_item(t, i.ty).unwrap();
                        let (get, set) = if kind == 'd' { ("at_d", "set_d") } else { ("at_i", "set_i") };
                        let idx = self.f.new_local(I32);
                        self.expr(i);
                        self.f.push(W::LocalSet(idx));
                        let place = self.m.place_text(at.span);
                        self.f.push(W::LocalGet(cont));
                        self.f.push(W::LocalGet(idx));
                        if let Some(op) = op {
                            self.f.push(W::LocalGet(cont));
                            self.f.push(W::LocalGet(idx));
                            self.lit(&place);
                            self.rt(get, &[REF, I32, REF], &[class]);
                            self.expr(value);
                            self.binop(*op, t, value.ty, *span);
                        } else {
                            self.expr(value);
                        }
                        self.lit(&place);
                        self.rt(set, &[REF, I32, class, REF], &[]);
                    }
                    Step::Item(i) => {
                        let idx = self.f.new_local(I64);
                        self.expr64(i);
                        self.f.push(W::LocalSet(idx));
                        let place = self.m.place_text(at.span);
                        self.f.push(W::LocalGet(cont));
                        self.f.push(W::LocalGet(idx));
                        if let Some(op) = op {
                            self.f.push(W::LocalGet(cont));
                            self.f.push(W::LocalGet(idx));
                            self.lit(&place);
                            self.rt("at", &[REF, I64, REF], &[REF]);
                            self.unbox(t);
                            self.expr(value);
                            self.binop(*op, t, value.ty, *span);
                        } else {
                            self.stored(value);
                        }
                        self.boxv(t);
                        self.lit(&place);
                        self.rt("set_at", &[REF, I64, REF, REF], &[]);
                    }
                }
            }
            Stmt::ListAdd(slot, e) => {
                self.slot_value(slot, slot.path.len());
                self.stored(e);
                self.boxv(e.ty);
                self.rt("push", &[REF, REF], &[]);
            }
            Stmt::ListClear(slot) => {
                self.slot_value(slot, slot.path.len());
                self.rt("clear", &[REF], &[]);
            }
            Stmt::ListInsert { list, index, value, span } => {
                self.slot_value(list, list.path.len());
                self.expr64(index);
                self.stored(value);
                self.boxv(value.ty);
                let place = self.m.place_text(*span);
                self.lit(&place);
                self.rt("insert", &[REF, I64, REF, REF], &[]);
            }
            Stmt::Assert(c, ps) => {
                self.expr(c);
                self.f.op(0x45);
                self.f.open(W::If(0x40), Lbl::Other);
                self.concat(ps);
                self.rt("fail", &[REF], &[]);
                self.f.push(W::Unreachable);
                self.f.close();
            }
        }
    }

    fn switch(&mut self, subject: Option<&Expr>, cases: &[Case], default: Option<&[Stmt]>) {
        let st = subject.map(|s| s.ty).unwrap_or(Ty::Bool);
        let class = vt(st).unwrap_or(I32);
        let subj = self.f.new_local(class);
        if let Some(s) = subject {
            self.expr(s);
            self.f.push(W::LocalSet(subj));
        }
        self.f.open(W::Block(0x40), Lbl::Other);
        let end = self.f.labels.len() - 1;
        self.f.open(W::Block(0x40), Lbl::Other);
        let dflt = self.f.labels.len() - 1;
        let mut at = vec![0; cases.len()];
        for i in (0..cases.len()).rev() {
            self.f.open(W::Block(0x40), Lbl::Other);
            at[i] = self.f.labels.len() - 1;
        }
        for (i, c) in cases.iter().enumerate() {
            for p in &c.pats {
                self.pat_cond(subj, st, p);
                let d = self.f.depth_of(at[i]);
                self.f.push(W::BrIf(d));
            }
        }
        let d = self.f.depth_of(dflt);
        self.f.push(W::Br(d));
        for c in cases {
            self.f.close();
            self.stmts(&c.body);
            if !c.falls {
                let d = self.f.depth_of(end);
                self.f.push(W::Br(d));
            }
        }
        self.f.close();
        if let Some(b) = default {
            self.stmts(b);
        }
        self.f.close();
    }
}

impl<'a> Module<'a> {
    /// The wasm function slot (among the program's own) of a function,
    /// queued to be made if this is the first call to it.
    fn fn_slot(&mut self, fid: usize) -> usize {
        if let Some(&i) = self.fn_index.get(&fid) {
            return i;
        }
        let i = self.order.len();
        self.order.push(fid);
        self.fn_index.insert(fid, i);
        i
    }

    /// The number the runtime starts a function by, as a task or thread.
    fn spawn_slot(&mut self, fid: usize) -> usize {
        self.fn_slot(fid);
        if let Some(i) = self.spawned.iter().position(|&f| f == fid) {
            return i;
        }
        self.spawned.push(fid);
        self.spawned.len() - 1
    }

    fn sig(&self, fid: usize) -> (Vec<u8>, Vec<u8>) {
        let f = &self.prog.funcs[fid];
        let params: Vec<u8> = f.params.iter().map(|(t, _)| vt(*t).unwrap_or(I32)).collect();
        let mut results: Vec<u8> = vt(f.ret).into_iter().collect();
        for (t, is_mut) in &f.params {
            if *is_mut {
                results.push(vt(*t).unwrap_or(I32));
            }
        }
        (params, results)
    }

    /// Saving and restoring one value of a kind, in the runtime.
    fn frame_call(&mut self, t: u8, save: bool) -> W {
        let name = match (t, save) {
            (I64, true) => "sv_l",
            (F64, true) => "sv_d",
            (REF, true) => "sv_r",
            (_, true) => "sv_i",
            (I64, false) => "rs_l",
            (F64, false) => "rs_d",
            (REF, false) => "rs_r",
            _ => "rs_i",
        };
        if save {
            self.rt(name, &[t], &[])
        } else {
            self.rt(name, &[], &[t])
        }
    }

    fn function(&mut self, fid: usize) -> (Vec<u8>, Vec<W>) {
        let prog = self.prog;
        let f = &prog.funcs[fid];
        let machine = self.susp[fid];
        let mut cx = FnCx { code: vec![], locals: vec![], nparams: f.params.len() as u32, local_at: HashMap::new(), labels: vec![], fid, muts: vec![], machine, segs: vec![], cur: 0, state: 0, base: 0, loops: vec![] };
        for (i, v) in f.locals.iter().enumerate() {
            if let LocalKind::Param(p) | LocalKind::MutParam(p) = v.kind {
                cx.local_at.insert((i as u32, 0), p);
            }
        }
        for (i, (_, is_mut)) in f.params.iter().enumerate() {
            if *is_mut {
                cx.muts.push(i as u32);
            }
        }
        let catch = f.name.starts_with("\u{1}tryH");
        let muts = cx.muts.clone();
        let mut g = Gen { m: self, f: cx };
        let ends = |g: &mut Gen| {
            if vt(f.ret).is_some() {
                // (every path returned already)
                g.f.push(W::Unreachable);
            } else {
                for l in &muts {
                    g.f.push(W::LocalGet(*l));
                }
                g.f.push(W::Return);
            }
        };
        // the function behind a `try`: an error inside comes back here,
        // and it gives back false
        let caught = |g: &mut Gen| {
            g.f.push(W::CatchAll);
            g.rt("caught", &[], &[]);
            g.f.push(W::I32(0));
            for l in &muts {
                g.f.push(W::LocalGet(*l));
            }
            g.f.push(W::Return);
            g.f.close();
            g.f.push(W::Unreachable);
        };
        if !machine {
            if catch {
                g.f.open(W::Try, Lbl::Other);
            }
            g.stmts(&f.body);
            if catch {
                caught(&mut g);
            } else {
                ends(&mut g);
            }
            return (g.f.locals, g.f.code);
        }
        // a pausing function, as a state machine: a loop around a jump to
        // the state it's in; state 0 is its start
        g.f.state = g.f.new_local(I32);
        let mut head = vec![];
        std::mem::swap(&mut head, &mut g.f.code);
        if catch {
            g.f.open(W::Try, Lbl::Other);
        }
        g.f.base = g.f.labels.len();
        g.f.segs.push(vec![]);
        g.mstmts(&f.body);
        ends(&mut g);
        let last = std::mem::take(&mut g.f.code);
        let cur = g.f.cur;
        g.f.segs[cur] = last;
        let segs = std::mem::take(&mut g.f.segs);
        let n = segs.len();
        // going on after a pause: the variables come back first
        let mut code = vec![W::ModeGet, W::I32(2), W::Op(0x46), W::If(0x40), W::RestoreFrame, W::End];
        if catch {
            code.push(W::Try);
        }
        code.push(W::Loop);
        for _ in 0..n {
            code.push(W::Block(0x40));
        }
        code.push(W::LocalGet(g.f.state));
        code.push(W::Table((0..n as u32).collect(), 0));
        for (k, seg) in segs.into_iter().enumerate() {
            code.push(W::End);
            for w in seg {
                match w {
                    W::Dispatch(inner) => code.push(W::Br(inner + (n - 1 - k) as u32)),
                    w => code.push(w),
                }
            }
        }
        code.push(W::End);
        code.push(W::Unreachable);
        g.f.code = code;
        if catch {
            g.f.labels.truncate(1);
            caught(&mut g);
        }
        // the frame: every parameter and local, in order
        let mut kinds: Vec<u8> = f.params.iter().map(|(t, _)| vt(*t).unwrap_or(I32)).collect();
        kinds.extend(g.f.locals.iter().copied());
        let mut out = vec![];
        let code = std::mem::take(&mut g.f.code);
        let locals = std::mem::take(&mut g.f.locals);
        for w in code {
            match w {
                W::SaveFrame => {
                    for (l, t) in kinds.iter().enumerate() {
                        out.push(W::LocalGet(l as u32));
                        out.push(g.m.frame_call(*t, true));
                    }
                }
                W::RestoreFrame => {
                    for (l, t) in kinds.iter().enumerate().rev() {
                        out.push(g.m.frame_call(*t, false));
                        out.push(W::LocalSet(l as u32));
                    }
                }
                w => out.push(w),
            }
        }
        (locals, out)
    }

    /// What the runtime calls to run a task: the function by its number,
    /// with what it was given (a list), giving back its result.
    fn dispatcher(&mut self) -> Vec<W> {
        let n = self.spawned.len();
        if n == 0 {
            return vec![W::RefNull];
        }
        let mut code = vec![];
        for _ in 0..n {
            code.push(W::Block(0x40));
        }
        code.push(W::LocalGet(0));
        code.push(W::Table((0..n as u32).collect(), 0));
        for k in 0..n {
            code.push(W::End);
            let fid = self.spawned[k];
            let prog = self.prog;
            let f = &prog.funcs[fid];
            for (i, (t, _)) in f.params.iter().enumerate() {
                code.push(W::LocalGet(1));
                code.push(W::I32(i as i32));
                code.push(self.rt("get", &[REF, I32], &[REF]));
                match t {
                    Ty::Str | Ty::List(_) | Ty::Struct(_) | Ty::Task(_) => {}
                    Ty::I64 | Ty::U64 | Ty::Addr => code.push(self.rt("unbox_l", &[REF], &[I64])),
                    Ty::F64 => code.push(self.rt("unbox_d", &[REF], &[F64])),
                    _ => code.push(self.rt("unbox_i", &[REF], &[I32])),
                }
            }
            code.push(W::CallFn(self.fn_slot(fid)));
            match f.ret {
                Ty::Void | Ty::Never => code.push(W::RefNull),
                Ty::Str | Ty::List(_) | Ty::Struct(_) | Ty::Task(_) => {}
                Ty::I64 | Ty::Addr => code.push(self.rt("box_l", &[I64], &[REF])),
                Ty::U64 => code.push(self.rt("box_ul", &[I64], &[REF])),
                Ty::F64 => code.push(self.rt("box_d", &[F64], &[REF])),
                Ty::U32 => code.push(self.rt("box_u", &[I32], &[REF])),
                Ty::Bool => code.push(self.rt("box_b", &[I32], &[REF])),
                _ => code.push(self.rt("box_i", &[I32], &[REF])),
            }
            code.push(W::Return);
        }
        code.push(W::Unreachable);
        code
    }
}

/// The compare that says a counting loop is past its end.
fn past_end(wide: bool, signed: bool, inclusive: bool) -> u8 {
    match (wide, signed, inclusive) {
        (true, true, false) => 0x59,
        (true, false, false) => 0x5A,
        (true, true, true) => 0x55,
        (true, false, true) => 0x56,
        (false, true, false) => 0x4E,
        (false, false, false) => 0x4F,
        (false, true, true) => 0x4A,
        (false, false, true) => 0x4B,
    }
}

fn leb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn sleb(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        let done = (v == 0 && b & 0x40 == 0) || (v == -1 && b & 0x40 != 0);
        if done {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn name(out: &mut Vec<u8>, s: &str) {
    leb(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    leb(out, body.len() as u64);
    out.extend_from_slice(body);
}

fn encode(code: &[W], nimports: usize, mode: u32, out: &mut Vec<u8>) {
    for w in code {
        match w {
            W::Op(b) => out.push(*b),
            W::I32(v) => {
                out.push(0x41);
                sleb(out, *v as i64);
            }
            W::I64(v) => {
                out.push(0x42);
                sleb(out, *v);
            }
            W::F64(v) => {
                out.push(0x44);
                out.extend_from_slice(&v.to_le_bytes());
            }
            W::LocalGet(i) => {
                out.push(0x20);
                leb(out, *i as u64);
            }
            W::LocalSet(i) => {
                out.push(0x21);
                leb(out, *i as u64);
            }
            W::LocalTee(i) => {
                out.push(0x22);
                leb(out, *i as u64);
            }
            W::GlobalGet(i) => {
                out.push(0x23);
                leb(out, *i as u64);
            }
            W::GlobalSet(i) => {
                out.push(0x24);
                leb(out, *i as u64);
            }
            W::ModeGet => {
                out.push(0x23);
                leb(out, mode as u64);
            }
            W::CallRt(i) => {
                out.push(0x10);
                leb(out, *i as u64);
            }
            W::CallFn(i) => {
                out.push(0x10);
                leb(out, (nimports + *i) as u64);
            }
            W::Block(t) => out.extend_from_slice(&[0x02, *t]),
            W::Loop => out.extend_from_slice(&[0x03, 0x40]),
            W::If(t) => out.extend_from_slice(&[0x04, *t]),
            W::Try => out.extend_from_slice(&[0x06, 0x40]),
            W::Else => out.push(0x05),
            W::CatchAll => out.push(0x19),
            W::End => out.push(0x0B),
            W::Br(d) => {
                out.push(0x0C);
                leb(out, *d as u64);
            }
            W::BrIf(d) => {
                out.push(0x0D);
                leb(out, *d as u64);
            }
            W::Table(targets, other) => {
                out.push(0x0E);
                leb(out, targets.len() as u64);
                for t in targets {
                    leb(out, *t as u64);
                }
                leb(out, *other as u64);
            }
            W::Return => out.push(0x0F),
            W::Unreachable => out.push(0x00),
            W::Drop => out.push(0x1A),
            W::RefNull => out.extend_from_slice(&[0xD0, REF]),
            W::RefIsNull => out.push(0xD1),
            W::Select => out.push(0x1B),
            // (these are worked out before a function's code gets here)
            W::Dispatch(_) | W::SaveFrame | W::RestoreFrame => out.push(0x00),
        }
    }
}

/// The program as a wasm module, or what in it this target can't do yet.
pub fn generate(prog: &Program, srcs: &[SourceFile], debug: bool) -> Result<Vec<u8>, Vec<Diag>> {
    // the pausing functions, rewritten so a pause never comes in the
    // middle of working something out (see wasm_susp.rs)
    let susp = crate::wasm_susp::pausing(prog);
    let mut diags = vec![];
    let funcs: Vec<Func> = prog.funcs.iter().enumerate().map(|(i, f)| if susp[i] { crate::wasm_susp::hoist(f, &susp, &mut diags) } else { f.clone() }).collect();
    let prog = &Program { funcs, main: prog.main, globals: prog.globals.clone(), unicode_output: prog.unicode_output, screen: prog.screen };
    let mut m = Module {
        prog,
        srcs,
        writes: crate::effects::global_writes(prog),
        diags,
        imports: vec![],
        import_ids: HashMap::new(),
        lits: vec![],
        lit_ids: HashMap::new(),
        globals: vec![],
        global_at: HashMap::new(),
        lit_base: 0,
        order: vec![],
        fn_index: HashMap::new(),
        debug,
        susp,
        spawned: vec![],
    };
    for (gi, g) in prog.globals.iter().enumerate() {
        // (a replaced variable's versions share a global, one per kind
        // of value: see Gen::local)
        let mut shared: HashMap<u8, u32> = HashMap::new();
        for ver in 0..g.vers.len().max(1) {
            let t = g.vers.get(ver).copied().unwrap_or(Ty::I32);
            let kind = vt(t).unwrap_or(I32);
            if g.dynamic {
                if let Some(&at) = shared.get(&kind) {
                    m.global_at.insert((gi as u32, ver as u32), at);
                    continue;
                }
                shared.insert(kind, m.globals.len() as u32);
            }
            m.global_at.insert((gi as u32, ver as u32), m.globals.len() as u32);
            m.globals.push(kind);
        }
    }
    m.lit_base = m.globals.len() as u32;
    // the functions that are reached, from the program's own code on
    m.fn_slot(prog.main);
    let mut bodies = vec![];
    let mut i = 0;
    while i < m.order.len() {
        let fid = m.order[i];
        bodies.push(m.function(fid));
        i += 1;
    }
    if !m.diags.is_empty() {
        return Err(m.diags);
    }
    let run_task = m.dispatcher();
    // the start: every literal becomes a runtime string, and the types
    // are handed over
    let types = m.type_table();
    let mut init = vec![];
    let types_lit = m.lit(&types);
    let lit_call = m.rt("lit", &[I32, I32], &[REF]);
    let types_call = m.rt("types", &[REF], &[]);
    let deep = crate::codegen::overflow_message(prog);
    let deep = if deep.is_empty() { None } else { Some((m.lit(&deep), m.rt("overflow", &[REF], &[]))) };
    let mut data = vec![];
    for (k, s) in m.lits.iter().enumerate() {
        init.push(W::I32(data.len() as i32));
        init.push(W::I32(s.len() as i32));
        init.push(lit_call.clone());
        init.push(W::GlobalSet(m.lit_base + k as u32));
        data.extend_from_slice(s.as_bytes());
    }
    init.push(types_lit);
    init.push(types_call);
    if let Some((l, c)) = deep {
        init.push(l);
        init.push(c);
    }
    let nimports = m.imports.len();
    let nuser = m.order.len();

    // the type section: each signature once
    let mut types_sec: Vec<(Vec<u8>, Vec<u8>)> = vec![];
    let mut type_of = |p: &[u8], r: &[u8]| -> u32 {
        if let Some(i) = types_sec.iter().position(|t| t.0 == p && t.1 == r) {
            return i as u32;
        }
        types_sec.push((p.to_vec(), r.to_vec()));
        types_sec.len() as u32 - 1
    };
    let import_types: Vec<u32> = m.imports.iter().map(|(_, p, r)| type_of(p, r)).collect();
    let mut fn_types: Vec<u32> = m
        .order
        .iter()
        .map(|&fid| {
            let (p, r) = m.sig(fid);
            type_of(&p, &r)
        })
        .collect();
    fn_types.push(type_of(&[], &[]));
    fn_types.push(type_of(&[I32, REF], &[REF]));

    let mut out = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];
    let mut s = vec![];
    leb(&mut s, types_sec.len() as u64);
    for (p, r) in &types_sec {
        s.push(0x60);
        leb(&mut s, p.len() as u64);
        s.extend_from_slice(p);
        leb(&mut s, r.len() as u64);
        s.extend_from_slice(r);
    }
    section(&mut out, 1, &s);
    let mut s = vec![];
    leb(&mut s, nimports as u64);
    for (k, (n, _, _)) in m.imports.iter().enumerate() {
        name(&mut s, "rt");
        name(&mut s, n);
        s.push(0x00);
        leb(&mut s, import_types[k] as u64);
    }
    section(&mut out, 2, &s);
    let mut s = vec![];
    leb(&mut s, fn_types.len() as u64);
    for t in &fn_types {
        leb(&mut s, *t as u64);
    }
    section(&mut out, 3, &s);
    // one memory: the literals' bytes
    let pages = (data.len() as u64 + 65535) / 65536;
    let mut s = vec![0x01, 0x00];
    leb(&mut s, pages.max(1));
    section(&mut out, 5, &s);
    // the globals: the program's, the literals, and last the mode (0
    // running, 1 pausing, 2 going on after a pause), which the runtime sets
    let mut s = vec![];
    let nglobals = m.globals.len() + m.lits.len();
    let mode = nglobals as u32;
    leb(&mut s, nglobals as u64 + 1);
    for k in 0..=nglobals {
        let t = if k == nglobals { I32 } else { m.globals.get(k).copied().unwrap_or(REF) };
        s.push(t);
        s.push(0x01);
        match t {
            I64 => s.extend_from_slice(&[0x42, 0x00]),
            F64 => {
                s.push(0x44);
                s.extend_from_slice(&0f64.to_le_bytes());
            }
            REF => s.extend_from_slice(&[0xD0, REF]),
            _ => s.extend_from_slice(&[0x41, 0x00]),
        }
        s.push(0x0B);
    }
    section(&mut out, 6, &s);
    let mut s = vec![];
    leb(&mut s, 5);
    name(&mut s, "mem");
    s.extend_from_slice(&[0x02, 0x00]);
    name(&mut s, "mode");
    s.push(0x03);
    leb(&mut s, mode as u64);
    name(&mut s, "main");
    s.push(0x00);
    leb(&mut s, nimports as u64);
    name(&mut s, "init");
    s.push(0x00);
    leb(&mut s, (nimports + nuser) as u64);
    name(&mut s, "run_task");
    s.push(0x00);
    leb(&mut s, (nimports + nuser + 1) as u64);
    section(&mut out, 7, &s);
    let mut s = vec![];
    let mut all: Vec<(Vec<u8>, Vec<W>)> = bodies;
    all.push((vec![], init));
    all.push((vec![], run_task));
    leb(&mut s, all.len() as u64);
    for (locals, code) in &all {
        let mut b = vec![];
        leb(&mut b, locals.len() as u64);
        for t in locals {
            b.push(0x01);
            b.push(*t);
        }
        encode(code, nimports, mode, &mut b);
        b.push(0x0B);
        leb(&mut s, b.len() as u64);
        s.extend_from_slice(&b);
    }
    section(&mut out, 10, &s);
    if !data.is_empty() {
        let mut s = vec![0x01, 0x00, 0x41, 0x00, 0x0B];
        leb(&mut s, data.len() as u64);
        s.extend_from_slice(&data);
        section(&mut out, 11, &s);
    }
    Ok(out)
}

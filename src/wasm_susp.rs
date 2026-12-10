// Pausing in the wasm target. WebAssembly can't stop a function in the
// middle and go on later, and tasks need exactly that: `wait`, `await`,
// `input` and `key()` all pause what's running. So a function that can
// reach one of those (a "pausing" function) is built as a state machine
// (see wasm.rs): at a pause it saves its variables and returns, and when
// it's called again to go on, it restores them and jumps to where it was.
//
// This file finds the pausing functions, and rewrites their code so that
// a pause only ever happens with nothing half worked out: the value of
// every pausing expression goes into a variable of its own first.
//
//     total += await a + await b
//
// becomes
//
//     t1 := await a
//     t2 := await b
//     total += t1 + t2

use crate::ast::{BinOp, UnOp};
use crate::diag::{Diag, Span};
use crate::ir::*;

/// What an expression works out first, in order.
pub fn kids(e: &Expr) -> Vec<&Expr> {
    match &e.kind {
        EK::Unary(_, a) | EK::Cast(a) | EK::StrLen(a) | EK::OptValue(a) | EK::Exit(a) | EK::Key(a) | EK::Wait(a, _) | EK::ListLen(a) | EK::Field(a, _) | EK::Parse(a) => vec![a],
        EK::Binary(_, a, b) | EK::StrEq(a, b) | EK::StrAt(a, b) | EK::OptOr(a, b) | EK::StrDecode(a, b) | EK::StrNext(a, b) | EK::RandRange(a, b) | EK::Index(a, b) => vec![a, b],
        EK::Call(_, args) | EK::Spawn(_, args) | EK::Thread(_, args) => args
            .iter()
            .filter_map(|a| match a {
                Arg::Val(v) => Some(v),
                Arg::Ref(..) => None,
            })
            .collect(),
        EK::Method(_, args) | EK::File(_, args) | EK::ListLit(args) | EK::StructNew(_, args) => args.iter().collect(),
        EK::Concat(ps) | EK::Input { prompt: ps, .. } => piece_exprs(ps),
        EK::ListPop(s) => s.indexes().collect(),
        EK::ListRemove(s, i) => s.indexes().chain(std::iter::once(&**i)).collect(),
        _ => vec![],
    }
}

fn kids_mut(e: &mut Expr) -> Vec<&mut Expr> {
    match &mut e.kind {
        EK::Unary(_, a) | EK::Cast(a) | EK::StrLen(a) | EK::OptValue(a) | EK::Exit(a) | EK::Key(a) | EK::Wait(a, _) | EK::ListLen(a) | EK::Field(a, _) | EK::Parse(a) => vec![a],
        EK::Binary(_, a, b) | EK::StrEq(a, b) | EK::StrAt(a, b) | EK::OptOr(a, b) | EK::StrDecode(a, b) | EK::StrNext(a, b) | EK::RandRange(a, b) | EK::Index(a, b) => vec![a, b],
        EK::Call(_, args) | EK::Spawn(_, args) | EK::Thread(_, args) => args
            .iter_mut()
            .filter_map(|a| match a {
                Arg::Val(v) => Some(v),
                Arg::Ref(..) => None,
            })
            .collect(),
        EK::Method(_, args) | EK::File(_, args) | EK::ListLit(args) | EK::StructNew(_, args) => args.iter_mut().collect(),
        EK::Concat(ps) | EK::Input { prompt: ps, .. } => piece_exprs_mut(ps),
        EK::ListPop(s) => slot_exprs_mut(s),
        EK::ListRemove(s, i) => {
            let mut v = slot_exprs_mut(s);
            v.push(i);
            v
        }
        _ => vec![],
    }
}

fn piece_exprs(ps: &[Piece]) -> Vec<&Expr> {
    ps.iter()
        .filter_map(|p| match p {
            Piece::Val(e) => Some(e),
            Piece::Text(_) => None,
        })
        .collect()
}

fn piece_exprs_mut(ps: &mut [Piece]) -> Vec<&mut Expr> {
    ps.iter_mut()
        .filter_map(|p| match p {
            Piece::Val(e) => Some(e),
            Piece::Text(_) => None,
        })
        .collect()
}

fn slot_exprs_mut(s: &mut Slot) -> Vec<&mut Expr> {
    s.path
        .iter_mut()
        .filter_map(|st| match st {
            Step::Item(e) => Some(&mut **e),
            Step::Field(_) => None,
        })
        .collect()
}

/// The expressions a statement works out itself (not those of the
/// statements inside it).
pub fn stmt_exprs(s: &Stmt) -> Vec<&Expr> {
    match s {
        Stmt::Decl(_, e) | Stmt::Replace(_, e) | Stmt::Assign(_, e, _) | Stmt::OpAssign(_, _, e, _) | Stmt::Expr(e) | Stmt::Return(Some(e)) | Stmt::While(e, _) => vec![e],
        Stmt::If(arms, _) => arms.iter().map(|a| &a.0).collect(),
        Stmt::For { start, end, .. } => vec![start, end],
        Stmt::Switch { subject, cases, .. } => {
            let mut v: Vec<&Expr> = subject.iter().collect();
            for c in cases {
                for p in &c.pats {
                    if let Pat::Cond(e) = p {
                        v.push(e);
                    }
                }
            }
            v
        }
        Stmt::Print(ps) => piece_exprs(ps),
        Stmt::Assert(c, ps) => std::iter::once(c).chain(piece_exprs(ps)).collect(),
        Stmt::SetField { at, value, .. } => at.indexes().chain(std::iter::once(value)).collect(),
        Stmt::ListAdd(s, e) => s.indexes().chain(std::iter::once(e)).collect(),
        Stmt::ListClear(s) => s.indexes().collect(),
        Stmt::ListInsert { list, index, value, .. } => list.indexes().chain([index, value]).collect(),
        _ => vec![],
    }
}

/// The statements inside a statement.
pub fn stmt_bodies(s: &Stmt) -> Vec<&[Stmt]> {
    match s {
        Stmt::If(arms, els) => arms.iter().map(|a| a.1.as_slice()).chain(els.iter().map(|b| b.as_slice())).collect(),
        Stmt::While(_, b) | Stmt::For { body: b, .. } => vec![b],
        Stmt::Switch { cases, default, .. } => cases.iter().map(|c| c.body.as_slice()).chain(default.iter().map(|b| b.as_slice())).collect(),
        _ => vec![],
    }
}

/// An expression that pauses by itself.
fn pauses(e: &Expr) -> bool {
    matches!(e.kind, EK::Wait(..) | EK::Await(_) | EK::AwaitAll(_) | EK::Input { .. } | EK::Key(_))
}

/// The expression is a place where the program can pause: a pause of its
/// own, or a call of a pausing function.
pub fn is_point(e: &Expr, susp: &[bool]) -> bool {
    pauses(e) || matches!(&e.kind, EK::Call(f, _) if susp[*f])
}

pub fn expr_has(e: &Expr, susp: &[bool]) -> bool {
    is_point(e, susp) || kids(e).into_iter().any(|k| expr_has(k, susp))
}

pub fn stmt_has(s: &Stmt, susp: &[bool]) -> bool {
    stmt_exprs(s).into_iter().any(|e| expr_has(e, susp)) || stmt_bodies(s).into_iter().any(|b| b.iter().any(|s| stmt_has(s, susp)))
}

/// Which functions can pause: those with a pause in them, and those that
/// call one that can.
pub fn pausing(prog: &Program) -> Vec<bool> {
    let mut susp = vec![false; prog.funcs.len()];
    loop {
        let mut changed = false;
        for (i, f) in prog.funcs.iter().enumerate() {
            if !susp[i] && f.body.iter().any(|s| stmt_has(s, &susp)) {
                susp[i] = true;
                changed = true;
            }
        }
        if !changed {
            return susp;
        }
    }
}

struct Hoist<'s> {
    susp: &'s [bool],
    locals: Vec<Var>,
    diags: Vec<Diag>,
}

fn trivial(e: &Expr) -> bool {
    matches!(e.kind, EK::Int(_) | EK::Float(_) | EK::Bool(_) | EK::Str(_))
}

fn hole() -> Expr {
    Expr { kind: EK::Bool(false), ty: Ty::Bool, span: Span::default() }
}

impl<'s> Hoist<'s> {
    fn has(&self, e: &Expr) -> bool {
        expr_has(e, self.susp)
    }

    fn cant(&mut self, sp: Span) {
        self.diags.push(Diag::new(sp, "the wasm target can't pause in the middle of this").note("put the await, wait, input or key() on a line of its own, into a variable, and use the variable here"));
    }

    /// A new variable holding e's value (not a copy of it).
    fn temp(&mut self, e: Expr, out: &mut Vec<Stmt>) -> Expr {
        let (ty, span) = (e.ty, e.span);
        let id = self.locals.len() as u32;
        self.locals.push(Var { name: "\u{1}t".into(), decl_block: 0, vers: vec![ty], dynamic: false, kind: LocalKind::Borrowed, span });
        let r = VarRef { key: VarKey::Local(id), ver: 0 };
        out.push(Stmt::Decl(r, e));
        Expr { kind: EK::Load(Place::Var(r)), ty, span }
    }

    /// Values worked out one after the other: everything up to the last
    /// one that pauses goes into variables, so nothing is half done when
    /// the pause comes.
    fn seq(&mut self, es: Vec<&mut Expr>, out: &mut Vec<Stmt>) {
        let Some(last) = es.iter().rposition(|e| self.has(e)) else { return };
        for (i, e) in es.into_iter().enumerate() {
            if i > last {
                break;
            }
            if trivial(e) {
                continue;
            }
            let v = std::mem::replace(e, hole());
            let v = self.lift(v, out, true);
            *e = self.temp(v, out);
        }
    }

    /// e with every pause inside it moved out in front (into `out`). With
    /// `root`, e itself may still be a pause, but nothing inside it is.
    fn lift(&mut self, mut e: Expr, out: &mut Vec<Stmt>, root: bool) -> Expr {
        if !self.has(&e) {
            return e;
        }
        let span = e.span;
        // `a and b`, `a or b`: b only runs sometimes, so it gets an `if`
        if matches!(&e.kind, EK::Binary(BinOp::And | BinOp::Or, _, b) if self.has(b)) {
            let EK::Binary(op, a, b) = e.kind else { unreachable!() };
            let a = self.lift(*a, out, true);
            let t = self.temp(a, out);
            let EK::Load(place) = t.kind else { unreachable!() };
            let mut inner = vec![];
            let b = self.lift(*b, &mut inner, true);
            inner.push(Stmt::Assign(place, b, span));
            let cond = if op == BinOp::And { t.clone() } else { Expr { kind: EK::Unary(UnOp::Not, Box::new(t.clone())), ty: Ty::Bool, span } };
            out.push(Stmt::If(vec![(cond, inner)], None));
            return t;
        }
        if matches!(&e.kind, EK::OptOr(_, d) if self.has(d)) {
            self.cant(span);
            return e;
        }
        let point = is_point(&e, self.susp);
        let ks = kids_mut(&mut e);
        self.seq(ks, out);
        if point && !root {
            return self.temp(e, out);
        }
        e
    }

    fn stmts(&mut self, ss: Vec<Stmt>) -> Vec<Stmt> {
        let mut out = vec![];
        for s in ss {
            self.stmt(s, &mut out);
        }
        out
    }

    fn slot(&mut self, s: &mut Slot, more: Vec<&mut Expr>, out: &mut Vec<Stmt>) {
        let mut es = slot_exprs_mut(s);
        es.extend(more);
        self.seq(es, out);
    }

    fn stmt(&mut self, s: Stmt, out: &mut Vec<Stmt>) {
        if !stmt_has(&s, self.susp) {
            out.push(s);
            return;
        }
        match s {
            Stmt::Decl(r, e) => {
                let e = self.lift(e, out, true);
                out.push(Stmt::Decl(r, e));
            }
            Stmt::Replace(r, e) => {
                let e = self.lift(e, out, true);
                out.push(Stmt::Replace(r, e));
            }
            Stmt::Assign(p, e, sp) => {
                let e = self.lift(e, out, true);
                out.push(Stmt::Assign(p, e, sp));
            }
            Stmt::Expr(e) => {
                let e = self.lift(e, out, true);
                out.push(Stmt::Expr(e));
            }
            Stmt::Return(Some(e)) => {
                let e = self.lift(e, out, true);
                out.push(Stmt::Return(Some(e)));
            }
            Stmt::OpAssign(p, op, e, sp) => {
                let e = self.lift(e, out, false);
                out.push(Stmt::OpAssign(p, op, e, sp));
            }
            Stmt::If(mut arms, mut els) => {
                // a later condition that pauses only runs when the ones
                // before it were false: it moves into the else
                if let Some(i) = (1..arms.len()).find(|&i| self.has(&arms[i].0)) {
                    let rest = arms.split_off(i);
                    els = Some(vec![Stmt::If(rest, els)]);
                }
                let (c, b) = arms.remove(0);
                let c = self.lift(c, out, false);
                let mut done = vec![(c, self.stmts(b))];
                for (c, b) in arms {
                    done.push((c, self.stmts(b)));
                }
                let els = els.map(|b| self.stmts(b));
                out.push(Stmt::If(done, els));
            }
            Stmt::While(c, body) => {
                if self.has(&c) {
                    // the condition is asked again every round, inside
                    let span = c.span;
                    let mut inner = vec![];
                    let t = self.lift(c, &mut inner, false);
                    let not = Expr { kind: EK::Unary(UnOp::Not, Box::new(t)), ty: Ty::Bool, span };
                    inner.push(Stmt::If(vec![(not, vec![Stmt::Break])], None));
                    inner.extend(self.stmts(body));
                    out.push(Stmt::While(Expr { kind: EK::Bool(true), ty: Ty::Bool, span }, inner));
                } else {
                    let body = self.stmts(body);
                    out.push(Stmt::While(c, body));
                }
            }
            Stmt::For { var, ty, mut start, mut end, inclusive, body, fits } => {
                self.seq(vec![&mut start, &mut end], out);
                let body = self.stmts(body);
                out.push(Stmt::For { var, ty, start, end, inclusive, body, fits });
            }
            Stmt::Switch { mut subject, cases, default } => {
                if let Some(s) = subject.as_mut() {
                    self.seq(vec![s], out);
                }
                let mut done = vec![];
                for c in cases {
                    for p in &c.pats {
                        if let Pat::Cond(e) = p {
                            if self.has(e) {
                                self.cant(e.span);
                            }
                        }
                    }
                    done.push(Case { pats: c.pats, body: self.stmts(c.body), falls: c.falls });
                }
                let default = default.map(|b| self.stmts(b));
                out.push(Stmt::Switch { subject, cases: done, default });
            }
            Stmt::Print(mut ps) => {
                let es = piece_exprs_mut(&mut ps);
                self.seq(es, out);
                out.push(Stmt::Print(ps));
            }
            Stmt::Assert(mut c, ps) => {
                if piece_exprs(&ps).into_iter().any(|e| self.has(e)) {
                    self.cant(c.span);
                }
                self.seq(vec![&mut c], out);
                out.push(Stmt::Assert(c, ps));
            }
            Stmt::SetField { mut at, op, mut value, span } => {
                self.slot(&mut at, vec![&mut value], out);
                out.push(Stmt::SetField { at, op, value, span });
            }
            Stmt::ListAdd(mut s, mut e) => {
                self.slot(&mut s, vec![&mut e], out);
                out.push(Stmt::ListAdd(s, e));
            }
            Stmt::ListClear(mut s) => {
                self.slot(&mut s, vec![], out);
                out.push(Stmt::ListClear(s));
            }
            Stmt::ListInsert { mut list, mut index, mut value, span } => {
                self.slot(&mut list, vec![&mut index, &mut value], out);
                out.push(Stmt::ListInsert { list, index, value, span });
            }
            other => out.push(other),
        }
    }
}

/// The function with its pauses moved to where the state machine can
/// take them: each the whole right side of a `x := ...`, a line of its
/// own, or a return.
pub fn hoist(f: &Func, susp: &[bool], diags: &mut Vec<Diag>) -> Func {
    let mut h = Hoist { susp, locals: f.locals.clone(), diags: vec![] };
    let body = h.stmts(f.body.clone());
    diags.append(&mut h.diags);
    Func { name: f.name.clone(), self_mut: f.self_mut, params: f.params.clone(), ret: f.ret, locals: h.locals, body, span: f.span }
}

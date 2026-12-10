// Moves instead of copies. Strings, lists and structs are values: putting
// one somewhere else (into a struct, a list, another variable, back from
// a function) copies it. When the variable it comes from is never read
// again, the copy is wasted work: the value can just be handed over, and
// the variable left empty (what frees it later finds nothing to free).
//
// This pass finds those places: a read of a local variable where the
// value will be owned by something else, that is the variable's only
// mention in its statement, with no read after it before the variable is
// given a new value or ends. Such a `Load` becomes a `Take`.
//
// Left alone: parameters and globals (not ours to empty), and a variable
// inside the block where something borrows from it (a `for x in v` item,
// a switch case's names): after that block it can be handed over again.
//
// One more: `e = Wrap(e)`, a `mut` parameter given a new value made
// around its old one. The old value moves into the new one (the caller's
// variable is empty only until the statement stores into it, and nothing
// that can stop the program runs in between).

use std::collections::{HashMap, HashSet};

use crate::ir::*;
use crate::lower::{walk_expr, walk_stmts};

pub fn run(prog: &mut Program) {
    for f in &mut prog.funcs {
        func(f);
    }
}

type Live = HashSet<VarKey>;

fn heap(t: Ty) -> bool {
    (t == Ty::Str || t.is_list() || t.is_struct()) && !t.is_task() && !t.is_threads()
}

fn func(f: &mut Func) {
    let mut ok: HashSet<VarKey> = HashSet::new();
    for (i, v) in f.locals.iter().enumerate() {
        if matches!(v.kind, LocalKind::Normal) && !v.dynamic {
            ok.insert(VarKey::Local(i as u32));
        }
    }
    // (One passed as a `mut` argument is fine: the function it's passed
    // to can't keep hold of it after it's done, so that's a mention like
    // any other.)
    let cx = Cx { ok, locals: &f.locals };
    let mut live = Live::new();
    let none = Live::new();
    block(&mut f.body, &mut live, &cx, &none, true);
}

struct Cx<'a> {
    ok: HashSet<VarKey>,
    locals: &'a [Var],
}

/// What's borrowed in this block: for each variable declared here that
/// borrows (a `for x in v` item, a switch case's names), the statements
/// it lasts for (from where it's made to where it's last mentioned) and
/// the variables it borrows from, which can't be emptied meanwhile.
fn borrows(ss: &[Stmt], locals: &[Var]) -> Vec<(usize, usize, Vec<VarKey>)> {
    let mut out = vec![];
    for (d, s) in ss.iter().enumerate() {
        if let Stmt::Decl(VarRef { key: VarKey::Local(i), .. }, e) = s {
            if matches!(locals[*i as usize].kind, LocalKind::Borrowed) {
                let me = VarKey::Local(*i);
                let mut roots = vec![];
                walk_expr(e, &mut |k, _| roots.push(k));
                let mut last = d;
                for (u, later) in ss.iter().enumerate().skip(d + 1) {
                    let mut seen = false;
                    walk_stmts(std::slice::from_ref(later), &mut |k, _| seen |= k == me);
                    if seen {
                        last = u;
                    }
                }
                out.push((d, last, roots));
            }
        }
    }
    // (one that borrows from a borrower lasts as long as the longest)
    for i in 0..out.len() {
        for j in 0..out.len() {
            let (dj, uj) = (out[j].0, out[j].1);
            let me = match &ss[dj] {
                Stmt::Decl(r, _) => r.key,
                _ => continue,
            };
            if out[i].2.contains(&me) && out[i].1 > uj {
                out[j].1 = out[i].1;
            }
        }
    }
    out
}

/// Walks the statements last to first. `live`: the variables read later
/// (comes in as those after the block, goes out as those before it).
/// `lp`: those read after a `break` or `continue` here.
fn block(ss: &mut [Stmt], live: &mut Live, cx: &Cx, lp: &Live, rewrite: bool) {
    let held = borrows(ss, cx.locals);
    if held.iter().all(|(_, _, roots)| !roots.iter().any(|k| cx.ok.contains(k))) {
        for s in ss.iter_mut().rev() {
            stmt(s, live, cx, lp, rewrite);
        }
        return;
    }
    for (i, s) in ss.iter_mut().enumerate().rev() {
        let mut ok = cx.ok.clone();
        for (d, u, roots) in &held {
            if *d <= i && i <= *u {
                for k in roots {
                    ok.remove(k);
                }
            }
        }
        let inner = Cx { ok, locals: cx.locals };
        stmt(s, live, &inner, lp, rewrite);
    }
}

/// Can working this out never stop the program? (Constants, variables
/// and their fields, and structs and lists made of those.)
fn cant_fail(e: &Expr) -> bool {
    match &e.kind {
        EK::Int(_) | EK::Float(_) | EK::Bool(_) | EK::Str(_) | EK::Load(_) => true,
        EK::Field(a, _) => cant_fail(a),
        EK::StructNew(_, xs) | EK::ListLit(xs) => xs.iter().all(cant_fail),
        _ => false,
    }
}

/// `p = Wrap(p)`: the one read of the mut parameter `p` in the value it's
/// given, where the new value will own it.
fn rewrap(e: &mut Expr, p: VarRef) -> bool {
    match &mut e.kind {
        EK::Load(Place::Deref(r)) if r.key == p.key && heap(e.ty) => {
            e.kind = EK::Take(Place::Deref(p));
            true
        }
        EK::StructNew(_, xs) | EK::ListLit(xs) => xs.iter_mut().any(|x| rewrap(x, p)),
        _ => false,
    }
}

fn uses(e: &Expr, live: &mut Live) {
    walk_expr(e, &mut |k, _| {
        live.insert(k);
    });
}

/// A value something else will own, with what else the statement
/// mentions (`also`, and the variables in `roots`).
fn owned(e: &mut Expr, also: &[&Expr], roots: &[VarKey], live: &mut Live, cx: &Cx, rewrite: bool) {
    let mut counts: HashMap<VarKey, usize> = HashMap::new();
    walk_expr(e, &mut |k, _| *counts.entry(k).or_insert(0) += 1);
    for x in also {
        walk_expr(x, &mut |k, _| *counts.entry(k).or_insert(0) += 1);
    }
    for k in roots {
        *counts.entry(*k).or_insert(0) += 1;
    }
    if rewrite {
        take(e, &counts, live, cx);
    }
    live.extend(counts.keys().copied());
}

fn take(e: &mut Expr, counts: &HashMap<VarKey, usize>, live: &Live, cx: &Cx) {
    if !heap(e.ty) {
        return;
    }
    match &mut e.kind {
        EK::Load(Place::Var(r)) => {
            if cx.ok.contains(&r.key) && counts.get(&r.key) == Some(&1) && !live.contains(&r.key) {
                let r = *r;
                e.kind = EK::Take(Place::Var(r));
            }
        }
        // what a struct or list is made of is owned by it
        EK::StructNew(_, xs) | EK::ListLit(xs) => {
            for x in xs {
                take(x, counts, live, cx);
            }
        }
        // a part of a variable that's used for the last time: the part
        // is handed over and the rest thrown away
        EK::Field(inner, _) | EK::OptValue(inner) => {
            if let EK::Load(Place::Var(r)) = &inner.kind {
                let whole = matches!(cx.locals_ty(r), Some(t) if heap(t));
                if whole && cx.ok.contains(&r.key) && counts.get(&r.key) == Some(&1) && !live.contains(&r.key) {
                    let r = *r;
                    inner.kind = EK::Take(Place::Var(r));
                }
            }
        }
        _ => {}
    }
}

impl Cx<'_> {
    fn locals_ty(&self, r: &VarRef) -> Option<Ty> {
        match r.key {
            VarKey::Local(i) => self.locals[i as usize].vers.get(r.ver as usize).copied(),
            VarKey::Global(_) => None,
        }
    }
    fn borrowed(&self, r: &VarRef) -> bool {
        matches!(r.key, VarKey::Local(i) if matches!(self.locals[i as usize].kind, LocalKind::Borrowed))
    }
}

/// A loop: what's read later at its top is what's read after it, by its
/// condition, and by its body before it's given a new value (worked out
/// by going round until nothing is added).
fn looped(head_uses: Live, body: &mut [Stmt], live: &mut Live, cx: &Cx, rewrite: bool) {
    let mut head: Live = live.clone();
    head.extend(head_uses);
    loop {
        let mut l = head.clone();
        block(body, &mut l, cx, &head, false);
        let before = head.len();
        head.extend(l);
        if head.len() == before {
            break;
        }
    }
    if rewrite {
        let mut l = head.clone();
        block(body, &mut l, cx, &head, true);
    }
    *live = head;
}

fn stmt(s: &mut Stmt, live: &mut Live, cx: &Cx, lp: &Live, rewrite: bool) {
    match s {
        Stmt::Return(e) => {
            live.clear();
            if let Some(e) = e {
                owned(e, &[], &[], live, cx, rewrite);
            }
        }
        Stmt::Break | Stmt::Continue => *live = lp.clone(),
        Stmt::Decl(r, e) | Stmt::Replace(r, e) => {
            // `a, b := f()`: each part is taken out of what f gave back
            // (kept in a variable nothing else can name), not copied
            if rewrite && heap(e.ty) {
                if let EK::Field(inner, i) = &e.kind {
                    if let (EK::Load(Place::Var(t)), Ty::Struct(sid)) = (&inner.kind, inner.ty) {
                        if let VarKey::Local(l) = t.key {
                            let v = &cx.locals[l as usize];
                            if v.name.starts_with("\u{1}tup") && matches!(v.kind, LocalKind::Normal) && !v.dynamic {
                                e.kind = EK::TakeField(Place::Var(*t), sid, *i);
                            }
                        }
                    }
                }
            }
            live.remove(&r.key);
            if cx.borrowed(r) {
                uses(e, live);
            } else {
                owned(e, &[], &[], live, cx, rewrite);
            }
        }
        Stmt::Assign(Place::Var(r), e, _) => {
            // (`s = s + ...` adds to the string where it is: s is read)
            if self_append(&Place::Var(*r), e).is_some() {
                uses(e, live);
                live.insert(r.key);
                return;
            }
            live.remove(&r.key);
            owned(e, &[], &[], live, cx, rewrite);
        }
        Stmt::Assign(Place::Deref(r), e, _) => {
            let k = r.key;
            let mut n = 0;
            walk_expr(e, &mut |x, _| n += (x == k) as usize);
            let wraps = matches!(e.kind, EK::StructNew(..) | EK::ListLit(_));
            if rewrite && n == 1 && wraps && cant_fail(e) {
                let r = *r;
                rewrap(e, r);
            }
            owned(e, &[], &[k], live, cx, rewrite);
        }
        Stmt::SetField { at, op, value, .. } => {
            let root = at.root.var().key;
            let idx: Vec<&Expr> = at.indexes().collect();
            if op.is_none() {
                owned(value, &idx, &[root], live, cx, rewrite);
            } else {
                uses(value, live);
                for i in idx {
                    uses(i, live);
                }
                live.insert(root);
            }
        }
        Stmt::ListAdd(at, value) => {
            let root = at.root.var().key;
            let idx: Vec<&Expr> = at.indexes().collect();
            owned(value, &idx, &[root], live, cx, rewrite);
        }
        Stmt::ListInsert { list, index, value, .. } => {
            let root = list.root.var().key;
            let mut idx: Vec<&Expr> = list.indexes().collect();
            idx.push(index);
            owned(value, &idx, &[root], live, cx, rewrite);
        }
        Stmt::If(arms, els) => {
            let after = live.clone();
            let mut out = Live::new();
            for (_, b) in arms.iter_mut() {
                let mut l = after.clone();
                block(b, &mut l, cx, lp, rewrite);
                out.extend(l);
            }
            match els {
                Some(b) => {
                    let mut l = after.clone();
                    block(b, &mut l, cx, lp, rewrite);
                    out.extend(l);
                }
                None => out.extend(after),
            }
            for (c, _) in arms.iter() {
                uses(c, &mut out);
            }
            *live = out;
        }
        Stmt::While(c, body) => {
            let mut head = Live::new();
            uses(c, &mut head);
            looped(head, body, live, cx, rewrite);
        }
        Stmt::For { var, start, end, body, .. } => {
            let mut head = Live::new();
            uses(start, &mut head);
            uses(end, &mut head);
            head.insert(var.key);
            looped(head, body, live, cx, rewrite);
        }
        Stmt::Switch { subject, cases, default } => {
            let after = live.clone();
            // with a fallthrough, a case's end runs on into the next
            // one: everything the cases mention counts as read later
            let mut extra = Live::new();
            if cases.iter().any(|c| c.falls) {
                for c in cases.iter() {
                    walk_stmts(&c.body, &mut |k, _| {
                        extra.insert(k);
                    });
                }
                if let Some(b) = default {
                    walk_stmts(b, &mut |k, _| {
                        extra.insert(k);
                    });
                }
            }
            let mut out = Live::new();
            for c in cases.iter_mut() {
                let mut l = after.clone();
                l.extend(extra.iter().copied());
                block(&mut c.body, &mut l, cx, lp, rewrite);
                out.extend(l);
                for p in &c.pats {
                    if let Pat::Cond(e) = p {
                        uses(e, &mut out);
                    }
                }
            }
            match default {
                Some(b) => {
                    let mut l = after.clone();
                    block(b, &mut l, cx, lp, rewrite);
                    out.extend(l);
                }
                None => out.extend(after),
            }
            if let Some(e) = subject {
                uses(e, &mut out);
            }
            *live = out;
        }
        other => {
            walk_stmts(std::slice::from_ref(other), &mut |k, _| {
                live.insert(k);
            });
        }
    }
}

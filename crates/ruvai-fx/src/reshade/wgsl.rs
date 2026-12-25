//! One entry point of an effect as WGSL, with only what it uses.
//!
//! Every variable gets a new name, so nothing clashes with WGSL's own words.
//! Matrices are kept row by row, as `.fx` indexes them: a float3x2 is three
//! `vec2`s, and `mul` turns its arguments round.

use super::ast::*;
use super::consts::{candidates, swizzle};
use super::pre::Res;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::rc::Rc;

#[path = "builtin.rs"]
mod builtin;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Vertex,
    Pixel,
    Compute,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SamplerDef {
    /// clamp, repeat, mirror or border, for each direction.
    pub address: [Address; 3],
    pub linear: [bool; 3],
    pub lod: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Address {
    Clamp,
    Repeat,
    Mirror,
    Border,
}

/// What an effect's entry points share.
#[derive(Default)]
pub struct Shared {
    /// A global uniform's place in the buffer, in vec4s.
    pub slots: BTreeMap<usize, u32>,
    pub slot_count: u32,
    /// Sampled textures by the global's number, and whether as sRGB.
    pub images: Vec<(usize, bool)>,
    pub samplers: Vec<SamplerDef>,
    pub storages: Vec<usize>,
}

/// A value handed from the vertex to the pixel shader.
pub type Varying = (String, Ty);

#[derive(Clone, Debug)]
struct Val {
    s: String,
    ty: Ty,
    /// It names a place that can be written.
    place: bool,
    /// Nothing to work out: may be written twice.
    simple: bool,
    number: Option<f64>,
}

#[derive(Clone)]
enum Local {
    Var(String, Ty),
    Handle(usize),
}

#[derive(Default)]
struct Fun {
    out: String,
    scopes: Vec<HashMap<Rc<str>, Local>>,
    ret: Option<Ty>,
    space: Space,
    /// Whole numbers that never change.
    known: HashMap<Rc<str>, u32>,
}

pub struct Gen<'a> {
    tree: &'a Tree,
    stage: Stage,
    shared: &'a mut Shared,
    f: Fun,
    n: u32,
    done: Vec<String>,
    made: HashMap<(usize, Vec<usize>), String>,
    /// Declarations by the global's number, so they come out in order.
    globals: BTreeMap<usize, (String, String)>,
    structs: BTreeMap<usize, String>,
    helpers: BTreeMap<String, String>,
    /// Handles used by this entry point.
    pub reads: Vec<usize>,
    pub discards: bool,
}

fn scalar(b: Base) -> &'static str {
    match b {
        Base::Bool => "bool",
        Base::Int => "i32",
        Base::Uint => "u32",
        _ => "f32",
    }
}

fn lit(b: Base, v: f64) -> String {
    match b {
        Base::Bool => (v != 0.0).to_string(),
        Base::Int if v <= i32::MIN as f64 => "(-2147483647i - 1i)".into(),
        Base::Int if v < 0.0 => format!("({}i)", v as i32),
        Base::Int => format!("{}i", v as i32),
        Base::Uint => format!("{}u", v as i64 as u32),
        _ => {
            let f = (v as f32).clamp(f32::MIN, f32::MAX);
            let f = if f.is_nan() { 0.0 } else { f };
            // Below this it isn't a normal number, which WGSL refuses.
            let f = if f.abs() < f32::MIN_POSITIVE { 0.0 } else { f };
            if f < 0.0 { format!("({f:?}f)") } else { format!("{f:?}f") }
        }
    }
}

const COMP: [&str; 4] = ["x", "y", "z", "w"];

impl<'a> Gen<'a> {
    pub fn new(tree: &'a Tree, stage: Stage, shared: &'a mut Shared) -> Self {
        Self {
            tree,
            stage,
            shared,
            f: Fun::default(),
            n: 0,
            done: vec![],
            made: HashMap::new(),
            globals: BTreeMap::new(),
            structs: BTreeMap::new(),
            helpers: BTreeMap::new(),
            reads: vec![],
            discards: false,
        }
    }

    fn fresh(&mut self, hint: &str) -> String {
        self.n += 1;
        let hint: String = hint.chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect();
        format!("v{}_{hint}", self.n)
    }

    fn line(&mut self, s: impl AsRef<str>) {
        self.f.out += s.as_ref();
        self.f.out.push('\n');
    }

    fn val(s: impl Into<String>, ty: Ty) -> Val {
        Val { s: s.into(), ty, place: false, simple: false, number: None }
    }

    fn constant(&self, ty: Ty, v: &[f64]) -> Val {
        let b = ty.base();
        if ty.is_scalar() {
            return Val { s: lit(b, v[0]), ty, place: false, simple: true, number: Some(v[0]) };
        }
        let parts: Vec<_> = v.iter().map(|x| lit(b, *x)).collect();
        Val { s: format!("{}({})", self.shape(&ty), parts.join(", ")), ty, place: false, simple: true, number: None }
    }

    /// Give a value a name, unless it's cheap to write again.
    fn keep(&mut self, v: Val) -> Val {
        if v.simple {
            return v;
        }
        let n = self.fresh("t");
        self.line(format!("let {n} = {};", v.s));
        Val { s: n, place: false, simple: true, ..v }
    }

    /// A numeric type's name.
    fn shape(&self, t: &Ty) -> String {
        let b = scalar(t.base());
        match (t.rows, t.cols) {
            (1, 1) => b.into(),
            (n, 1) => format!("vec{n}<{b}>"),
            // One row of many columns acts as a vector.
            (1, n) => format!("vec{n}<{b}>"),
            (r, c) => format!("mat{r}x{c}<f32>"),
        }
    }

    fn type_name(&mut self, t: &Ty) -> Res<String> {
        let one = match &t.kind {
            Kind::Struct(n) => self.structure(n)?.1,
            Kind::Num(_) => self.shape(t),
            _ => return Err("textures can't be kept in variables".into()),
        };
        Ok(match t.array {
            Some(n) => format!("array<{one}, {}>", n.max(1)),
            None => one,
        })
    }

    fn structure(&mut self, path: &str) -> Res<(usize, String)> {
        let i = self.tree.global(path, &self.f.space).ok_or_else(|| format!("unknown struct {path}"))?;
        let name = format!("S{i}");
        if !self.structs.contains_key(&i) {
            self.structs.insert(i, String::new());
            let mut s = format!("struct {name} {{\n");
            for (n, t) in self.fields(i)? {
                writeln!(s, "  m_{n}: {},", self.type_name(&t)?).unwrap();
            }
            self.structs.insert(i, s + "}\n");
        }
        Ok((i, name))
    }

    fn fields(&self, i: usize) -> Res<Vec<(Rc<str>, Ty)>> {
        let Global::Struct { fields, space } = &self.tree.all[i].1 else { return Err("not a struct".into()) };
        fields.iter().map(|f| Ok((f.name.clone(), self.full_type(f, space)?))).collect()
    }

    /// A variable's type with its array size worked out.
    fn full_type(&self, v: &Var, space: &Space) -> Res<Ty> {
        let mut t = v.ty.clone();
        match &v.sizes[..] {
            [] => {}
            [Some(e)] => {
                let n = self.tree.eval(e, space).ok_or_else(|| format!("{}({}): the size of {} isn't known up front", e.file, e.line, v.name))?.1[0];
                t.array = Some(n as u32);
            }
            [None] => {
                t.array = Some(match &v.init {
                    Some(Expr { e: Ex::List(l), .. }) => l.len() as u32,
                    _ => return Err(format!("{} has no size", v.name)),
                });
            }
            _ => return Err(format!("{}: arrays of arrays aren't supported", v.name)),
        }
        Ok(t)
    }

    fn fail<X>(e: &Expr, m: impl std::fmt::Display) -> Res<X> {
        Err(format!("{}({}): {m}", e.file, e.line))
    }

    fn cast(&mut self, v: Val, to: &Ty) -> Res<Val> {
        if v.ty == *to {
            return Ok(v);
        }
        let same_struct = |a: &Ty, b: &Ty| match (&a.kind, &b.kind) {
            (Kind::Struct(x), Kind::Struct(y)) => a.array == b.array && self.tree.global(x, &self.f.space) == self.tree.global(y, &self.f.space),
            _ => false,
        };
        if same_struct(&v.ty, to) {
            return Ok(v);
        }
        if !v.ty.is_num() || !to.is_num() {
            if matches!(to.kind, Kind::Struct(_)) && v.number == Some(0.0) {
                let n = self.type_name(to)?;
                return Ok(Self::val(format!("{n}()"), to.clone()));
            }
            if v.ty.array.is_some() && v.ty.array == to.array && v.ty.base() != Base::Void {
                let (one_from, one_to) = (Ty { array: None, ..v.ty.clone() }, Ty { array: None, ..to.clone() });
                let v = self.keep(v);
                let mut parts = vec![];
                for i in 0..to.array.unwrap() {
                    parts.push(self.cast(Self::val(format!("{}[{i}]", v.s), one_from.clone()), &one_to)?.s);
                }
                let n = self.type_name(to)?;
                return Ok(Self::val(format!("{n}({})", parts.join(", ")), to.clone()));
            }
            return Err(format!("can't turn {:?} into {:?}", v.ty, to));
        }
        if let (Some(x), true) = (v.number, to.is_scalar()) {
            let x = super::consts::convert((v.ty, vec![x]), to).unwrap();
            return Ok(self.constant(to.clone(), &x));
        }
        let b = to.base();
        // One row of many columns is a vector here.
        let flat = |t: &Ty| if t.rows == 1 { Ty::num(t.base(), t.cols, 1) } else { t.clone() };
        let (from, want) = (flat(&v.ty), flat(to));
        let simple = v.simple;
        let s = if from.is_matrix() || want.is_matrix() {
            if from.is_scalar() {
                let v = self.cast(v, &Ty::vec(Base::Float, 1))?;
                let v = self.keep(v);
                format!("{}({})", self.shape(&want), vec![v.s; want.size() as usize].join(", "))
            } else if (from.rows, from.cols) == (want.rows, want.cols) {
                v.s
            } else {
                let v = self.keep(v);
                let all: Vec<String> = match from.is_matrix() {
                    true if want.is_matrix() => (0..want.rows).flat_map(|r| (0..want.cols).map(move |c| (r, c))).map(|(r, c)| format!("{}[{r}][{c}]", v.s)).collect(),
                    true => (0..from.rows).flat_map(|r| (0..from.cols).map(move |c| (r, c))).map(|(r, c)| format!("{}[{r}][{c}]", v.s)).collect(),
                    false => (0..from.rows as usize).map(|i| format!("{}.{}", v.s, COMP[i])).collect(),
                };
                if (from.is_matrix() && want.is_matrix() && (from.rows < want.rows || from.cols < want.cols)) || all.len() < want.size() as usize {
                    return Err(format!("can't turn {from:?} into {want:?}"));
                }
                format!("{}({})", self.shape(&want), all[..want.size() as usize].join(", "))
            }
        } else {
            let n = want.rows;
            let mut s = v.s;
            if from.rows > n {
                s = format!("{s}.{}", &"xyzw"[..n as usize]);
            } else if from.rows < n && from.rows != 1 {
                // Not proper, but packs do it, and the rest is then 0.
                let zero = lit(from.base(), 0.0);
                s = format!("{}({s}{})", self.shape(&Ty::vec(from.base(), n)), format!(", {zero}").repeat((n - from.rows) as usize));
            }
            let one = Ty::num(b, if from.rows == 1 { 1 } else { n }, 1);
            if from.base() != b {
                s = format!("{}({s})", self.shape(&one));
            }
            if from.rows == 1 && n > 1 {
                s = format!("{}({s})", self.shape(&want));
            }
            s
        };
        Ok(Val { s, ty: to.clone(), place: false, simple, number: None })
    }

    fn find(&self, name: &str) -> Option<Local> {
        self.f.scopes.iter().rev().find_map(|s| s.get(name).cloned())
    }

    fn handle(&self, e: &Expr) -> Option<usize> {
        let Ex::Name(n) = &e.e else { return None };
        match self.find(n) {
            Some(Local::Handle(i)) => Some(i),
            Some(_) => None,
            None => self.tree.global(n, &self.f.space).filter(|i| matches!(self.tree.all[*i].1, Global::Object { .. })),
        }
    }

    fn name(&mut self, e: &Expr, n: &str) -> Res<Val> {
        if let Some(l) = self.find(n) {
            return match l {
                Local::Var(s, ty) => Ok(Val { s, ty, place: true, simple: true, number: None }),
                Local::Handle(_) => Self::fail(e, format!("{n} isn't a value")),
            };
        }
        let Some(i) = self.tree.global(n, &self.f.space) else { return Self::fail(e, format!("{n} isn't defined")) };
        if let Some((t, v)) = self.tree.eval(e, &self.f.space) {
            return Ok(self.constant(t, &v));
        }
        let tree = self.tree;
        let Global::Var { var, space, store, .. } = &tree.all[i].1 else { return Self::fail(e, format!("{n} isn't a value")) };
        let ty = self.full_type(var, space)?;
        if *store == Store::Uniform && ty.array.is_none() {
            let slot = self.slot(i, &ty)?;
            return Ok(self.uniform(&slot.to_string(), &ty));
        }
        let name = format!("g{i}");
        if !self.globals.contains_key(&i) {
            self.globals.insert(i, Default::default());
            let t = self.type_name(&ty)?;
            // Made as if in a function of its own, run before the shader.
            let outer = std::mem::replace(&mut self.f, Fun { space: space.clone(), scopes: vec![HashMap::new()], ..Default::default() });
            let mut decl = format!("var<private> {name}: {t};");
            if *store == Store::Uniform {
                let slot = self.slot(i, &ty)?;
                let one = Ty { array: None, ..ty.clone() };
                for k in 0..ty.array.unwrap() {
                    let v = self.uniform(&(slot + k * one.rows.max(1) as u32 / if one.is_matrix() { 1 } else { one.rows.max(1) as u32 }).to_string(), &one);
                    self.line(format!("{name}[{k}] = {};", v.s));
                }
            } else if *store == Store::Shared {
                decl = format!("var<workgroup> {name}: {t};");
            } else if let Some(init) = &var.init {
                let known = match &init.e {
                    Ex::List(l) if ty.array.is_some() && matches!(ty.kind, Kind::Num(_)) && l.len() as u32 == ty.array.unwrap() => {
                        let one = Ty { array: None, ..ty.clone() };
                        l.iter().map(|x| tree.eval(x, space).and_then(|v| super::consts::convert(v, &one)).map(|v| self.constant(one.clone(), &v).s)).collect::<Option<Vec<_>>>()
                    }
                    _ => None,
                };
                match known {
                    Some(k) => decl = format!("var<private> {name}: {t} = {t}({});", k.join(", ")),
                    None => {
                        let v = self.initial(init, &ty)?;
                        self.line(format!("{name} = {};", v.s));
                    }
                }
            }
            let made = std::mem::replace(&mut self.f, outer);
            self.globals.insert(i, (decl, made.out));
        }
        Ok(Val { s: name, ty, place: true, simple: true, number: None })
    }

    fn slot(&mut self, i: usize, ty: &Ty) -> Res<u32> {
        if let Some(s) = self.shared.slots.get(&i) {
            return Ok(*s);
        }
        if !matches!(ty.kind, Kind::Num(_)) {
            return Err("a uniform can't be a struct".into());
        }
        let s = self.shared.slot_count;
        self.shared.slot_count += ty.array.unwrap_or(1) * if ty.cols > 1 { ty.rows as u32 } else { 1 };
        self.shared.slots.insert(i, s);
        Ok(s)
    }

    fn uniform(&self, slot: &str, ty: &Ty) -> Val {
        let s = if ty.cols > 1 && ty.rows > 1 {
            let base: u32 = slot.parse().unwrap_or(0);
            let rows: Vec<_> = (0..ty.rows as u32).map(|r| format!("bitcast<vec{}<f32>>(U.d[{}].{})", ty.cols, base + r, &"xyzw"[..ty.cols as usize])).collect();
            format!("{}({})", self.shape(ty), rows.join(", "))
        } else {
            let n = ty.size();
            let raw = format!("U.d[{slot}].{}", &"xyzw"[..n as usize]);
            let v = |b: &str| if n == 1 { b.to_string() } else { format!("vec{n}<{b}>") };
            match ty.base() {
                Base::Bool => format!("({raw} != {}(0u))", v("u32")),
                Base::Uint => raw,
                b => format!("bitcast<{}>({raw})", v(scalar(b))),
            }
        };
        Self::val(s, ty.clone())
    }

    /// A value for a variable of this type, `{ }` included.
    fn initial(&mut self, e: &Expr, ty: &Ty) -> Res<Val> {
        let Ex::List(l) = &e.e else {
            let v = self.expr(e)?;
            if ty.array.is_some() && v.ty.is_num() {
                let one = self.cast(v, &Ty { array: None, ..ty.clone() })?;
                let one = self.keep(one);
                let n = self.type_name(ty)?;
                return Ok(Self::val(format!("{n}({})", vec![one.s; ty.array.unwrap() as usize].join(", ")), ty.clone()));
            }
            return self.cast(v, ty).or_else(|m| Self::fail(e, m));
        };
        let name = self.type_name(ty)?;
        if let Some(n) = ty.array {
            let one = Ty { array: None, ..ty.clone() };
            let mut parts = vec![];
            for x in l.iter().take(n as usize) {
                parts.push(self.initial(x, &one)?.s);
            }
            let zero = self.type_name(&one)?;
            while parts.len() < n as usize {
                parts.push(format!("{zero}()"));
            }
            return Ok(Self::val(format!("{name}({})", parts.join(", ")), ty.clone()));
        }
        if let Kind::Struct(p) = &ty.kind {
            let i = self.structure(p)?.0;
            let fields = self.fields(i)?;
            let mut parts = vec![];
            for (k, (_, t)) in fields.iter().enumerate() {
                parts.push(match l.get(k) {
                    Some(x) => self.initial(x, t)?.s,
                    None => format!("{}()", self.type_name(t)?),
                });
            }
            return Ok(Self::val(format!("{name}({})", parts.join(", ")), ty.clone()));
        }
        // Rows of a matrix may be listed on their own.
        let mut flat = vec![];
        for x in l {
            match &x.e {
                Ex::List(more) => flat.extend(more.iter().cloned()),
                _ => flat.push(x.clone()),
            }
        }
        self.make(e, ty, &flat)
    }

    fn make(&mut self, e: &Expr, ty: &Ty, args: &[Expr]) -> Res<Val> {
        let mut parts = vec![];
        let mut n = 0;
        let mut vals = vec![];
        for a in args {
            vals.push(self.expr(a)?);
        }
        if let [v] = &vals[..] {
            return self.cast(v.clone(), ty).or_else(|m| Self::fail(e, m));
        }
        for v in vals {
            if !v.ty.is_num() {
                return Self::fail(e, "that can't be part of a vector");
            }
            n += v.ty.size() as usize;
            let v = if v.ty.is_matrix() { self.cast_flat(v) } else { vec![v] };
            for v in v {
                let to = Ty { kind: Kind::Num(ty.base()), ..v.ty.clone() };
                parts.push(self.cast(v, &to)?.s);
            }
        }
        if n != ty.size() as usize {
            return Self::fail(e, format!("needs {} values, not {n}", ty.size()));
        }
        // Rows that don't line up with vectors are taken apart.
        let shape = self.shape(ty);
        if ty.is_matrix() && ty.rows > 1 {
            let c = ty.cols as usize;
            let flat = format!("array<f32, {n}>");
            let _ = flat;
            let mut all = vec![];
            for (p, a) in parts.iter().zip(args) {
                let _ = a;
                all.push(p.clone());
            }
            if all.len() != n && all.len() != ty.rows as usize {
                return self.regroup(e, ty, args);
            }
            if all.len() == ty.rows as usize && c > 1 && n != all.len() {
                // Whole rows, if each is one.
                let mut rows = true;
                for a in args {
                    let v = self.expr(a)?;
                    rows &= v.ty.size() as usize == c;
                }
                if !rows {
                    return self.regroup(e, ty, args);
                }
            }
            return Ok(Self::val(format!("{shape}({})", all.join(", ")), ty.clone()));
        }
        Ok(Self::val(format!("{shape}({})", parts.join(", ")), ty.clone()))
    }

    /// A matrix from vectors that don't match its rows.
    fn regroup(&mut self, _e: &Expr, ty: &Ty, args: &[Expr]) -> Res<Val> {
        let mut all = vec![];
        for a in args {
            let v = self.expr(a)?;
            let to = Ty { kind: Kind::Num(Base::Float), ..v.ty.clone() };
            let v = self.cast(v, &to)?;
            let v = self.keep(v);
            match v.ty.size() {
                1 => all.push(v.s),
                n => all.extend((0..n as usize).map(|i| format!("{}.{}", v.s, COMP[i]))),
            }
        }
        Ok(Self::val(format!("{}({})", self.shape(ty), all.join(", ")), ty.clone()))
    }

    fn cast_flat(&mut self, v: Val) -> Vec<Val> {
        let v = self.keep(v);
        (0..v.ty.rows).map(|r| Self::val(format!("{}[{r}]", v.s), Ty::vec(Base::Float, v.ty.cols))).collect()
    }

    /// The type two values meet in.
    fn meet(&self, a: &Ty, b: &Ty) -> Res<Ty> {
        if !a.is_num() || !b.is_num() {
            return Err(format!("can't combine {a:?} and {b:?}"));
        }
        let base = a.base().max(b.base());
        Ok(if a.is_scalar() {
            Ty { kind: Kind::Num(base), ..b.clone() }
        } else if b.is_scalar() {
            Ty { kind: Kind::Num(base), ..a.clone() }
        } else if a.is_matrix() == b.is_matrix() {
            Ty::num(base, a.rows.min(b.rows), a.cols.min(b.cols))
        } else if a.size() == b.size() {
            Ty { kind: Kind::Num(base), ..a.clone() }
        } else {
            return Err(format!("can't combine {a:?} and {b:?}"));
        })
    }

    fn binary(&mut self, op: &str, a: Val, b: Val) -> Res<Val> {
        let mut ty = self.meet(&a.ty, &b.ty)?;
        if matches!(op, "&&" | "||") {
            ty.kind = Kind::Num(Base::Bool);
            let (a, b) = (self.cast(a, &ty)?, self.cast(b, &ty)?);
            let op = if ty.is_scalar() { op } else { &op[..1] };
            return Ok(Self::val(format!("({} {op} {})", a.s, b.s), ty));
        }
        let test = matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=");
        if ty.base() == Base::Bool && !(matches!(op, "==" | "!=" | "&" | "|")) {
            ty.kind = Kind::Num(Base::Int);
        }
        if matches!(op, "&" | "|" | "^" | "<<" | ">>" | "~") && ty.base() == Base::Float {
            ty.kind = Kind::Num(Base::Int);
        }
        if matches!(op, "<<" | ">>") {
            let left = Ty { kind: Kind::Num(a.ty.base().max(Base::Int).min(Base::Uint)), ..ty.clone() };
            let a = self.cast(a, &left)?;
            let b = self.cast(b, &Ty { kind: Kind::Num(Base::Uint), ..ty })?;
            return Ok(Self::val(format!("({} {op} {})", a.s, b.s), left));
        }
        let (a, b) = (self.cast(a, &ty)?, self.cast(b, &ty)?);
        if ty.is_matrix() && ty.rows > 1 && !matches!(op, "+" | "-") {
            let (a, b) = (self.keep(a), self.keep(b));
            let rows: Vec<_> = (0..ty.rows).map(|r| format!("{}[{r}] {op} {}[{r}]", a.s, b.s)).collect();
            if test {
                return Err("matrices can't be compared".into());
            }
            return Ok(Self::val(format!("{}({})", self.shape(&ty), rows.join(", ")), ty));
        }
        let s = format!("({} {op} {})", a.s, b.s);
        if test {
            ty.kind = Kind::Num(Base::Bool);
        }
        Ok(Self::val(s, ty))
    }

    fn expr(&mut self, e: &Expr) -> Res<Val> {
        self.expr_inner(e).map_err(|m| if m.contains("): ") { m } else { format!("{}({}): {m}", e.file, e.line) })
    }

    fn expr_inner(&mut self, e: &Expr) -> Res<Val> {
        match &e.e {
            Ex::Int(..) | Ex::Float(_) | Ex::Bool(_) => {
                let (t, v) = self.tree.eval(e, &self.f.space).unwrap();
                Ok(self.constant(t, &v))
            }
            Ex::Str(_) => Err("text has no use in a shader".into()),
            Ex::Name(n) => self.name(e, n),
            Ex::Un(op, a) => {
                let v = self.expr(a)?;
                if !v.ty.is_num() {
                    return Err(format!("{op} needs a number"));
                }
                match *op {
                    "-" => {
                        if let Some(x) = v.number {
                            let ty = if v.ty.base() == Base::Float { v.ty } else { Ty::vec(Base::Int, 1) };
                            return Ok(self.constant(ty, &[-x]));
                        }
                        let ty = match v.ty.base() {
                            Base::Float => v.ty.clone(),
                            _ => Ty { kind: Kind::Num(Base::Int), ..v.ty.clone() },
                        };
                        let v = self.cast(v, &ty)?;
                        if ty.is_matrix() && ty.rows > 1 {
                            return Ok(Self::val(format!("({} * -1.0f)", v.s), ty));
                        }
                        Ok(Self::val(format!("(-{})", v.s), ty))
                    }
                    "!" => {
                        let ty = Ty { kind: Kind::Num(Base::Bool), ..v.ty.clone() };
                        let v = self.cast(v, &ty)?;
                        Ok(Self::val(format!("(!{})", v.s), ty))
                    }
                    _ => {
                        let ty = Ty { kind: Kind::Num(v.ty.base().max(Base::Int).min(Base::Uint)), ..v.ty.clone() };
                        let v = self.cast(v, &ty)?;
                        Ok(Self::val(format!("(~{})", v.s), ty))
                    }
                }
            }
            Ex::Step(op, first, a) => {
                let v = self.expr(a)?;
                let old = if *first { v.clone() } else { self.copy(v.clone()) };
                let one = self.constant(Ty::vec(Base::Int, 1), &[1.0]);
                let new = self.binary(&op[..1], v, one)?;
                self.store(a, new)?;
                if *first { self.expr(a) } else { Ok(old) }
            }
            Ex::Bin(op, a, b) => {
                let (a, b) = (self.expr(a)?, self.expr(b)?);
                self.binary(op, a, b)
            }
            Ex::Set(..) => {
                let target = self.set(e)?;
                self.expr(&target)
            }
            Ex::Comma(a, b) => {
                self.effect(a)?;
                self.expr(b)
            }
            Ex::If(c, a, b) => {
                let (c, a, b) = (self.expr(c)?, self.expr(a)?, self.expr(b)?);
                let ty = if a.ty == b.ty { a.ty.clone() } else { self.meet(&a.ty, &b.ty)? };
                if !ty.is_num() || (ty.is_matrix() && ty.rows > 1) {
                    let c = self.cast(c, &Ty::vec(Base::Bool, 1))?;
                    let (a, b) = (self.cast(a, &ty)?, self.cast(b, &ty)?);
                    let n = self.fresh("if");
                    let t = self.type_name(&ty)?;
                    self.line(format!("var {n}: {t};\nif {} {{ {n} = {}; }} else {{ {n} = {}; }}", c.s, a.s, b.s));
                    return Ok(Val { simple: true, ..Self::val(n, ty) });
                }
                let wide = c.ty.size() > 1;
                let ty = if wide { self.meet(&ty, &Ty { kind: ty.kind.clone(), ..c.ty.clone() })? } else { ty };
                let c = self.cast(c, &if wide { Ty { kind: Kind::Num(Base::Bool), ..ty.clone() } } else { Ty::vec(Base::Bool, 1) })?;
                let (a, b) = (self.cast(a, &ty)?, self.cast(b, &ty)?);
                Ok(Self::val(format!("select({}, {}, {})", b.s, a.s, c.s), ty))
            }
            Ex::Cast(ty, a) => {
                if let Ex::List(_) = a.e {
                    return self.initial(a, ty);
                }
                let v = self.expr(a)?;
                self.cast(v, ty)
            }
            Ex::Make(ty, args) => self.make(e, ty, args),
            Ex::List(_) => Err("a list of values needs a type here".into()),
            Ex::Field(a, f) => self.field(a, f),
            Ex::Index(a, i) => {
                let v = self.expr(a)?;
                let i = self.expr(i)?;
                let want = if i.ty.base() == Base::Uint { Base::Uint } else { Base::Int };
                let i = self.cast(i, &Ty::vec(want, 1))?;
                let i = self.keep(i);
                let ty = if v.ty.array.is_some() {
                    Ty { array: None, ..v.ty.clone() }
                } else if v.ty.is_matrix() && v.ty.rows > 1 {
                    Ty::vec(v.ty.base(), v.ty.cols)
                } else if v.ty.is_num() && v.ty.size() > 1 {
                    Ty::vec(v.ty.base(), 1)
                } else {
                    return Err("that has no parts to index".into());
                };
                let v = if v.place || i.number.is_some() { v } else { self.copy_var(v)? };
                Ok(Val { s: format!("{}[{}]", v.s, i.s), ty, place: v.place, simple: v.simple, number: None })
            }
            Ex::Call(f, args) => self.call(e, f, args),
        }
    }

    /// The value as it is now, whatever happens to where it came from.
    fn copy(&mut self, v: Val) -> Val {
        if v.number.is_some() { v } else { self.keep(Val { simple: false, ..v }) }
    }

    fn copy_var(&mut self, v: Val) -> Res<Val> {
        let n = self.fresh("c");
        self.line(format!("var {n} = {};", v.s));
        Ok(Val { s: n, place: true, simple: true, ..v })
    }

    fn field(&mut self, a: &Expr, f: &str) -> Res<Val> {
        let v = self.expr(a)?;
        if let Kind::Struct(p) = &v.ty.kind {
            let i = self.structure(p)?.0;
            let ty = self.fields(i)?.into_iter().find(|x| *x.0 == *f).ok_or_else(|| format!("no field {f}"))?.1;
            return Ok(Val { s: format!("{}.m_{f}", v.s), ty, number: None, ..v });
        }
        if !v.ty.is_num() {
            return Err(format!("no field {f}"));
        }
        if v.ty.is_matrix() && v.ty.rows > 1 {
            let at = cells(f, &v.ty).ok_or_else(|| format!("no field {f}"))?;
            if let [(r, c)] = at[..] {
                return Ok(Val { s: format!("{}[{r}][{c}]", v.s), ty: Ty::vec(Base::Float, 1), number: None, ..v });
            }
            let v = self.keep(v);
            let parts: Vec<_> = at.iter().map(|(r, c)| format!("{}[{r}][{c}]", v.s)).collect();
            return Ok(Self::val(format!("vec{}<f32>({})", parts.len(), parts.join(", ")), Ty::vec(Base::Float, parts.len() as u8)));
        }
        let n = v.ty.size();
        let at = swizzle(f).filter(|s| s.iter().all(|i| *i < n)).ok_or_else(|| format!("no component {f}"))?;
        let ty = Ty::vec(v.ty.base(), at.len() as u8);
        if n == 1 {
            return if at.len() == 1 { Ok(v) } else { self.cast(v, &ty) };
        }
        let s: String = at.iter().map(|i| COMP[*i as usize]).collect();
        Ok(Val { s: format!("{}.{s}", v.s), ty, place: v.place && at.len() == 1, simple: v.simple, number: None })
    }

    /// Write `v` to the place `target` names.
    fn store(&mut self, target: &Expr, v: Val) -> Res<()> {
        if let Ex::Field(a, f) = &target.e {
            let base = self.expr(a)?;
            if base.ty.is_num() && base.ty.size() > 1 && f.len() > 1 {
                let places: Vec<String> = if base.ty.is_matrix() && base.ty.rows > 1 {
                    cells(f, &base.ty).ok_or_else(|| format!("no field {f}"))?.iter().map(|(r, c)| format!("[{r}][{c}]")).collect()
                } else {
                    swizzle(f).filter(|s| s.iter().all(|i| *i < base.ty.size())).ok_or_else(|| format!("no component {f}"))?.iter().map(|i| format!(".{}", COMP[*i as usize])).collect()
                };
                let v = self.cast(v, &Ty::vec(base.ty.base(), places.len() as u8))?;
                let v = self.copy(v);
                // A swizzle of a swizzle has no place of its own.
                if !base.place {
                    let mut whole = self.copy_var(base)?;
                    whole.place = true;
                    for (i, p) in places.iter().enumerate() {
                        let from = if places.len() == 1 { v.s.clone() } else { format!("{}.{}", v.s, COMP[i]) };
                        self.line(format!("{}{p} = {from};", whole.s));
                    }
                    return self.store(a, whole);
                }
                for (i, p) in places.iter().enumerate() {
                    let from = if places.len() == 1 { v.s.clone() } else { format!("{}.{}", v.s, COMP[i]) };
                    self.line(format!("{}{p} = {from};", base.s));
                }
                return Ok(());
            }
            if base.ty.is_num() && !base.place && base.ty.size() > 1 {
                let whole = self.copy_var(base.clone())?;
                let at = swizzle(f).ok_or_else(|| format!("no component {f}"))?;
                let v = self.cast(v, &Ty::vec(base.ty.base(), 1))?;
                self.line(format!("{}.{} = {};", whole.s, COMP[at[0] as usize], v.s));
                return self.store(a, whole);
            }
        }
        let place = self.expr(target)?;
        if !place.place {
            return Self::fail(target, "that can't be written to");
        }
        let v = self.cast(v, &place.ty)?;
        self.line(format!("{} = {};", place.s, v.s));
        Ok(())
    }

    /// Do an assignment, and say where it went.
    fn set(&mut self, e: &Expr) -> Res<Expr> {
        let Ex::Set(op, a, b) = &e.e else { unreachable!() };
        let v = if op.is_empty() {
            let ty = if matches!(b.e, Ex::List(_)) { Some(self.expr(a)?.ty) } else { None };
            match ty {
                Some(t) => self.initial(b, &t)?,
                None => self.expr(b)?,
            }
        } else {
            let right = self.expr(b)?;
            let left = self.expr(a)?;
            self.binary(op, left, right)?
        };
        self.store(a, v)?;
        Ok((**a).clone())
    }

    /// Run an expression for what it does, not for its value.
    fn effect(&mut self, e: &Expr) -> Res<()> {
        match &e.e {
            Ex::Set(..) => self.set(e).map(|_| ()).map_err(|m| if m.contains("): ") { m } else { format!("{}({}): {m}", e.file, e.line) }),
            Ex::Step(op, _, a) => {
                let v = self.expr(a)?;
                let one = self.constant(Ty::vec(Base::Int, 1), &[1.0]);
                let new = self.binary(&op[..1], v, one)?;
                self.store(a, new)
            }
            Ex::Comma(a, b) => {
                self.effect(a)?;
                self.effect(b)
            }
            _ => self.expr(e).map(|_| ()),
        }
    }

    fn call(&mut self, e: &Expr, path: &str, args: &[Expr]) -> Res<Val> {
        let handles: Vec<Option<usize>> = args.iter().map(|a| self.handle(a)).collect();
        // Functions of the effect come before the built-in ones.
        let tree = self.tree;
        let mut found: Vec<usize> = vec![];
        for c in candidates(path, &self.f.space) {
            found.extend(tree.funcs.get(&c).into_iter().flatten().filter(|i| tree.list[**i].params.len() == args.len()));
        }
        if found.is_empty() {
            return builtin::call(self, e, path, args, &handles);
        }
        let mut vals = vec![];
        for (a, h) in args.iter().zip(&handles) {
            vals.push(if h.is_some() { None } else { Some(self.expr(a)?) });
        }
        let mut best: Option<(u32, usize)> = None;
        for i in found {
            let f = &tree.list[i];
            let mut cost = Some(0);
            for ((p, v), h) in f.params.iter().zip(&vals).zip(&handles) {
                let c = match (v, h) {
                    (None, Some(h)) => {
                        let Global::Object { ty, .. } = &tree.all[*h].1 else { unreachable!() };
                        (ty.kind == p.ty.kind).then_some(0)
                    }
                    (Some(v), None) if !p.ty.is_handle() => self.distance(&v.ty, &self.full_type(p, &f.space)?),
                    _ => None,
                };
                cost = cost.zip(c).map(|(a, b)| a + b);
            }
            if let Some(c) = cost && best.is_none_or(|b| c < b.0) {
                best = Some((c, i));
            }
        }
        let Some((_, i)) = best else { return Self::fail(e, format!("{path} doesn't take these values")) };
        let given: Vec<usize> = handles.iter().flatten().copied().collect();
        let name = self.instance(i, given)?;
        let f = &tree.list[i];
        let (mut parts, mut back) = (vec![], vec![]);
        for ((p, v), a) in f.params.iter().zip(vals).zip(args) {
            let Some(v) = v else { continue };
            let ty = self.full_type(p, &f.space)?;
            if p.out {
                let n = self.fresh("out");
                let t = self.type_in(&ty, &f.space)?;
                match p.inp {
                    true => {
                        let v = self.cast(v, &ty)?;
                        self.line(format!("var {n}: {t} = {};", v.s));
                    }
                    false => self.line(format!("var {n}: {t};")),
                }
                parts.push(format!("&{n}"));
                back.push((a, Val { simple: true, ..Self::val(n, ty) }));
            } else {
                parts.push(self.cast(v, &ty)?.s);
            }
        }
        let ret = Ty { ..f.ret.clone() };
        let call = format!("{name}({})", parts.join(", "));
        let out = if ret.is_void() {
            self.line(format!("{call};"));
            Self::val("", ret)
        } else {
            let n = self.fresh("r");
            self.line(format!("let {n} = {call};"));
            Val { simple: true, ..Self::val(n, self.absolute(ret, &f.space)) }
        };
        for (a, v) in back {
            self.store(a, v)?;
        }
        Ok(out)
    }

    /// A struct's name as it's known everywhere.
    fn absolute(&self, mut t: Ty, space: &Space) -> Ty {
        if let Kind::Struct(p) = &t.kind && let Some(i) = self.tree.global(p, space) {
            t.kind = Kind::Struct(format!("::{}", self.tree.all[i].0).into());
        }
        t
    }

    fn type_in(&mut self, t: &Ty, space: &Space) -> Res<String> {
        let t = self.absolute(t.clone(), space);
        self.type_name(&t)
    }

    /// How far a value is from what a parameter wants.
    fn distance(&self, from: &Ty, to: &Ty) -> Option<u32> {
        if from == to {
            return Some(0);
        }
        if from.array != to.array {
            return None;
        }
        match (&from.kind, &to.kind) {
            (Kind::Num(a), Kind::Num(b)) if *a != Base::Void && *b != Base::Void => {
                let base = match (a, b) {
                    _ if a == b => 0,
                    (_, Base::Float) => 1,
                    (Base::Float, _) => 3,
                    _ => 2,
                };
                let shape = if (from.rows, from.cols) == (to.rows, to.cols) {
                    0
                } else if from.is_scalar() {
                    8
                } else if from.is_matrix() == to.is_matrix() && from.rows >= to.rows && from.cols >= to.cols {
                    16
                } else if from.size() == to.size() {
                    20
                } else {
                    return None;
                };
                Some(base + shape)
            }
            (Kind::Struct(a), Kind::Struct(b)) => (a.rsplit("::").next() == b.rsplit("::").next()).then_some(0),
            _ => None,
        }
    }

    /// A function made for these textures and samplers.
    fn instance(&mut self, i: usize, given: Vec<usize>) -> Res<String> {
        if let Some(n) = self.made.get(&(i, given.clone())) {
            return Ok(n.clone());
        }
        let tree = self.tree;
        let f = &tree.list[i];
        let plain: String = f.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let name = format!("f{}_{plain}", self.made.len());
        self.made.insert((i, given.clone()), name.clone());
        let ret = self.absolute(f.ret.clone(), &f.space);
        let outer = std::mem::replace(&mut self.f, Fun { space: f.space.clone(), scopes: vec![HashMap::new()], ret: Some(ret.clone()), ..Default::default() });
        let mut given = given.into_iter();
        let mut params = vec![];
        for p in &f.params {
            if p.ty.is_handle() {
                let h = given.next().ok_or("missing texture")?;
                self.f.scopes[0].insert(p.name.clone(), Local::Handle(h));
                continue;
            }
            let ty = self.absolute(self.full_type(p, &f.space)?, &f.space);
            let t = self.type_name(&ty)?;
            let n = self.fresh(&p.name);
            if p.out {
                params.push(format!("{n}: ptr<function, {t}>"));
                self.f.scopes[0].insert(p.name.clone(), Local::Var(format!("(*{n})"), ty));
            } else {
                params.push(format!("{n}_in: {t}"));
                self.line(format!("var {n} = {n}_in;"));
                self.f.scopes[0].insert(p.name.clone(), Local::Var(n, ty));
            }
        }
        let ends = self.block(&f.body)?;
        let arrow = if ret.is_void() {
            String::new()
        } else {
            let t = self.type_name(&ret)?;
            if !ends {
                self.line(format!("return {t}();"));
            }
            format!(" -> {t}")
        };
        let made = std::mem::replace(&mut self.f, outer);
        self.done.push(format!("fn {name}({}){arrow} {{\n{}}}\n", params.join(", "), made.out));
        Ok(name)
    }

    /// True if nothing after it can run.
    fn block(&mut self, list: &[St]) -> Res<bool> {
        self.f.scopes.push(HashMap::new());
        let mut ends = false;
        for s in list {
            ends = self.statement(s)?;
            if ends {
                break;
            }
        }
        self.f.scopes.pop();
        Ok(ends)
    }

    fn body(&mut self, s: &St) -> Res<()> {
        self.block(std::slice::from_ref(s)).map(|_| ())
    }

    fn truth(&mut self, e: &Expr) -> Res<String> {
        let v = self.expr(e)?;
        Ok(self.cast(v, &Ty::vec(Base::Bool, 1)).or_else(|m| Self::fail(e, m))?.s)
    }

    fn statement(&mut self, s: &St) -> Res<bool> {
        match s {
            St::Vars(vars) => {
                for v in vars {
                    let space = self.f.space.clone();
                    // A size may be a constant from a line above.
                    let ty = match &v.sizes[..] {
                        [Some(Expr { e: Ex::Name(n), .. })] if self.f.known.contains_key(n) => Ty { array: Some(self.f.known[n]), ..v.ty.clone() },
                        _ => self.full_type(v, &space)?,
                    };
                    let ty = self.absolute(ty, &space);
                    if v.constant && ty.is_scalar() && let Some(n) = v.init.as_ref().and_then(|e| self.tree.int(e, &space)) {
                        self.f.known.insert(v.name.clone(), n.max(1) as u32);
                    }
                    let t = self.type_name(&ty)?;
                    let init = match &v.init {
                        Some(i) => Some(self.initial(i, &ty)?.s),
                        None => None,
                    };
                    let n = self.fresh(&v.name);
                    match init {
                        Some(i) => self.line(format!("var {n}: {t} = {i};")),
                        // Named again each time round a loop, it starts empty.
                        None => self.line(format!("var {n}: {t} = {t}();")),
                    }
                    self.f.scopes.last_mut().unwrap().insert(v.name.clone(), Local::Var(n, ty));
                }
            }
            St::Do(e) => self.effect(e)?,
            St::If(c, yes, no) => {
                let c = self.truth(c)?;
                self.line(format!("if {c} {{"));
                self.body(yes)?;
                if let Some(no) = no {
                    self.line("} else {");
                    self.body(no)?;
                }
                self.line("}");
            }
            St::For(first, c, step, b) => {
                self.f.scopes.push(HashMap::new());
                self.line("{");
                if let Some(f) = first {
                    self.statement(f)?;
                }
                self.line("loop {");
                if let Some(c) = c {
                    let c = self.truth(c)?;
                    self.line(format!("if !({c}) {{ break; }}"));
                }
                self.line("{");
                self.body(b)?;
                self.line("}");
                if let Some(s) = step {
                    self.line("continuing {");
                    self.effect(s)?;
                    self.line("}");
                }
                self.line("}\n}");
                self.f.scopes.pop();
            }
            St::While(c, b) => {
                self.line("loop {");
                let c = self.truth(c)?;
                self.line(format!("if !({c}) {{ break; }}\n{{"));
                self.body(b)?;
                self.line("}\n}");
            }
            St::DoWhile(b, c) => {
                self.line("loop {\n{");
                self.body(b)?;
                self.line("}\ncontinuing {");
                let c = self.truth(c)?;
                self.line(format!("break if !({c});\n}}\n}}"));
            }
            St::Switch(v, cases) => {
                let v = self.expr(v)?;
                let v = self.cast(v, &Ty::vec(Base::Int, 1))?;
                self.line(format!("switch {} {{", v.s));
                let mut other = false;
                for (n, (labels, body)) in cases.iter().enumerate() {
                    let mut names = vec![];
                    for l in labels {
                        names.push(match l {
                            None => {
                                other = true;
                                "default".into()
                            }
                            Some(l) => match self.tree.int(l, &self.f.space) {
                                Some(v) => lit(Base::Int, v as f64),
                                None => return Self::fail(l, "a case has to be a fixed number"),
                            },
                        });
                    }
                    self.line(format!("case {}: {{", names.join(", ")));
                    let ends = self.block(body)?;
                    let block_ends = |b: &[St]| matches!(b.last(), Some(St::Block(v)) if matches!(v.last(), Some(St::Break | St::Return(..) | St::Discard | St::Continue)));
                    if !ends && !block_ends(body) && n + 1 < cases.len() && !body.is_empty() {
                        return Err("a case that runs into the next isn't supported".into());
                    }
                    self.line("}");
                }
                if !other {
                    self.line("default: {}");
                }
                self.line("}");
            }
            St::Return(v, _) => {
                let ret = self.f.ret.clone().ok_or("return outside a function")?;
                match v {
                    Some(v) if !ret.is_void() => {
                        let v = self.initial(v, &ret)?;
                        self.line(format!("return {};", v.s));
                    }
                    Some(v) => {
                        self.effect(v)?;
                        self.line("return;");
                    }
                    None => self.line("return;"),
                }
                return Ok(true);
            }
            St::Break => {
                self.line("break;");
                return Ok(true);
            }
            St::Continue => {
                self.line("continue;");
                return Ok(true);
            }
            St::Discard => {
                if self.stage == Stage::Pixel {
                    self.discards = true;
                    self.line("discard;");
                    return Ok(true);
                }
            }
            St::Block(b) => {
                self.line("{");
                let ends = self.block(b)?;
                self.line("}");
                // What follows is dead, but still has to be there: leave the
                // block's own ending to say so.
                let _ = ends;
            }
        }
        Ok(false)
    }

    /// The module for one entry point, called `main`.
    pub fn entry(mut self, path: &str, space: &Space, threads: [u32; 3], passed: &mut Vec<Varying>) -> Res<Entry> {
        let tree = self.tree;
        let i = candidates(path, space).iter().find_map(|c| tree.funcs.get(c)).and_then(|v| v.first().copied()).ok_or_else(|| format!("{path} isn't defined"))?;
        let f = &tree.list[i];
        self.f = Fun { space: f.space.clone(), scopes: vec![HashMap::new()], ..Default::default() };
        let name = self.instance(i, vec![])?;
        // Each value that comes in or goes out, with what it's for.
        let (mut ins, mut outs, mut args) = (vec![], vec![], vec![]);
        for (n, p) in f.params.iter().enumerate() {
            let ty = self.absolute(self.full_type(p, &f.space)?, &f.space);
            let t = self.type_name(&ty)?;
            self.line(format!("var a{n}: {t};"));
            let leaves = self.leaves(&format!("a{n}"), &ty, p.semantic.as_deref())?;
            if p.out {
                outs.extend(leaves.clone());
            }
            if !p.out || p.inp {
                ins.extend(leaves);
            }
            args.push(format!("{}a{n}", if p.out { "&" } else { "" }));
        }
        let start = std::mem::take(&mut self.f.out);
        let ret = self.absolute(f.ret.clone(), &f.space);
        let call = format!("{name}({})", args.join(", "));
        if ret.is_void() {
            self.line(format!("{call};"));
        } else {
            self.line(format!("var ret = {call};"));
            outs.extend(self.leaves("ret", &ret, f.semantic.as_deref())?);
        }
        let run = std::mem::take(&mut self.f.out);

        let (mut params, mut fields) = (vec![], vec![]);
        let mut targets = 0u32;
        let known = |s: &str| match s {
            "SV_VERTEXID" | "VERTEXID" => Some(("vertex_index", Ty::vec(Base::Uint, 1))),
            "SV_INSTANCEID" => Some(("instance_index", Ty::vec(Base::Uint, 1))),
            "SV_POSITION" | "POSITION0" | "POSITION" | "VPOS" => Some(("position", Ty::vec(Base::Float, 4))),
            "SV_ISFRONTFACE" => Some(("front_facing", Ty::vec(Base::Bool, 1))),
            "SV_DISPATCHTHREADID" => Some(("global_invocation_id", Ty::vec(Base::Uint, 3))),
            "SV_GROUPID" => Some(("workgroup_id", Ty::vec(Base::Uint, 3))),
            "SV_GROUPTHREADID" => Some(("local_invocation_id", Ty::vec(Base::Uint, 3))),
            "SV_GROUPINDEX" => Some(("local_invocation_index", Ty::vec(Base::Uint, 1))),
            _ => None,
        };
        for (k, (place, ty, sem)) in ins.iter().enumerate() {
            let from = match known(sem) {
                Some((b, t)) => {
                    params.push(format!("@builtin({b}) i{k}: {}", self.shape(&t)));
                    Self::val(format!("i{k}"), t)
                }
                None => match passed.iter().position(|p| p.0 == *sem) {
                    Some(n) if self.stage == Stage::Pixel => {
                        let t = passed[n].1.clone();
                        let flat = if t.base() == Base::Float { "" } else { " @interpolate(flat)" };
                        params.push(format!("@location({n}){flat} i{k}: {}", self.shape(&t)));
                        Self::val(format!("i{k}"), t)
                    }
                    _ => continue,
                },
            };
            let v = self.cast(from, ty)?;
            self.line(format!("{place} = {};", v.s));
        }
        let load = std::mem::take(&mut self.f.out);
        for (place, ty, sem) in &outs {
            let v = Val { simple: true, ..Self::val(place.clone(), ty.clone()) };
            match self.stage {
                Stage::Vertex if matches!(&**sem, "SV_POSITION" | "POSITION" | "POSITION0") => {
                    let v = self.cast(v, &Ty::vec(Base::Float, 4))?;
                    fields.push("@builtin(position) position: vec4<f32>".to_string());
                    self.line(format!("o.position = {};", v.s));
                }
                Stage::Vertex => {
                    let n = passed.len();
                    // Bools can't be passed on.
                    let t = if ty.base() == Base::Bool { Ty { kind: Kind::Num(Base::Uint), ..ty.clone() } } else { ty.clone() };
                    let v = self.cast(v, &t)?;
                    let flat = if t.base() == Base::Float { "" } else { " @interpolate(flat)" };
                    fields.push(format!("@location({n}){flat} l{n}: {}", self.shape(&t)));
                    self.line(format!("o.l{n} = {};", v.s));
                    passed.push((sem.clone(), t));
                }
                Stage::Pixel => {
                    let Some(n) = sem.strip_prefix("SV_TARGET").or_else(|| sem.strip_prefix("COLOR")) else { continue };
                    let n: u32 = if n.is_empty() { 0 } else { n.parse().map_err(|_| format!("unknown output {sem}"))? };
                    let size = ty.size();
                    let b = ty.base();
                    let mut parts = vec![v.s.clone()];
                    parts.extend((size..4).map(|i| lit(b, f64::from(i == 3))));
                    targets |= 1 << n;
                    fields.push(format!("@location({n}) t{n}: vec4<{}>", scalar(b)));
                    self.line(format!("o.t{n} = {};", if size == 4 { v.s } else { format!("vec4<{}>({})", scalar(b), parts.join(", ")) }));
                }
                Stage::Compute => {}
            }
        }
        let save = std::mem::take(&mut self.f.out);
        if self.stage == Stage::Vertex && !fields.iter().any(|f| f.contains("builtin(position)")) {
            return Err(format!("{path} gives no position"));
        }

        let mut s = String::from("struct Uniforms { d: array<vec4<u32>, SLOTS> }\n@group(0) @binding(0) var<uniform> U: Uniforms;\n");
        for i in self.reads.clone() {
            s += &self.binding(i)?;
        }
        for (n, _) in self.shared.samplers.iter().enumerate() {
            writeln!(s, "@group(2) @binding({n}) var s{n}: sampler;").unwrap();
        }
        self.structs.values().for_each(|t| s += t);
        self.globals.values().for_each(|g| writeln!(s, "{}", g.0).unwrap());
        self.helpers.values().for_each(|h| s += h);
        self.done.iter().for_each(|d| s += d);
        s += "fn before() {\n";
        self.globals.values().for_each(|g| s += &g.1);
        s += "}\n";
        let all = params.join(", ");
        let (head, tail) = match self.stage {
            Stage::Compute => (format!("@compute @workgroup_size({}, {}, {})\nfn main({all}) {{\n", threads[0], threads[1], threads[2]), String::new()),
            _ if fields.is_empty() => (format!("@fragment\nfn main({all}) {{\n"), String::new()),
            st => {
                writeln!(s, "struct Out {{ {} }}", fields.join(", ")).unwrap();
                (format!("@{}\nfn main({all}) -> Out {{\nvar o: Out;\n", if st == Stage::Vertex { "vertex" } else { "fragment" }), "return o;\n".into())
            }
        };
        s = s + &head + "before();\n" + &start + &load + &run + &save + &tail + "}\n";
        Ok(Entry { source: s, reads: self.reads, discards: self.discards, targets })
    }

    fn leaves(&mut self, place: &str, ty: &Ty, sem: Option<&str>) -> Res<Vec<(String, Ty, String)>> {
        if let (Kind::Struct(p), None) = (&ty.kind, ty.array) {
            let i = self.structure(p)?.0;
            let Global::Struct { fields, space } = &self.tree.all[i].1 else { unreachable!() };
            let mut v = vec![];
            for f in fields {
                let t = self.absolute(self.full_type(f, space)?, space);
                v.extend(self.leaves(&format!("{place}.m_{}", f.name), &t, f.semantic.as_deref())?);
            }
            return Ok(v);
        }
        let Some(sem) = sem else { return Ok(vec![]) };
        // TEXCOORD and TEXCOORD0 are the same, and rows of an array follow on.
        let digits = sem.len() - sem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (word, n) = sem.split_at(sem.len() - digits);
        let n: u32 = n.parse().unwrap_or(0);
        let named = |n: u32| if word.starts_with("SV_") && n == 0 || matches!(word, "VPOS" | "POSITION" | "VERTEXID") { word.to_string() } else { format!("{word}{n}") };
        if let Some(count) = ty.array {
            let one = Ty { array: None, ..ty.clone() };
            return Ok((0..count).map(|k| (format!("{place}[{k}]"), one.clone(), named(n + k))).collect());
        }
        // So do rows of a matrix.
        if ty.is_matrix() && ty.rows > 1 {
            return Ok((0..ty.rows as u32).map(|k| (format!("{place}[{k}]"), Ty::vec(Base::Float, ty.cols), named(n + k))).collect());
        }
        Ok(vec![(place.into(), ty.clone(), named(n))])
    }

    fn binding(&self, i: usize) -> Res<String> {
        let Global::Object { ty, .. } = &self.tree.all[i].1 else { unreachable!() };
        let mut s = String::new();
        match ty.kind {
            Kind::Storage(d) => {
                let n = self.shared.storages.iter().position(|x| *x == i).unwrap();
                let (_, format) = self.storage_format(i)?;
                writeln!(s, "@group(3) @binding({n}) var st{n}: texture_storage_{}d<{format}, write>;", d.max(2)).unwrap();
            }
            _ => {
                for (n, (t, _)) in self.shared.images.iter().enumerate().filter(|(_, x)| x.0 == i) {
                    let Global::Object { ty, .. } = &self.tree.all[*t].1 else { unreachable!() };
                    let d = if ty.kind == Kind::Texture(3) { 3 } else { 2 };
                    writeln!(s, "@group(1) @binding({n}) var t{n}: texture_{d}d<{}>;", scalar(self.texel(*t))).unwrap();
                }
            }
        }
        Ok(s)
    }

    pub(super) fn prop(&self, i: usize, name: &str) -> Option<&'a Expr> {
        let Global::Object { props, .. } = &self.tree.all[i].1 else { return None };
        props.iter().rev().find(|p| p.0.eq_ignore_ascii_case(name)).map(|p| &p.1)
    }

    /// The texture a sampler or storage stands for.
    fn texture_of(&self, i: usize) -> Res<usize> {
        let Global::Object { ty, space, .. } = &self.tree.all[i].1 else { return Err("not a texture".into()) };
        if matches!(ty.kind, Kind::Texture(_)) {
            return Ok(i);
        }
        let Some(Expr { e: Ex::Name(n), .. }) = self.prop(i, "Texture") else { return Err(format!("{} has no texture", self.tree.all[i].0)) };
        self.tree.global(n, space).ok_or_else(|| format!("{n} isn't defined"))
    }

    fn texel(&self, texture: usize) -> Base {
        match self.prop(texture, "Format") {
            Some(Expr { e: Ex::Name(n), .. }) if n.ends_with('I') => Base::Int,
            Some(Expr { e: Ex::Name(n), .. }) if n.ends_with('U') => Base::Uint,
            _ => Base::Float,
        }
    }

    fn storage_format(&self, i: usize) -> Res<(Base, &'static str)> {
        let t = self.texture_of(i)?;
        let f = match self.prop(t, "Format") {
            Some(Expr { e: Ex::Name(n), .. }) => n.to_ascii_uppercase(),
            _ => "RGBA8".into(),
        };
        let b = self.texel(t);
        Ok((
            b,
            match &*f {
                "R8" => "r8unorm",
                "R16F" => "r16float",
                "R32F" => "r32float",
                "R32I" => "r32sint",
                "R32U" => "r32uint",
                "RG8" => "rg8unorm",
                "RG16F" => "rg16float",
                "RG32F" => "rg32float",
                "RGBA16F" => "rgba16float",
                "RGBA32F" => "rgba32float",
                "RGBA8" => "rgba8unorm",
                "RGB10A2" => "rgb10a2unorm",
                f => return Err(format!("{f} can't be written by a compute shader here")),
            },
        ))
    }

    fn use_handle(&mut self, i: usize) {
        if !self.reads.contains(&i) {
            self.reads.push(i);
        }
    }
}

/// What came out for one entry point.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Has `SLOTS` where the uniform buffer's size goes, known at the end.
    pub source: String,
    /// The global textures and storages it touches.
    pub reads: Vec<usize>,
    pub discards: bool,
    pub targets: u32,
}

/// `_m01_m11`, `_12`: rows and columns.
fn cells(f: &str, t: &Ty) -> Option<Vec<(u8, u8)>> {
    f.strip_prefix('_')?
        .split('_')
        .map(|p| {
            let (p, from) = p.strip_prefix('m').map_or((p, 1), |p| (p, 0));
            let [r, c] = p.as_bytes() else { return None };
            let (r, c) = (r.checked_sub(b'0' + from)?, c.checked_sub(b'0' + from)?);
            (r < t.rows && c < t.cols).then_some((r, c))
        })
        .collect()
}


//! `.fx` source as a tree.

use super::pre::{Res, T, Tok};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Base {
    Void,
    Bool,
    Int,
    Uint,
    Float,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Num(Base),
    Struct(Rc<str>),
    /// Both with their number of dimensions.
    Texture(u8),
    Sampler(u8),
    Storage(u8),
    String,
}

/// `rows` by `cols`: a scalar is 1x1, a float3 is 3x1.
#[derive(Clone, Debug, PartialEq)]
pub struct Ty {
    pub kind: Kind,
    pub rows: u8,
    pub cols: u8,
    pub array: Option<u32>,
}

impl Ty {
    pub fn num(base: Base, rows: u8, cols: u8) -> Self {
        Self { kind: Kind::Num(base), rows, cols, array: None }
    }
    pub fn vec(base: Base, n: u8) -> Self {
        Self::num(base, n, 1)
    }
    pub fn base(&self) -> Base {
        match self.kind {
            Kind::Num(b) => b,
            _ => Base::Void,
        }
    }
    pub fn is_num(&self) -> bool {
        self.array.is_none() && matches!(self.kind, Kind::Num(b) if b != Base::Void)
    }
    pub fn is_void(&self) -> bool {
        self.kind == Kind::Num(Base::Void)
    }
    pub fn is_scalar(&self) -> bool {
        self.is_num() && self.rows == 1 && self.cols == 1
    }
    pub fn is_matrix(&self) -> bool {
        self.is_num() && self.cols > 1
    }
    pub fn is_handle(&self) -> bool {
        matches!(self.kind, Kind::Texture(_) | Kind::Sampler(_) | Kind::Storage(_))
    }
    pub fn size(&self) -> u8 {
        self.rows * self.cols
    }
}

#[derive(Clone, Debug)]
pub enum Ex {
    Int(i64, bool),
    Float(f64),
    Bool(bool),
    Str(Rc<str>),
    Name(Rc<str>),
    Call(Rc<str>, Vec<Expr>),
    Make(Ty, Vec<Expr>),
    Cast(Ty, Box<Expr>),
    Un(&'static str, Box<Expr>),
    /// `++` or `--`, and whether it's written before.
    Step(&'static str, bool, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    /// The operator is empty for a plain `=`.
    Set(&'static str, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Field(Box<Expr>, Rc<str>),
    Index(Box<Expr>, Box<Expr>),
    List(Vec<Expr>),
    Comma(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub e: Ex,
    pub line: u32,
    pub file: Rc<str>,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: Rc<str>,
    pub ty: Ty,
    /// Sizes as written; none in the brackets is an empty list.
    pub sizes: Vec<Option<Expr>>,
    pub init: Option<Expr>,
    pub semantic: Option<Rc<str>>,
    pub out: bool,
    pub inp: bool,
    pub flat: bool,
    pub constant: bool,
}

#[derive(Clone, Debug)]
pub enum St {
    Vars(Vec<Var>),
    Do(Expr),
    If(Expr, Box<St>, Option<Box<St>>),
    For(Option<Box<St>>, Option<Expr>, Option<Expr>, Box<St>),
    While(Expr, Box<St>),
    DoWhile(Box<St>, Expr),
    /// Labels (none is default) and what they run.
    Switch(Expr, Vec<(Vec<Option<Expr>>, Vec<St>)>),
    Return(Option<Expr>, u32),
    Break,
    Continue,
    Discard,
    Block(Vec<St>),
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: Rc<str>,
    pub space: Space,
    pub ret: Ty,
    pub semantic: Option<Rc<str>>,
    pub params: Vec<Var>,
    pub body: Rc<Vec<St>>,
    pub threads: Option<Vec<Expr>>,
}

/// Where a thing is written: its namespace, and those in use there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    /// Ends in `::`, or is empty.
    pub path: Rc<str>,
    pub using: Vec<Rc<str>>,
}

pub type Notes = Vec<(Rc<str>, Expr)>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Store {
    Uniform,
    Static,
    Shared,
}

#[derive(Clone, Debug)]
pub enum Global {
    Var { var: Var, space: Space, store: Store, notes: Notes },
    /// A texture, sampler or storage with its properties.
    Object { ty: Ty, props: Notes, notes: Notes, semantic: Option<Rc<str>>, space: Space },
    Struct { fields: Vec<Var>, space: Space },
}

#[derive(Debug)]
pub struct PassDef {
    pub name: Rc<str>,
    pub states: Notes,
}

#[derive(Debug)]
pub struct TechDef {
    pub name: Rc<str>,
    pub notes: Notes,
    pub passes: Vec<PassDef>,
    pub space: Space,
}

#[derive(Default, Debug)]
pub struct Tree {
    pub globals: HashMap<Rc<str>, usize>,
    pub all: Vec<(Rc<str>, Global)>,
    pub funcs: HashMap<Rc<str>, Vec<usize>>,
    pub list: Vec<Func>,
    pub techs: Vec<TechDef>,
}

struct Parser {
    t: Vec<Tok>,
    at: usize,
    tree: Tree,
    space: Space,
    structs: HashSet<Rc<str>>,
    typedefs: HashMap<Rc<str>, Ty>,
    anonymous: u32,
}

#[derive(Default, Clone, Copy)]
struct Marks {
    uniform: bool,
    fixed: bool,
    constant: bool,
    shared: bool,
    out: bool,
    inp: bool,
    flat: bool,
}

pub fn parse(mut t: Vec<Tok>) -> Res<Tree> {
    let Some(last) = t.last().cloned() else { return Ok(Tree::default()) };
    // Joining with nothing leaves empty names.
    t.retain(|t| !matches!(&t.t, T::Id(i) if i.is_empty()));
    t.push(Tok { t: T::End, ..last });
    let mut p = Parser { t, at: 0, tree: Tree::default(), space: Space::default(), structs: HashSet::new(), typedefs: HashMap::new(), anonymous: 0 };
    while p.peek() != &T::End {
        p.top()?;
    }
    Ok(p.tree)
}

const TEXTURES: [(&str, Kind); 15] = [
    ("texture", Kind::Texture(2)),
    ("texture1D", Kind::Texture(1)),
    ("texture2D", Kind::Texture(2)),
    ("texture3D", Kind::Texture(3)),
    ("sampler", Kind::Sampler(2)),
    ("sampler1D", Kind::Sampler(1)),
    ("sampler2D", Kind::Sampler(2)),
    ("sampler3D", Kind::Sampler(3)),
    ("storage", Kind::Storage(2)),
    ("storage1D", Kind::Storage(1)),
    ("storage2D", Kind::Storage(2)),
    ("storage3D", Kind::Storage(3)),
    ("string", Kind::String),
    ("Texture2D", Kind::Texture(2)),
    ("RWTexture2D", Kind::Storage(2)),
];

fn builtin(name: &str) -> Option<Ty> {
    if let Some((_, k)) = TEXTURES.iter().find(|(n, _)| *n == name) {
        return Some(Ty { kind: k.clone(), rows: 1, cols: 1, array: None });
    }
    let (base, rest) = [
        ("void", Base::Void),
        ("bool", Base::Bool),
        ("int", Base::Int),
        ("uint", Base::Uint),
        ("dword", Base::Uint),
        ("float", Base::Float),
        ("half", Base::Float),
        ("double", Base::Float),
        ("min16float", Base::Float),
        ("min10float", Base::Float),
        ("min16int", Base::Int),
        ("min12int", Base::Int),
        ("min16uint", Base::Uint),
    ]
    .into_iter()
    .find_map(|(n, b)| name.strip_prefix(n).filter(|r| r.is_empty() || r.starts_with(|c: char| c.is_ascii_digit())).map(|r| (b, r)))?;
    let digit = |b: u8| (b'1'..=b'4').contains(&b).then_some(b - b'0');
    match rest.as_bytes() {
        [] => Some(Ty::num(base, 1, 1)),
        [n] => Some(Ty::vec(base, digit(*n)?)),
        [r, b'x', c] => Some(Ty::num(base, digit(*r)?, digit(*c)?)),
        _ => None,
    }
}

impl Parser {
    fn peek(&self) -> &T {
        &self.t[self.at].t
    }
    fn ahead(&self, n: usize) -> &T {
        self.t.get(self.at + n).map_or(&T::End, |t| &t.t)
    }
    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), T::P(x) if *x == p)
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), T::Id(x) if **x == *w)
    }
    fn eat(&mut self, p: &str) -> bool {
        let y = self.is(p);
        self.at += usize::from(y);
        y
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let y = self.is_word(w);
        self.at += usize::from(y);
        y
    }
    fn fail<X>(&self, m: impl std::fmt::Display) -> Res<X> {
        Err(format!("{}: {m}", self.t[self.at].at()))
    }
    fn need(&mut self, p: &str) -> Res<()> {
        if self.eat(p) { Ok(()) } else { self.fail(format!("expected {p} but found {:?}", self.peek())) }
    }
    fn name(&mut self) -> Res<Rc<str>> {
        match self.peek().clone() {
            T::Id(i) => {
                self.at += 1;
                Ok(i)
            }
            o => self.fail(format!("expected a name but found {o:?}")),
        }
    }
    /// `A::B::c`, as written.
    fn path(&mut self) -> Res<Rc<str>> {
        let mut s = String::new();
        if self.eat("::") {
            s += "::";
        }
        s += &self.name()?;
        while self.is("::") {
            self.at += 1;
            s += "::";
            s += &self.name()?;
        }
        Ok(s.into())
    }
    fn expr_at(&self, e: Ex) -> Expr {
        let t = &self.t[self.at.saturating_sub(1)];
        Expr { e, line: t.line, file: t.file.clone() }
    }

    fn top(&mut self) -> Res<()> {
        if self.eat(";") {
            return Ok(());
        }
        if self.eat_word("namespace") {
            let n = self.name()?;
            self.need("{")?;
            let before = self.space.clone();
            self.space.path = format!("{}{n}::", before.path).into();
            while !self.eat("}") {
                if self.peek() == &T::End {
                    return self.fail("namespace without }");
                }
                self.top()?;
            }
            self.space = before;
            return Ok(());
        }
        if self.eat_word("using") {
            if !self.eat_word("namespace") {
                return self.fail("only `using namespace` is known");
            }
            let n = self.path()?;
            self.space.using.push(format!("{}::", n.trim_start_matches("::")).into());
            return self.need(";");
        }
        if self.eat_word("typedef") {
            let ty = self.ty()?.ok_or_else(|| format!("{}: unknown type", self.t[self.at].at()))?;
            let n = self.name()?;
            self.typedefs.insert(n, ty);
            return self.need(";");
        }
        if self.is_word("technique") || self.is_word("technique10") || self.is_word("technique11") {
            return self.technique();
        }
        let mut threads = None;
        while self.is("[") {
            self.at += 1;
            let n = self.name()?;
            if self.eat("(") {
                let mut v = vec![];
                while !self.eat(")") {
                    v.push(self.assign()?);
                    self.eat(",");
                }
                if &*n == "numthreads" {
                    threads = Some(v);
                }
            }
            self.need("]")?;
        }
        let marks = self.marks();
        if self.is_word("struct") {
            let ty = self.structure()?;
            if self.eat(";") {
                return Ok(());
            }
            return self.globals(marks, ty, threads);
        }
        match self.ty()? {
            Some(ty) => self.globals(marks, ty, threads),
            None => self.fail(format!("unexpected {:?}", self.peek())),
        }
    }

    fn marks(&mut self) -> Marks {
        let mut m = Marks::default();
        while let T::Id(w) = self.peek() {
            match &**w {
                "uniform" => m.uniform = true,
                "static" => m.fixed = true,
                "const" => m.constant = true,
                "groupshared" => m.shared = true,
                "in" => m.inp = true,
                "out" => m.out = true,
                "inout" => (m.inp, m.out) = (true, true),
                "nointerpolation" => m.flat = true,
                "volatile" | "precise" | "extern" | "linear" | "noperspective" | "centroid" | "inline" | "row_major" | "column_major" | "snorm" | "unorm" | "sample" | "globallycoherent" => {}
                _ => break,
            }
            self.at += 1;
        }
        m
    }

    /// A type, if the next words are one.
    fn ty(&mut self) -> Res<Option<Ty>> {
        let T::Id(w) = self.peek().clone() else {
            if self.is("::") && matches!(self.ahead(1), T::Id(w) if self.structs.contains(w)) {
                self.at += 1;
                return self.ty();
            }
            return Ok(None);
        };
        if matches!(&*w, "vector" | "matrix") {
            self.at += 1;
            let (mut base, mut n) = (Base::Float, vec![]);
            if self.eat("<") {
                base = self.ty()?.map_or(Base::Float, |t| t.base());
                while self.eat(",") {
                    match self.peek() {
                        T::Int(v, _) => n.push(*v as u8),
                        _ => return self.fail("expected a size"),
                    }
                    self.at += 1;
                }
                self.need(">")?;
            }
            return Ok(Some(match (&*w, &n[..]) {
                ("vector", [a]) => Ty::vec(base, *a),
                ("vector", _) => Ty::vec(base, 4),
                (_, [a, b]) => Ty::num(base, *a, *b),
                _ => Ty::num(base, 4, 4),
            }));
        }
        if &*w == "unsigned" {
            self.at += 1;
            self.eat_word("int");
            return Ok(Some(Ty::num(Base::Uint, 1, 1)));
        }
        if let Some(t) = self.typedefs.get(&w).cloned() {
            self.at += 1;
            return Ok(Some(t));
        }
        if let Some(t) = builtin(&w) {
            self.at += 1;
            // texture2D<float4>
            if t.is_handle() && self.is("<") && matches!(self.ahead(1), T::Id(i) if builtin(i).is_some_and(|t| t.is_num())) && (self.ahead(2) == &T::P(">") || self.ahead(2) == &T::P(",")) {
                while !self.eat(">") {
                    self.at += 1;
                }
            }
            return Ok(Some(t));
        }
        // Struct names, maybe with their namespace.
        let mut n = 0;
        while self.ahead(n + 1) == &T::P("::") {
            n += 2;
        }
        if matches!(self.ahead(n), T::Id(last) if self.structs.contains(last)) && !matches!(self.ahead(n + 1), T::P("(" | "." | "=" | "[" | ";" | ",")) {
            let path = self.path()?;
            return Ok(Some(Ty { kind: Kind::Struct(path), rows: 1, cols: 1, array: None }));
        }
        Ok(None)
    }

    fn structure(&mut self) -> Res<Ty> {
        self.at += 1;
        let name: Rc<str> = if self.is("{") {
            self.anonymous += 1;
            format!("anonymous{}", self.anonymous).into()
        } else {
            self.name()?
        };
        self.structs.insert(name.clone());
        self.need("{")?;
        let mut fields = vec![];
        while !self.eat("}") {
            let m = self.marks();
            let Some(ty) = self.ty()? else { return self.fail("expected a type") };
            loop {
                fields.push(self.declarator(ty.clone(), m, false)?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(";")?;
        }
        let full = self.full(&name);
        self.add(full.clone(), Global::Struct { fields, space: self.space.clone() });
        Ok(Ty { kind: Kind::Struct(format!("::{full}").into()), rows: 1, cols: 1, array: None })
    }

    fn full(&self, name: &str) -> Rc<str> {
        format!("{}{name}", self.space.path).into()
    }

    fn add(&mut self, name: Rc<str>, g: Global) {
        self.tree.globals.insert(name.clone(), self.tree.all.len());
        self.tree.all.push((name, g));
    }

    /// The name, sizes, semantic and value of one variable.
    fn declarator(&mut self, ty: Ty, m: Marks, notes: bool) -> Res<Var> {
        let name = self.name()?;
        self.after_name(name, ty, m, notes).map(|v| v.0)
    }

    fn after_name(&mut self, name: Rc<str>, ty: Ty, m: Marks, notes: bool) -> Res<(Var, Notes)> {
        let mut v = Var { name, ty, sizes: vec![], init: None, semantic: None, out: m.out, inp: m.inp, flat: m.flat, constant: m.constant };
        while self.eat("[") {
            v.sizes.push(if self.is("]") { None } else { Some(self.expr()?) });
            self.need("]")?;
        }
        let mut n = vec![];
        if notes {
            n = self.notes()?;
        }
        if self.eat(":") {
            v.semantic = Some(self.name()?.to_ascii_uppercase().into());
            if notes && n.is_empty() {
                n = self.notes()?;
            }
        }
        if self.eat("=") {
            v.init = Some(self.initial()?);
        }
        Ok((v, n))
    }

    fn initial(&mut self) -> Res<Expr> {
        if !self.eat("{") {
            return self.assign();
        }
        let mut l = vec![];
        while !self.eat("}") {
            l.push(self.initial()?);
            if !self.eat(",") {
                self.need("}")?;
                break;
            }
        }
        Ok(self.expr_at(Ex::List(l)))
    }

    /// `< ui_type = "drag"; >`
    fn notes(&mut self) -> Res<Notes> {
        let mut n = vec![];
        if self.eat("<") {
            while !self.eat(">") {
                if matches!(self.ahead(1), T::Id(_)) {
                    self.ty()?;
                }
                let k = self.name()?;
                self.need("=")?;
                // Not the whole of an expression: `>` ends the list.
                let v = if self.is("{") { self.initial()? } else { self.binary(8)? };
                n.push((k, v));
                if !self.eat(";") && !self.is(">") {
                    return self.fail("expected ;");
                }
            }
        }
        Ok(n)
    }

    fn properties(&mut self) -> Res<Notes> {
        let mut n = vec![];
        self.need("{")?;
        while !self.eat("}") {
            let k = self.name()?;
            self.need("=")?;
            let v = self.expr()?;
            n.push((k, v));
            self.need(";")?;
        }
        Ok(n)
    }

    fn globals(&mut self, m: Marks, ty: Ty, threads: Option<Vec<Expr>>) -> Res<()> {
        loop {
            let name = self.name()?;
            if self.is("(") {
                return self.function(name, ty, threads);
            }
            let full = self.full(&name);
            if ty.is_handle() {
                let notes = self.notes()?;
                let semantic = if self.eat(":") { Some(self.name()?.to_ascii_uppercase().into()) } else { None };
                let notes = if notes.is_empty() { self.notes()? } else { notes };
                let props = if self.is("{") { self.properties()? } else { vec![] };
                self.add(full, Global::Object { ty: ty.clone(), props, notes, semantic, space: self.space.clone() });
            } else {
                let (var, notes) = self.after_name(name, ty.clone(), m, true)?;
                let store = if m.shared {
                    Store::Shared
                } else if m.fixed {
                    Store::Static
                } else {
                    Store::Uniform
                };
                self.add(full, Global::Var { var, space: self.space.clone(), store, notes });
            }
            if !self.eat(",") {
                // Some packs leave out the last one.
                if !self.eat(";") && !ty.is_handle() {
                    return self.fail(format!("expected ; but found {:?}", self.peek()));
                }
                return Ok(());
            }
        }
    }

    fn function(&mut self, name: Rc<str>, ret: Ty, threads: Option<Vec<Expr>>) -> Res<()> {
        self.need("(")?;
        let mut params = vec![];
        while !self.eat(")") {
            if self.is_word("void") && self.ahead(1) == &T::P(")") {
                self.at += 1;
                continue;
            }
            let m = self.marks();
            let Some(ty) = self.ty()? else { return self.fail(format!("expected a type but found {:?}", self.peek())) };
            let m2 = self.marks();
            let mut v = if self.is(",") || self.is(")") {
                Var { name: format!("unnamed{}", params.len()).into(), ty, sizes: vec![], init: None, semantic: None, out: false, inp: false, flat: false, constant: false }
            } else {
                self.declarator(ty, m, false)?
            };
            v.out |= m2.out;
            params.push(v);
            if !self.is(")") {
                self.need(",")?;
            }
        }
        let semantic = if self.eat(":") { Some(self.name()?.to_ascii_uppercase().into()) } else { None };
        if self.eat(";") {
            return Ok(());
        }
        let space = self.space.clone();
        let body = Rc::new(self.block()?);
        let full = self.full(&name);
        let n = self.tree.list.len();
        self.tree.list.push(Func { name: full.clone(), space, ret, semantic, params, body, threads });
        self.tree.funcs.entry(full).or_default().push(n);
        Ok(())
    }

    fn technique(&mut self) -> Res<()> {
        self.at += 1;
        let name = self.name()?;
        let notes = self.notes()?;
        self.need("{")?;
        let mut passes = vec![];
        while !self.eat("}") {
            if !self.eat_word("pass") {
                return self.fail("expected a pass");
            }
            let name = if self.is("{") || self.is("<") { "".into() } else { self.name()? };
            self.notes()?;
            self.need("{")?;
            let mut states = vec![];
            while !self.eat("}") {
                let k = self.name()?;
                self.need("=")?;
                let v = if matches!(&*k, "ComputeShader") && matches!(self.ahead(1), T::P("<" | "::")) {
                    let f = self.path()?;
                    let mut args = vec![];
                    if self.eat("<") {
                        while !self.eat(">") {
                            args.push(self.binary(8)?);
                            self.eat(",");
                        }
                    }
                    self.expr_at(Ex::Call(f, args))
                } else {
                    self.expr()?
                };
                states.push((k, v));
                self.need(";")?;
            }
            passes.push(PassDef { name, states });
        }
        self.eat(";");
        self.tree.techs.push(TechDef { name, notes, passes, space: self.space.clone() });
        Ok(())
    }

    fn block(&mut self) -> Res<Vec<St>> {
        self.need("{")?;
        let mut v = vec![];
        while !self.eat("}") {
            if self.peek() == &T::End {
                return self.fail("block without }");
            }
            v.push(self.statement()?);
        }
        Ok(v)
    }

    fn paren(&mut self) -> Res<Expr> {
        self.need("(")?;
        let e = self.expr()?;
        self.need(")")?;
        Ok(e)
    }

    fn statement(&mut self) -> Res<St> {
        while self.is("[") {
            while !self.eat("]") {
                self.at += 1;
            }
        }
        if self.is("{") {
            return Ok(St::Block(self.block()?));
        }
        if self.eat(";") {
            return Ok(St::Block(vec![]));
        }
        let line = self.t[self.at].line;
        if let T::Id(w) = self.peek().clone() {
            let at = self.at;
            self.at += 1;
            match &*w {
                "if" => {
                    let c = self.paren()?;
                    let yes = Box::new(self.statement()?);
                    let no = if self.eat_word("else") { Some(Box::new(self.statement()?)) } else { None };
                    return Ok(St::If(c, yes, no));
                }
                "for" => {
                    self.need("(")?;
                    let first = if self.eat(";") { None } else { Some(Box::new(self.simple()?)) };
                    let c = if self.is(";") { None } else { Some(self.expr()?) };
                    self.need(";")?;
                    let step = if self.is(")") { None } else { Some(self.expr()?) };
                    self.need(")")?;
                    return Ok(St::For(first, c, step, Box::new(self.statement()?)));
                }
                "while" => {
                    let c = self.paren()?;
                    return Ok(St::While(c, Box::new(self.statement()?)));
                }
                "do" => {
                    let b = Box::new(self.statement()?);
                    if !self.eat_word("while") {
                        return self.fail("do without while");
                    }
                    let c = self.paren()?;
                    self.need(";")?;
                    return Ok(St::DoWhile(b, c));
                }
                "switch" => return self.switch(),
                "return" => {
                    let v = if self.is(";") { None } else { Some(self.expr()?) };
                    self.need(";")?;
                    return Ok(St::Return(v, line));
                }
                "break" | "continue" | "discard" => {
                    self.need(";")?;
                    return Ok(match &*w {
                        "break" => St::Break,
                        "continue" => St::Continue,
                        _ => St::Discard,
                    });
                }
                _ => self.at = at,
            }
        }
        self.simple()
    }

    fn switch(&mut self) -> Res<St> {
        let v = self.paren()?;
        self.need("{")?;
        let mut cases: Vec<(Vec<Option<Expr>>, Vec<St>)> = vec![];
        while !self.eat("}") {
            let label = if self.eat_word("case") {
                Some(Some(self.expr()?))
            } else if self.eat_word("default") {
                Some(None)
            } else {
                None
            };
            match label {
                Some(l) => {
                    self.need(":")?;
                    match cases.last_mut() {
                        Some((labels, body)) if body.is_empty() => labels.push(l),
                        _ => cases.push((vec![l], vec![])),
                    }
                }
                None => {
                    let s = self.statement()?;
                    match cases.last_mut() {
                        Some(c) => c.1.push(s),
                        None => return self.fail("expected a case"),
                    }
                }
            }
        }
        Ok(St::Switch(v, cases))
    }

    /// A declaration or an expression, and its `;`.
    fn simple(&mut self) -> Res<St> {
        let at = self.at;
        let m = self.marks();
        let marked = self.at != at;
        if self.is_word("struct") {
            let ty = self.structure()?;
            if self.eat(";") {
                return Ok(St::Block(vec![]));
            }
            return self.vars(ty, m);
        }
        if let Some(ty) = self.ty()? {
            if matches!(self.peek(), T::Id(_)) {
                return self.vars(ty, m);
            }
        } else if marked {
            return self.fail("expected a type");
        }
        self.at = at;
        let e = self.expr()?;
        self.need(";")?;
        Ok(St::Do(e))
    }

    fn vars(&mut self, ty: Ty, m: Marks) -> Res<St> {
        let mut v = vec![];
        loop {
            v.push(self.declarator(ty.clone(), m, false)?);
            if !self.eat(",") {
                break;
            }
        }
        self.need(";")?;
        Ok(St::Vars(v))
    }

    fn expr(&mut self) -> Res<Expr> {
        let mut e = self.assign()?;
        while self.eat(",") {
            let r = self.assign()?;
            e = self.expr_at(Ex::Comma(Box::new(e), Box::new(r)));
        }
        Ok(e)
    }

    fn assign(&mut self) -> Res<Expr> {
        let left = self.ternary()?;
        let op = match self.peek() {
            T::P("=") => "",
            T::P("+=") => "+",
            T::P("-=") => "-",
            T::P("*=") => "*",
            T::P("/=") => "/",
            T::P("%=") => "%",
            T::P("&=") => "&",
            T::P("|=") => "|",
            T::P("^=") => "^",
            T::P("<<=") => "<<",
            T::P(">>=") => ">>",
            _ => return Ok(left),
        };
        self.at += 1;
        let right = if self.is("{") { self.initial()? } else { self.assign()? };
        Ok(self.expr_at(Ex::Set(op, Box::new(left), Box::new(right))))
    }

    fn ternary(&mut self) -> Res<Expr> {
        let c = self.binary(0)?;
        if !self.eat("?") {
            return Ok(c);
        }
        let a = self.assign()?;
        self.need(":")?;
        let b = self.assign()?;
        Ok(self.expr_at(Ex::If(Box::new(c), Box::new(a), Box::new(b))))
    }

    fn binary(&mut self, min: u8) -> Res<Expr> {
        let mut left = self.unary()?;
        while let T::P(op) = *self.peek() {
            let power = match op {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | ">" | "<=" | ">=" => 8,
                "<<" | ">>" => 9,
                "+" | "-" => 10,
                "*" | "/" | "%" => 11,
                _ => break,
            };
            if power <= min {
                break;
            }
            self.at += 1;
            let right = self.binary(power)?;
            left = self.expr_at(Ex::Bin(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Res<Expr> {
        if let T::P(op @ ("-" | "+" | "!" | "~" | "++" | "--")) = *self.peek() {
            self.at += 1;
            let e = Box::new(self.unary()?);
            return Ok(match op {
                "+" => *e,
                "++" | "--" => self.expr_at(Ex::Step(op, true, e)),
                _ => self.expr_at(Ex::Un(op, e)),
            });
        }
        if self.is("(") {
            let at = self.at;
            self.at += 1;
            self.marks();
            if let Some(mut ty) = self.ty()? {
                if self.eat("[") {
                    if let T::Int(n, _) = self.peek() {
                        ty.array = Some(*n as u32);
                        self.at += 1;
                    }
                    self.need("]")?;
                }
                if self.eat(")") {
                    let e = Box::new(self.unary()?);
                    return Ok(self.expr_at(Ex::Cast(ty, e)));
                }
            }
            self.at = at;
        }
        self.postfix()
    }

    fn args(&mut self) -> Res<Vec<Expr>> {
        self.need("(")?;
        let mut v = vec![];
        while !self.eat(")") {
            v.push(self.assign()?);
            if !self.is(")") {
                self.need(",")?;
            }
        }
        Ok(v)
    }

    fn postfix(&mut self) -> Res<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.eat(".") {
                let f = self.name()?;
                e = self.expr_at(Ex::Field(Box::new(e), f));
            } else if self.eat("[") {
                let i = self.expr()?;
                self.need("]")?;
                e = self.expr_at(Ex::Index(Box::new(e), Box::new(i)));
            } else if let T::P(op @ ("++" | "--")) = *self.peek() {
                self.at += 1;
                e = self.expr_at(Ex::Step(op, false, Box::new(e)));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Res<Expr> {
        let t = self.peek().clone();
        match t {
            T::Int(v, u) => {
                self.at += 1;
                Ok(self.expr_at(Ex::Int(v, u)))
            }
            T::Float(v) => {
                self.at += 1;
                Ok(self.expr_at(Ex::Float(v)))
            }
            T::Str(s) => {
                self.at += 1;
                let mut s = s.to_string();
                // Written side by side, they're one.
                while let T::Str(more) = self.peek().clone() {
                    s += &more;
                    self.at += 1;
                }
                Ok(self.expr_at(Ex::Str(s.into())))
            }
            T::P("(") => self.paren(),
            T::P("{") => self.initial(),
            T::Id(w) => {
                if &*w == "true" || &*w == "false" {
                    self.at += 1;
                    return Ok(self.expr_at(Ex::Bool(&*w == "true")));
                }
                if self.ahead(1) == &T::P("(") && let Some(ty) = self.typedefs.get(&w).cloned().or_else(|| builtin(&w)) {
                    self.at += 1;
                    let a = self.args()?;
                    return Ok(self.expr_at(Ex::Make(ty, a)));
                }
                let p = self.path()?;
                if self.is("(") {
                    let a = self.args()?;
                    return Ok(self.expr_at(Ex::Call(p, a)));
                }
                Ok(self.expr_at(Ex::Name(p)))
            }
            T::P("::") => {
                let p = self.path()?;
                if self.is("(") {
                    let a = self.args()?;
                    return Ok(self.expr_at(Ex::Call(p, a)));
                }
                Ok(self.expr_at(Ex::Name(p)))
            }
            o => self.fail(format!("unexpected {o:?}")),
        }
    }
}

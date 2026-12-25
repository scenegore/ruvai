//! Reading `.fx` source: tokens, and the preprocessor that runs over them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum T {
    Id(Rc<str>),
    Int(i64, bool),
    Float(f64),
    Str(Rc<str>),
    P(&'static str),
    End,
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub t: T,
    pub file: Rc<str>,
    pub line: u32,
    /// Something separates it from the token before (for `#x`).
    pub space: bool,
    /// Macros it came out of, which it can't be expanded by again.
    pub hide: Vec<Rc<str>>,
}

impl Tok {
    pub fn at(&self) -> String {
        format!("{}({})", self.file, self.line)
    }
}

const PUNCT: [&str; 48] = [
    "<<=", ">>=", "...", "::", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--", "##", "->", "{", "}", "(", ")", "[", "]", "<", ">", "+", "-", "*", "/", "%",
    "&", "|", "^", "!", "~", "?", ":", ";", ",", ".", "=",
];

fn lex(line: &str, file: &Rc<str>, number: u32, out: &mut Vec<Tok>) -> Res<()> {
    let b = line.as_bytes();
    let mut i = 0;
    let mut space = true;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() || !c.is_ascii() {
            i += 1;
            space = true;
            continue;
        }
        let start = i;
        let t = if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            T::Id(line[start..i].into())
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            number_token(line, &mut i)
        } else if c == b'"' {
            i += 1;
            let mut s = Vec::new();
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                    s.push(match b[i] {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'0' => 0,
                        o => o,
                    });
                } else {
                    s.push(b[i]);
                }
                i += 1;
            }
            i += 1;
            T::Str(String::from_utf8_lossy(&s).into())
        } else if c == b'\'' {
            // An apostrophe in an #error line or the like.
            i += 1;
            continue;
        } else if let Some(p) = PUNCT.iter().find(|p| line[i..].starts_with(**p)) {
            i += p.len();
            T::P(p)
        } else if matches!(c, b'#' | b'@' | b'$' | b'\\' | b'`') {
            i += 1;
            T::P(if c == b'#' { "#" } else { "\\" })
        } else {
            return Err(format!("{file}({number}): unexpected character {:?}", c as char));
        };
        out.push(Tok { t, file: file.clone(), line: number, space, hide: vec![] });
        space = false;
    }
    Ok(())
}

fn number_token(line: &str, i: &mut usize) -> T {
    let b = line.as_bytes();
    let start = *i;
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    if at(start) == b'0' && matches!(at(start + 1), b'x' | b'X') {
        *i += 2;
        let mut v = 0i64;
        while at(*i).is_ascii_hexdigit() {
            v = v.wrapping_mul(16) + (at(*i) as char).to_digit(16).unwrap() as i64;
            *i += 1;
        }
        let u = matches!(at(*i), b'u' | b'U');
        while matches!(at(*i), b'u' | b'U' | b'l' | b'L') {
            *i += 1;
        }
        return T::Int(v, u || v > i32::MAX as i64);
    }
    let mut float = false;
    while at(*i).is_ascii_digit() {
        *i += 1;
    }
    if at(*i) == b'.' {
        float = true;
        *i += 1;
        while at(*i).is_ascii_digit() {
            *i += 1;
        }
    }
    if matches!(at(*i), b'e' | b'E') && (at(*i + 1).is_ascii_digit() || (matches!(at(*i + 1), b'+' | b'-') && at(*i + 2).is_ascii_digit())) {
        float = true;
        *i += 2;
        while at(*i).is_ascii_digit() {
            *i += 1;
        }
    }
    let text = &line[start..*i];
    let mut unsigned = false;
    match at(*i) {
        b'f' | b'F' | b'h' | b'H' => {
            float = true;
            *i += 1;
        }
        b'u' | b'U' => {
            unsigned = true;
            *i += 1;
        }
        b'l' | b'L' => *i += 1,
        _ => {}
    }
    if float {
        return T::Float(text.parse().unwrap_or(0.0));
    }
    // A leading zero means octal, as in C.
    let v = if text.len() > 1 && text.starts_with('0') { i64::from_str_radix(text, 8).or_else(|_| text.parse()) } else { text.parse() }.unwrap_or(i64::MAX);
    T::Int(v, unsigned || v > i32::MAX as i64)
}

/// Comments become spaces and split lines are joined, keeping line numbers.
fn lines(source: &str) -> Vec<(u32, String)> {
    let b = source.as_bytes();
    let (mut out, mut line, mut first, mut number) = (vec![], Vec::new(), 1, 1);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                line.push(b'"');
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    if b[i] == b'\\' && i + 1 < b.len() {
                        if b[i + 1] == b'\n' || (b[i + 1] == b'\r' && b.get(i + 2) == Some(&b'\n')) {
                            i += if b[i + 1] == b'\n' { 2 } else { 3 };
                            number += 1;
                            continue;
                        }
                        line.push(b[i]);
                        i += 1;
                    }
                    line.push(b[i]);
                    i += 1;
                }
                if i < b.len() && b[i] == b'"' {
                    line.push(b'"');
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    // A line comment goes on after a backslash, too.
                    if b[i] == b'\\' && b.get(i + 1) == Some(&b'\n') {
                        i += 1;
                        number += 1;
                    }
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        number += 1;
                    }
                    i += 1;
                }
                i += 2;
                line.push(b' ');
            }
            b'\\' if b[i + 1..].iter().position(|c| *c == b'\n').is_some_and(|n| b[i + 1..i + 1 + n].iter().all(u8::is_ascii_whitespace)) => {
                while b[i] != b'\n' {
                    i += 1;
                }
                i += 1;
                number += 1;
                line.push(b' ');
            }
            b'\n' => {
                out.push((first, String::from_utf8_lossy(&line).into_owned()));
                line.clear();
                i += 1;
                number += 1;
                first = number;
            }
            c => {
                line.push(c);
                i += 1;
            }
        }
    }
    out.push((first, String::from_utf8_lossy(&line).into_owned()));
    out
}

#[derive(Clone)]
struct Macro {
    params: Option<Vec<Rc<str>>>,
    body: Vec<Tok>,
}

pub struct Pre {
    macros: HashMap<Rc<str>, Macro>,
    include: Vec<PathBuf>,
    once: HashSet<PathBuf>,
    /// Every file read, to know when to compile again.
    pub files: Vec<PathBuf>,
    out: Vec<Tok>,
    depth: u32,
}

impl Pre {
    pub fn new(include: Vec<PathBuf>) -> Self {
        Self { macros: HashMap::new(), include, once: HashSet::new(), files: vec![], out: vec![], depth: 0 }
    }

    pub fn define(&mut self, name: &str, value: &str) -> Res<()> {
        let mut body = vec![];
        lex(value, &"definition".into(), 1, &mut body)?;
        self.macros.insert(name.into(), Macro { params: None, body });
        Ok(())
    }

    pub fn run(mut self, file: &Path) -> Res<(Vec<Tok>, Vec<PathBuf>)> {
        self.file(file)?;
        Ok((self.out, self.files))
    }

    fn file(&mut self, path: &Path) -> Res<()> {
        if self.once.contains(path) {
            return Ok(());
        }
        if self.depth > 64 {
            return Err(format!("{}: files include each other without end", path.display()));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let text = match bytes.strip_prefix(b"\xef\xbb\xbf") {
            Some(b) => String::from_utf8_lossy(b).replace("\r\n", "\n"),
            None => String::from_utf8_lossy(&bytes).replace("\r\n", "\n"),
        };
        if !self.files.iter().any(|f| f == path) {
            self.files.push(path.into());
        }
        self.depth += 1;
        let r = self.text(&text, path);
        self.depth -= 1;
        r
    }

    fn text(&mut self, text: &str, path: &Path) -> Res<()> {
        let name: Rc<str> = path.file_name().map_or("?".into(), |n| n.to_string_lossy().into());
        // Each #if: is this branch on, has one been, was the outside on.
        let mut ifs: Vec<(bool, bool, bool)> = vec![];
        let mut waiting: Vec<Tok> = vec![];
        for (n, line) in lines(text) {
            let on = ifs.last().is_none_or(|i| i.0);
            let trimmed = line.trim_start();
            let Some(directive) = trimmed.strip_prefix('#') else {
                if on {
                    lex(&line, &name, n, &mut waiting)?;
                }
                continue;
            };
            let directive = directive.trim();
            let split = directive.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(directive.len());
            let (word, rest) = (&directive[..split], directive[split..].trim());
            let done = std::mem::take(&mut waiting);
            let done = self.expand(done)?;
            self.out.extend(done);
            let bad = |m: &str| format!("{name}({n}): {m}");
            match word {
                "if" => {
                    let v = on && self.condition(rest, &name, n)?;
                    ifs.push((v, v, on));
                }
                "ifdef" | "ifndef" => {
                    let id = rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("");
                    let v = on && (self.macros.contains_key(id) == (word == "ifdef"));
                    ifs.push((v, v, on));
                }
                "elif" => {
                    let (_, had, outside) = *ifs.last().ok_or_else(|| bad("#elif without #if"))?;
                    let v = outside && !had && self.condition(rest, &name, n)?;
                    *ifs.last_mut().unwrap() = (v, had || v, outside);
                }
                "else" => {
                    let i = ifs.last_mut().ok_or_else(|| bad("#else without #if"))?;
                    *i = (i.2 && !i.1, true, i.2);
                }
                "endif" => {
                    ifs.pop().ok_or_else(|| bad("#endif without #if"))?;
                }
                _ if !on => {}
                "define" => self.define_line(rest, &name, n)?,
                "undef" => {
                    self.macros.remove(rest);
                }
                "include" => {
                    let mut toks = vec![];
                    let written = match rest.strip_prefix('<') {
                        Some(r) => r.split('>').next().unwrap_or("").to_owned(),
                        None => {
                            lex(rest, &name, n, &mut toks)?;
                            match self.expand(toks)?.first().map(|t| t.t.clone()) {
                                Some(T::Str(s)) => s.to_string(),
                                _ => return Err(bad("#include needs a file name")),
                            }
                        }
                    };
                    match (self.find(&written, path), own(&written)) {
                        (Some(found), _) => self.file(&found)?,
                        (None, Some((name, text))) => {
                            if !self.once.contains(Path::new(name)) {
                                self.text(&text, Path::new(name))?;
                            }
                        }
                        (None, None) => return Err(bad(&format!("{written} not found"))),
                    }
                }
                "error" => return Err(bad(rest.trim_matches('"'))),
                "pragma" if rest == "once" => {
                    self.once.insert(path.into());
                }
                _ => {}
            }
        }
        if !ifs.is_empty() {
            return Err(format!("{name}: #if without #endif"));
        }
        let rest = self.expand(waiting)?;
        self.out.extend(rest);
        Ok(())
    }

    fn find(&self, written: &str, from: &Path) -> Option<PathBuf> {
        let written = written.replace('\\', "/");
        from.parent().into_iter().chain(self.include.iter().map(|p| p.as_path())).find_map(|dir| insensitive(dir, &written))
    }

    fn define_line(&mut self, rest: &str, file: &Rc<str>, n: u32) -> Res<()> {
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        let name: Rc<str> = rest[..end].into();
        let mut body = vec![];
        let params = match rest[end..].strip_prefix('(') {
            Some(r) => {
                let close = r.find(')').ok_or_else(|| format!("{file}({n}): macro without )"))?;
                lex(&r[close + 1..], file, n, &mut body)?;
                Some(r[..close].split(',').map(|p| p.trim().into()).filter(|p: &Rc<str>| !p.is_empty()).collect())
            }
            None => {
                lex(&rest[end..], file, n, &mut body)?;
                None
            }
        };
        self.macros.insert(name, Macro { params, body });
        Ok(())
    }

    fn expand(&self, input: Vec<Tok>) -> Res<Vec<Tok>> {
        let mut q: VecDeque<Tok> = input.into();
        let mut out = Vec::with_capacity(q.len());
        let mut steps = 0u32;
        while let Some(t) = q.pop_front() {
            let T::Id(id) = &t.t else {
                out.push(t);
                continue;
            };
            if **id == *"__LINE__" {
                out.push(Tok { t: T::Int(t.line as i64, false), ..t });
                continue;
            }
            if **id == *"__FILE__" || **id == *"__FILE_NAME__" {
                out.push(Tok { t: T::Str(t.file.clone()), ..t });
                continue;
            }
            let Some(m) = self.macros.get(id).filter(|_| !t.hide.contains(id)) else {
                out.push(t);
                continue;
            };
            steps += 1;
            if steps > 4_000_000 {
                return Err(format!("{}: macros expand without end", t.at()));
            }
            let mut hide = t.hide.clone();
            hide.push(id.clone());
            let body = match &m.params {
                None => self.fill(&m.body, &[], &[])?,
                Some(params) => {
                    if q.front().is_none_or(|n| n.t != T::P("(")) {
                        out.push(t);
                        continue;
                    }
                    q.pop_front();
                    let (mut args, mut depth) = (vec![vec![]], 0);
                    loop {
                        let a = q.pop_front().ok_or_else(|| format!("{}: macro {id} without )", t.at()))?;
                        match a.t {
                            T::P("(" | "[" | "{") => depth += 1,
                            T::P(")") if depth == 0 => break,
                            T::P(")" | "]" | "}") => depth -= 1,
                            T::P(",") if depth == 0 => {
                                args.push(vec![]);
                                continue;
                            }
                            _ => {}
                        }
                        args.last_mut().unwrap().push(a);
                    }
                    if params.len() != args.len() && !(params.is_empty() && args.len() == 1) {
                        return Err(format!("{}: macro {id} takes {} values, not {}", t.at(), params.len(), args.len()));
                    }
                    self.fill(&m.body, params, &args)?
                }
            };
            for mut b in body.into_iter().rev() {
                for h in &hide {
                    if !b.hide.contains(h) {
                        b.hide.push(h.clone());
                    }
                }
                b.file = t.file.clone();
                b.line = t.line;
                q.push_front(b);
            }
        }
        Ok(out)
    }

    /// A macro's body with its parameters filled in.
    fn fill(&self, body: &[Tok], params: &[Rc<str>], args: &[Vec<Tok>]) -> Res<Vec<Tok>> {
        let param = |t: &Tok| match &t.t {
            T::Id(i) => params.iter().position(|p| p == i),
            _ => None,
        };
        let mut out: Vec<Tok> = vec![];
        let mut i = 0;
        while i < body.len() {
            let t = &body[i];
            if t.t == T::P("##") && !out.is_empty() && i + 1 < body.len() {
                let right = match param(&body[i + 1]) {
                    Some(p) => args[p].clone(),
                    None => vec![body[i + 1].clone()],
                };
                let left = out.pop().unwrap();
                let mut right = right.into_iter();
                let joined = spell(&left.t) + &right.next().map_or(String::new(), |r| spell(&r.t));
                let at = out.len();
                lex(&joined, &left.file, left.line, &mut out)?;
                if let Some(o) = out.get_mut(at) {
                    o.hide = left.hide;
                }
                out.extend(right);
                i += 2;
                continue;
            }
            if t.t == T::P("#") && let Some(p) = body.get(i + 1).and_then(param) {
                let mut s = String::new();
                for (n, a) in args[p].iter().enumerate() {
                    if a.space && n > 0 {
                        s.push(' ');
                    }
                    s += &spell(&a.t);
                }
                out.push(Tok { t: T::Str(s.into()), ..t.clone() });
                i += 2;
                continue;
            }
            match param(t) {
                // Next to ##, a parameter goes in as written.
                Some(p) if body.get(i + 1).is_some_and(|n| n.t == T::P("##")) => match args[p].is_empty() {
                    true => out.push(Tok { t: T::Id("".into()), ..t.clone() }),
                    false => out.extend(args[p].iter().cloned()),
                },
                Some(p) => out.extend(self.expand(args[p].clone())?),
                None => out.push(t.clone()),
            }
            i += 1;
        }
        Ok(out)
    }

    fn condition(&self, text: &str, file: &Rc<str>, n: u32) -> Res<bool> {
        let mut toks = vec![];
        lex(text, file, n, &mut toks)?;
        let mut ready = vec![];
        let mut i = 0;
        while i < toks.len() {
            if matches!(&toks[i].t, T::Id(d) if **d == *"defined") {
                let paren = toks.get(i + 1).is_some_and(|t| t.t == T::P("("));
                let at = i + 1 + usize::from(paren);
                let Some(T::Id(id)) = toks.get(at).map(|t| &t.t) else { return Err(format!("{file}({n}): defined needs a name")) };
                ready.push(Tok { t: T::Int(self.macros.contains_key(id) as i64, false), ..toks[i].clone() });
                i = at + 1 + usize::from(paren);
            } else {
                ready.push(toks[i].clone());
                i += 1;
            }
        }
        let toks = self.expand(ready)?;
        let mut at = 0;
        let v = value(&toks, &mut at, 0).ok_or_else(|| format!("{file}({n}): can't work out this #if"))?;
        Ok(v != 0.0)
    }
}

fn spell(t: &T) -> String {
    match t {
        T::Id(s) => s.to_string(),
        T::Int(v, u) => format!("{v}{}", if *u { "u" } else { "" }),
        T::Float(v) => format!("{v:?}"),
        T::Str(s) => format!("\"{s}\""),
        T::P(p) => p.to_string(),
        T::End => String::new(),
    }
}

fn value(t: &[Tok], at: &mut usize, min: u8) -> Option<f64> {
    let first = &t.get(*at)?.t;
    *at += 1;
    let mut left = match first {
        T::Int(v, _) => *v as f64,
        T::Float(v) => *v,
        T::Id(i) => f64::from(&**i == "true"),
        T::P("(") => {
            let v = value(t, at, 0)?;
            *at += 1;
            v
        }
        T::P("!") => f64::from(value(t, at, 20)? == 0.0),
        T::P("-") => -value(t, at, 20)?,
        T::P("+") => value(t, at, 20)?,
        T::P("~") => !(value(t, at, 20)? as i64) as f64,
        _ => return None,
    };
    while let Some(T::P(op)) = t.get(*at).map(|t| &t.t) {
        let power = match *op {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | ">" | "<=" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => break,
        };
        if power <= min {
            break;
        }
        *at += 1;
        let right = value(t, at, power)?;
        let (a, b) = (left as i64, right as i64);
        let whole = left.fract() == 0.0 && right.fract() == 0.0;
        left = match *op {
            "||" => f64::from(left != 0.0 || right != 0.0),
            "&&" => f64::from(left != 0.0 && right != 0.0),
            "|" => (a | b) as f64,
            "^" => (a ^ b) as f64,
            "&" => (a & b) as f64,
            "==" => f64::from(left == right),
            "!=" => f64::from(left != right),
            "<" => f64::from(left < right),
            ">" => f64::from(left > right),
            "<=" => f64::from(left <= right),
            ">=" => f64::from(left >= right),
            "<<" => a.wrapping_shl(b as u32) as f64,
            ">>" => a.wrapping_shr(b as u32) as f64,
            "+" => left + right,
            "-" => left - right,
            "*" => left * right,
            "/" if whole => a.checked_div(b)? as f64,
            "/" => left / right,
            _ => a.checked_rem(b)? as f64,
        };
    }
    Some(left)
}

/// Shader packs come from Windows, where upper and lower case are the same.
pub fn insensitive(dir: &Path, written: &str) -> Option<PathBuf> {
    let direct = dir.join(written);
    if direct.is_file() {
        return Some(direct);
    }
    let mut at = dir.to_path_buf();
    for part in written.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            at = at.parent()?.into();
            continue;
        }
        at = std::fs::read_dir(&at).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?.path();
    }
    at.is_file().then_some(at)
}

/// The two headers nearly every effect asks for and most packs leave out.
fn own(written: &str) -> Option<(&'static str, String)> {
    let name = written.rsplit(['/', '\\']).next()?;
    if name.eq_ignore_ascii_case("ReShade.fxh") {
        // ReShade's own, in the public domain (CC0).
        return Some(("ReShade.fxh", include_str!("headers/ReShade.fxh").into()));
    }
    if !name.eq_ignore_ascii_case("ReShadeUI.fxh") {
        return None;
    }
    // Names for how a setting looks: __UNIFORM_SLIDER_FLOAT1 and so on.
    let mut t = String::from("#pragma once\n#define RESHADE_VERSION(major,minor,build) (10000 * (major) + 100 * (minor) + (build))\n#define SUPPORTED_VERSION(major,minor,build) (__RESHADE__ >= RESHADE_VERSION(major,minor,build))\n");
    for look in ["INPUT", "SLIDER", "DRAG", "COMBO", "RADIO", "COLOR", "LIST"] {
        let ui = look.to_ascii_lowercase();
        t += &format!("#define __UNIFORM_{look}_ANY ui_type = \"{ui}\";\n");
        for kind in ["BOOL", "INT", "FLOAT"] {
            for n in 1..=4 {
                t += &format!("#define __UNIFORM_{look}_{kind}{n} ui_type = \"{ui}\";\n");
            }
        }
    }
    Some(("ReShadeUI.fxh", t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> String {
        let mut p = Pre::new(vec![]);
        p.text(text, Path::new("t.fx")).unwrap();
        p.out.iter().map(|t| spell(&t.t)).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn macros_expand_like_c() {
        assert_eq!(run("#define A B\n#define B A 1\nA"), "A 1");
        assert_eq!(run("#define F(x, y) x##y #x\nF(a, 3) F ( (1,2) , b)"), "a3 \"a\" ( 1 , 2 ) b \"(1,2)\"");
        assert_eq!(run("#define two(x) x x\n#define N 4\ntwo(N\n+1)"), "4 + 1 4 + 1");
        assert_eq!(run("#define call() 7\ncall() call"), "7 call");
    }

    #[test]
    fn missing_shared_headers_are_built_in() {
        let t = run("#define __RESHADE__ 50000\n#include \"Reshade.fxh\"\n#include \"ReShadeUI.fxh\"\n#include \"ReShadeUI.fxh\"\nx < __UNIFORM_SLIDER_FLOAT1 >");
        assert!(t.contains("PostProcessVS") && t.ends_with("x < ui_type = \"slider\" ; >"), "{t}");
        assert!(Pre::new(vec![]).text("#include \"Other.fxh\"", Path::new("t.fx")).is_err());
    }

    #[test]
    fn branches_pick_one() {
        let t = "#define V 3\n#if defined(V) && V > 2 /* c */\na\n#elif 1\nb\n#else\nc\n#endif\n#ifndef V\nd\n#else\ne // x\n#endif\n#if UNKNOWN\nf\n#endif";
        assert_eq!(run(t), "a e");
        assert_eq!(run("#if 0\n#if 1\na\n#else\nb\n#endif\n#elif (1+1)*2 == 4\nc\n#endif"), "c");
    }

    #[test]
    fn numbers_and_split_lines() {
        assert_eq!(run("#define X 1 \\\n + 2\nX 0x10 010 1e-3f .5 2.f 3u"), "1 + 2 16 8 0.001 0.5 2.0 3u");
    }
}

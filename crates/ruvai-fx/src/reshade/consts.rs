//! Working out values that have to be known up front: sizes, states, and the
//! uniforms' starting values.

use super::ast::*;
use std::rc::Rc;

/// Names tried for `path` seen from `space`, nearest first.
pub fn candidates(path: &str, space: &Space) -> Vec<Rc<str>> {
    if let Some(p) = path.strip_prefix("::") {
        return vec![p.into()];
    }
    let mut v: Vec<Rc<str>> = vec![];
    let mut at: &str = &space.path;
    loop {
        v.push(format!("{at}{path}").into());
        v.extend(space.using.iter().map(|u| format!("{at}{u}{path}").into()));
        if at.is_empty() {
            return v;
        }
        at = at.trim_end_matches("::");
        at = at.rfind("::").map_or("", |i| &at[..i + 2]);
    }
}

impl Tree {
    pub fn global(&self, path: &str, space: &Space) -> Option<usize> {
        candidates(path, space).iter().find_map(|c| self.globals.get(c).copied())
    }

    /// The value of `e` if it never changes.
    pub fn eval(&self, e: &Expr, space: &Space) -> Option<(Ty, Vec<f64>)> {
        let int = |v: f64| (Ty::vec(Base::Int, 1), vec![v]);
        Some(match &e.e {
            Ex::Int(v, u) => (Ty::vec(if *u { Base::Uint } else { Base::Int }, 1), vec![*v as f64]),
            Ex::Float(v) => (Ty::vec(Base::Float, 1), vec![*v]),
            Ex::Bool(b) => (Ty::vec(Base::Bool, 1), vec![f64::from(*b)]),
            Ex::Name(n) => {
                let Global::Var { var, space, store: Store::Static, .. } = &self.all[self.global(n, space)?].1 else { return None };
                if !var.constant || !var.sizes.is_empty() || !var.ty.is_num() {
                    return None;
                }
                let v = self.eval(var.init.as_ref()?, space)?;
                (var.ty.clone(), convert(v, &var.ty)?)
            }
            Ex::Un(op, a) => {
                let (t, v) = self.eval(a, space)?;
                match *op {
                    "-" => (t, v.iter().map(|x| -x).collect()),
                    "!" => (Ty::num(Base::Bool, t.rows, t.cols), v.iter().map(|x| f64::from(*x == 0.0)).collect()),
                    _ => (t, v.iter().map(|x| !(*x as i64) as f64).collect()),
                }
            }
            Ex::Bin(op, a, b) => {
                let (a, b) = (self.eval(a, space)?, self.eval(b, space)?);
                if a.0.is_matrix() || b.0.is_matrix() {
                    return None;
                }
                let base = a.0.base().max(b.0.base()).max(Base::Int);
                let n = if a.1.len() == 1 || b.1.len() == 1 { a.1.len().max(b.1.len()) } else { a.1.len().min(b.1.len()) };
                let ty = Ty::vec(base, n as u8);
                let (a, b) = (convert(a, &ty)?, convert(b, &ty)?);
                let whole = base != Base::Float;
                let mut test = false;
                let v = a.iter().zip(&b).map(|(&x, &y)| {
                    let (i, j) = (x as i64, y as i64);
                    let mut yes = |b: bool| {
                        test = true;
                        f64::from(b)
                    };
                    Some(match *op {
                        "+" => x + y,
                        "-" => x - y,
                        "*" => x * y,
                        "/" if whole => i.checked_div(j)? as f64,
                        "/" => x / y,
                        "%" if whole => i.checked_rem(j)? as f64,
                        "%" => x % y,
                        "<<" => i.checked_shl(j as u32)? as f64,
                        ">>" => i.checked_shr(j as u32)? as f64,
                        "&" => (i & j) as f64,
                        "|" => (i | j) as f64,
                        "^" => (i ^ j) as f64,
                        "<" => yes(x < y),
                        ">" => yes(x > y),
                        "<=" => yes(x <= y),
                        ">=" => yes(x >= y),
                        "==" => yes(x == y),
                        "!=" => yes(x != y),
                        "&&" => yes(x != 0.0 && y != 0.0),
                        "||" => yes(x != 0.0 || y != 0.0),
                        _ => return None,
                    })
                });
                let v = v.collect::<Option<Vec<_>>>()?;
                (if test { Ty::vec(Base::Bool, n as u8) } else { ty }, v)
            }
            Ex::If(c, a, b) => {
                let c = self.eval(c, space)?;
                let (a, b) = (self.eval(a, space)?, self.eval(b, space)?);
                let mut pick = if c.1[0] != 0.0 { a.clone() } else { b.clone() };
                if pick.0.base() < a.0.base().max(b.0.base()) {
                    pick.0.kind = Kind::Num(a.0.base().max(b.0.base()));
                }
                pick
            }
            Ex::Cast(t, a) if t.is_num() => (t.clone(), convert(self.eval(a, space)?, t)?),
            Ex::Make(t, a) if t.is_num() => {
                let mut v = vec![];
                for x in a {
                    v.extend(self.eval(x, space)?.1);
                }
                let from = if v.len() == 1 { Ty::vec(Base::Float, 1) } else { Ty { kind: Kind::Num(Base::Float), ..t.clone() } };
                (t.clone(), convert((from, v), t)?)
            }
            Ex::List(l) => {
                let mut v = vec![];
                for x in l {
                    v.extend(self.eval(x, space)?.1);
                }
                (Ty::vec(Base::Float, v.len().min(4) as u8), v)
            }
            Ex::Field(a, f) => {
                let (t, v) = self.eval(a, space)?;
                if t.is_matrix() {
                    return None;
                }
                let at = swizzle(f)?;
                let v = at.iter().map(|i| v.get(*i as usize).copied()).collect::<Option<Vec<_>>>()?;
                (Ty::vec(t.base(), v.len() as u8), v)
            }
            Ex::Call(f, a) => {
                let a = a.iter().map(|x| self.eval(x, space)).collect::<Option<Vec<_>>>()?;
                if a.iter().any(|a| a.1.len() != 1) {
                    return None;
                }
                let x = |i: usize| a.get(i).map(|a| a.1[0]);
                let v = match &**f {
                    "min" => x(0)?.min(x(1)?),
                    "max" => x(0)?.max(x(1)?),
                    "abs" => x(0)?.abs(),
                    "clamp" => x(0)?.max(x(1)?).min(x(2)?),
                    f => {
                        let v = match f {
                            "floor" => x(0)?.floor(),
                            "ceil" => x(0)?.ceil(),
                            "round" => x(0)?.round_ties_even(),
                            "trunc" => x(0)?.trunc(),
                            "frac" => x(0)? - x(0)?.floor(),
                            "saturate" => x(0)?.clamp(0.0, 1.0),
                            "log2" => x(0)?.log2(),
                            "log" => x(0)?.ln(),
                            "log10" => x(0)?.log10(),
                            "exp" => x(0)?.exp(),
                            "exp2" => x(0)?.exp2(),
                            "pow" => x(0)?.powf(x(1)?),
                            "sqrt" => x(0)?.sqrt(),
                            "rcp" => 1.0 / x(0)?,
                            "sin" => x(0)?.sin(),
                            "cos" => x(0)?.cos(),
                            "tan" => x(0)?.tan(),
                            "radians" => x(0)?.to_radians(),
                            "degrees" => x(0)?.to_degrees(),
                            "lerp" => x(0)? + (x(1)? - x(0)?) * x(2)?,
                            _ => return None,
                        };
                        return Some((Ty::vec(Base::Float, 1), vec![v]));
                    }
                };
                let base = a.iter().map(|a| a.0.base()).max()?;
                (Ty::vec(base, 1), vec![v])
            }
            Ex::Comma(..) | Ex::Str(_) | Ex::Set(..) | Ex::Step(..) | Ex::Index(..) | Ex::Cast(..) | Ex::Make(..) => return None,
        })
        .map(|(t, v): (Ty, Vec<f64>)| if v.is_empty() { int(0.0) } else { (t, v) })
    }

    pub fn int(&self, e: &Expr, space: &Space) -> Option<i64> {
        self.eval(e, space).map(|v| v.1[0] as i64)
    }
}

pub fn convert((from, v): (Ty, Vec<f64>), to: &Ty) -> Option<Vec<f64>> {
    let n = to.size() as usize;
    let v = if v.len() == 1 { vec![v[0]; n] } else { v };
    if v.len() < n || (from.is_matrix() && v.len() != n) {
        return None;
    }
    Some(
        v[..n]
            .iter()
            .map(|x| match to.base() {
                Base::Bool => f64::from(*x != 0.0),
                Base::Int => (x.trunc() as i64 as i32) as f64,
                Base::Uint => (x.trunc() as i64 as u32) as f64,
                _ => *x as f32 as f64,
            })
            .collect(),
    )
}

/// Which components `f` names.
pub fn swizzle(f: &str) -> Option<Vec<u8>> {
    let set = |s: &str| f.chars().map(|c| s.find(c).map(|i| i as u8)).collect::<Option<Vec<_>>>();
    if f.is_empty() || f.len() > 4 {
        return None;
    }
    set("xyzw").or_else(|| set("rgba")).or_else(|| set("stpq"))
}

//! What `.fx` files expect to be there: maths, and reading textures.

use super::*;

/// One value in, the same shape of floats out.
const PLAIN: [(&str, &str); 23] = [
    ("sin", "sin"),
    ("cos", "cos"),
    ("tan", "tan"),
    ("asin", "asin"),
    ("acos", "acos"),
    ("atan", "atan"),
    ("sinh", "sinh"),
    ("cosh", "cosh"),
    ("tanh", "tanh"),
    ("exp", "exp"),
    ("exp2", "exp2"),
    ("log", "log"),
    ("log2", "log2"),
    ("sqrt", "sqrt"),
    ("rsqrt", "inverseSqrt"),
    ("floor", "floor"),
    ("ceil", "ceil"),
    ("round", "round"),
    ("trunc", "trunc"),
    ("frac", "fract"),
    ("saturate", "saturate"),
    ("degrees", "degrees"),
    ("radians", "radians"),
];

const SLOPES: [(&str, &str); 6] =
    [("ddx", "dpdx"), ("ddy", "dpdy"), ("ddx_coarse", "dpdxCoarse"), ("ddy_coarse", "dpdyCoarse"), ("ddx_fine", "dpdxFine"), ("ddy_fine", "dpdyFine")];

fn of(b: Base, t: &Ty) -> Ty {
    Ty { kind: Kind::Num(b), ..t.clone() }
}

pub fn call(g: &mut Gen, e: &Expr, path: &str, args: &[Expr], handles: &[Option<usize>]) -> Res<Val> {
    let name = path.trim_start_matches("::");
    if handles.first().is_some_and(|h| h.is_some()) {
        return texture(g, name, args, handles[0].unwrap());
    }
    let count = |n: usize| if args.len() == n { Ok(()) } else { Err(format!("{name} takes {n} values, not {}", args.len())) };
    // Those that write to what they're given.
    match name {
        "sincos" => {
            count(3)?;
            let v = float(g, &args[0])?;
            let v = g.keep(v);
            for (f, to) in [("sin", &args[1]), ("cos", &args[2])] {
                g.store(to, Gen::val(format!("{f}({})", v.s), v.ty.clone()))?;
            }
            return Ok(Gen::val("", Ty::num(Base::Void, 1, 1)));
        }
        "modf" => {
            count(2)?;
            let v = float(g, &args[0])?;
            let v = g.keep(v);
            g.store(&args[1], Gen::val(format!("trunc({})", v.s), v.ty.clone()))?;
            return Ok(Gen::val(format!("({0} - trunc({0}))", v.s), v.ty));
        }
        "frexp" => {
            count(2)?;
            let v = float(g, &args[0])?;
            let v = g.keep(v);
            let whole = of(Base::Int, &v.ty);
            g.store(&args[1], Gen::val(format!("frexp({}).exp", v.s), whole))?;
            return Ok(Gen::val(format!("frexp({}).fract", v.s), v.ty));
        }
        _ => {}
    }
    let mut v = vec![];
    for a in args {
        v.push(g.expr(a)?);
    }
    if v.iter().any(|v| !v.ty.is_num()) {
        return Gen::fail(e, format!("{name} isn't defined for these values"));
    }
    if let Some((_, w)) = PLAIN.iter().find(|p| p.0 == name) {
        count(1)?;
        let v = floats(g, v.pop().unwrap())?;
        return Ok(Gen::val(format!("{w}({})", v.s), v.ty));
    }
    if name == "fwidth" {
        count(1)?;
        let v = floats(g, v.pop().unwrap())?;
        return Ok(Gen::val(if g.stage == Stage::Pixel { format!("fwidth({})", v.s) } else { format!("({} * 0.0f)", v.s) }, v.ty));
    }
    if let Some((_, w)) = SLOPES.iter().find(|p| p.0 == name) {
        count(1)?;
        let v = floats(g, v.pop().unwrap())?;
        if g.stage != Stage::Pixel {
            return g.cast(g.constant(Ty::vec(Base::Float, 1), &[0.0]), &v.ty);
        }
        return Ok(Gen::val(format!("{w}({})", v.s), v.ty));
    }
    // The shape all of them are brought to.
    let same = |g: &mut Gen, v: Vec<Val>, base: Option<Base>| -> Res<(Vec<String>, Ty)> {
        let mut t = v[0].ty.clone();
        for x in &v[1..] {
            t = g.meet(&t, &x.ty)?;
        }
        t = of(base.unwrap_or(t.base().max(Base::Int)), &t);
        let mut s = vec![];
        for x in v {
            s.push(g.cast(x, &t)?.s);
        }
        Ok((s, t))
    };
    let float = Some(Base::Float);
    let need = match name {
        "abs" | "sign" | "rcp" | "log10" | "length" | "normalize" | "any" | "all" | "isnan" | "isinf" | "transpose" | "determinant" | "asint" | "asuint" | "asfloat" | "f16tof32" | "f32tof16" | "countbits" | "reversebits" | "firstbithigh" | "firstbitlow" => 1,
        "min" | "max" | "pow" | "atan2" | "step" | "fmod" | "ldexp" | "dot" | "distance" | "cross" | "reflect" | "mul" => 2,
        "clamp" | "lerp" | "smoothstep" | "mad" | "refract" | "faceforward" => 3,
        "barrier" | "groupMemoryBarrier" | "memoryBarrier" | "deviceMemoryBarrier" | "GroupMemoryBarrierWithGroupSync" => 0,
        _ => return Gen::fail(e, format!("{path} isn't defined")),
    };
    count(need)?;
    let one = Ty::vec(Base::Float, 1);
    Ok(match name {
        "abs" | "sign" => {
            let (s, t) = same(g, v, None)?;
            if t.base() == Base::Uint && name == "abs" {
                return Ok(Gen::val(s[0].clone(), t));
            }
            Gen::val(format!("{name}({})", s[0]), t)
        }
        "min" | "max" | "clamp" => {
            let (s, t) = same(g, v, None)?;
            Gen::val(format!("{name}({})", s.join(", ")), t)
        }
        "rcp" | "log10" | "pow" | "atan2" | "step" | "fmod" | "lerp" | "mad" | "smoothstep" => {
            let whole = name == "mad" && v.iter().all(|v| v.ty.base() != Base::Float);
            let (s, t) = same(g, v, if whole { None } else { float })?;
            if t.is_matrix() && t.rows > 1 {
                return Gen::fail(e, format!("{name} doesn't take matrices"));
            }
            let shape = g.shape(&t);
            Gen::val(
                match name {
                    "rcp" => format!("({shape}(1.0f) / {})", s[0]),
                    "log10" => format!("(log2({}) * 0.30103f)", s[0]),
                    "fmod" => format!("({} % {})", s[0], s[1]),
                    "lerp" => format!("mix({})", s.join(", ")),
                    "mad" => format!("(({} * {}) + {})", s[0], s[1], s[2]),
                    "smoothstep" => {
                        let n = format!("smooth{}", t.size());
                        g.helpers.entry(n.clone()).or_insert_with(|| {
                            format!("fn {n}(a: {shape}, b: {shape}, x: {shape}) -> {shape} {{ let t = saturate((x - a) / (b - a)); return t * t * (3.0f - 2.0f * t); }}\n")
                        });
                        format!("{n}({})", s.join(", "))
                    }
                    n => format!("{n}({})", s.join(", ")),
                },
                t,
            )
        }
        "ldexp" => {
            let (s, t) = same(g, v, float)?;
            Gen::val(format!("({} * exp2({}))", s[0], s[1]), t)
        }
        "dot" | "distance" | "reflect" => {
            let (s, t) = same(g, v, float)?;
            match (name, t.is_scalar()) {
                ("dot", true) => Gen::val(format!("({} * {})", s[0], s[1]), one),
                ("reflect", _) => Gen::val(format!("reflect({}, {})", s[0], s[1]), t),
                _ => Gen::val(format!("{name}({}, {})", s[0], s[1]), one),
            }
        }
        "length" | "normalize" => {
            let v = floats(g, v.pop().unwrap())?;
            match (name, v.ty.is_scalar()) {
                ("length", _) => Gen::val(format!("length({})", v.s), one),
                (_, true) => Gen::val(format!("sign({})", v.s), one),
                _ => Gen::val(format!("normalize({})", v.s), v.ty),
            }
        }
        "cross" => {
            let t = Ty::vec(Base::Float, 3);
            let b = v.pop().unwrap();
            let (a, b) = (g.cast(v.pop().unwrap(), &t)?, g.cast(b, &t)?);
            Gen::val(format!("cross({}, {})", a.s, b.s), t)
        }
        "refract" | "faceforward" => {
            let last = v.pop().unwrap();
            let (s, t) = same(g, v, float)?;
            let last = g.cast(last, &if name == "refract" { one } else { t.clone() })?;
            let f = if name == "refract" { "refract" } else { "faceForward" };
            Gen::val(format!("{f}({}, {}, {})", s[0], s[1], last.s), t)
        }
        "any" | "all" => {
            let t = of(Base::Bool, &v[0].ty);
            let v = g.cast(v.pop().unwrap(), &t)?;
            Gen::val(if t.is_scalar() { v.s } else { format!("{name}({})", v.s) }, Ty::vec(Base::Bool, 1))
        }
        "isnan" | "isinf" => {
            let v = floats(g, v.pop().unwrap())?;
            let t = of(Base::Uint, &v.ty);
            let u = g.shape(&t);
            let op = if name == "isnan" { ">" } else { "==" };
            Gen::val(format!("((bitcast<{u}>({}) & {u}(0x7fffffffu)) {op} {u}(0x7f800000u))", v.s), of(Base::Bool, &t))
        }
        "transpose" => {
            let v = floats(g, v.pop().unwrap())?;
            let t = Ty::num(Base::Float, v.ty.cols, v.ty.rows);
            Gen::val(format!("transpose({})", v.s), t)
        }
        "determinant" => {
            let v = floats(g, v.pop().unwrap())?;
            Gen::val(format!("determinant({})", v.s), one)
        }
        "asint" | "asuint" | "asfloat" => {
            let to = match name {
                "asint" => Base::Int,
                "asuint" => Base::Uint,
                _ => Base::Float,
            };
            let v = v.pop().unwrap();
            let t = of(to, &v.ty);
            Gen::val(format!("bitcast<{}>({})", g.shape(&t), v.s), t)
        }
        "f16tof32" | "f32tof16" => {
            let (from, to) = if name == "f16tof32" { (Base::Uint, Base::Float) } else { (Base::Float, Base::Uint) };
            let v = v.pop().unwrap();
            let want = of(from, &v.ty);
            let v = g.cast(v, &want)?;
            let v = g.keep(v);
            let t = of(to, &want);
            let part = |c: String| if to == Base::Float { format!("unpack2x16float({c}).x") } else { format!("pack2x16float(vec2<f32>({c}, 0.0f))") };
            Gen::val(
                match t.size() {
                    1 => part(v.s),
                    n => format!("{}({})", g.shape(&t), (0..n as usize).map(|i| part(format!("{}.{}", v.s, COMP[i]))).collect::<Vec<_>>().join(", ")),
                },
                t,
            )
        }
        "countbits" | "reversebits" | "firstbithigh" | "firstbitlow" => {
            let (s, t) = same(g, v, None)?;
            let f = match name {
                "countbits" => "countOneBits",
                "reversebits" => "reverseBits",
                "firstbithigh" => "firstLeadingBit",
                _ => "firstTrailingBit",
            };
            Gen::val(format!("{f}({})", s[0]), t)
        }
        "mul" => {
            let b = floats(g, v.pop().unwrap())?;
            let a = floats(g, v.pop().unwrap())?;
            let (ma, mb) = (a.ty.is_matrix() && a.ty.rows > 1, b.ty.is_matrix() && b.ty.rows > 1);
            // Kept row by row, a matrix is its own mirror to WGSL.
            match (ma, mb) {
                (true, true) => {
                    if a.ty.cols != b.ty.rows {
                        return Gen::fail(e, "these matrices don't fit together");
                    }
                    let t = Ty::num(Base::Float, a.ty.rows, b.ty.cols);
                    Gen::val(format!("({} * {})", b.s, a.s), t)
                }
                (true, false) if !b.ty.is_scalar() => {
                    let (r, c) = (a.ty.rows, a.ty.cols);
                    let b = g.cast(b, &Ty::vec(Base::Float, c))?;
                    Gen::val(format!("({} * {})", b.s, a.s), Ty::vec(Base::Float, r))
                }
                (false, true) if !a.ty.is_scalar() => {
                    let (r, c) = (b.ty.rows, b.ty.cols);
                    let a = g.cast(a, &Ty::vec(Base::Float, r))?;
                    Gen::val(format!("({} * {})", b.s, a.s), Ty::vec(Base::Float, c))
                }
                (true, false) => Gen::val(format!("({} * {})", a.s, b.s), a.ty),
                (false, true) => Gen::val(format!("({} * {})", b.s, a.s), b.ty),
                (false, false) if a.ty.is_scalar() || b.ty.is_scalar() => return g.binary("*", a, b),
                (false, false) => {
                    let (s, _) = same(g, vec![a, b], float)?;
                    Gen::val(format!("dot({}, {})", s[0], s[1]), one)
                }
            }
        }
        _ => {
            g.line("workgroupBarrier();");
            Gen::val("", Ty::num(Base::Void, 1, 1))
        }
    })
}

fn float(g: &mut Gen, e: &Expr) -> Res<Val> {
    let v = g.expr(e)?;
    floats(g, v)
}

fn floats(g: &mut Gen, v: Val) -> Res<Val> {
    let t = of(Base::Float, &v.ty);
    g.cast(v, &t)
}

fn truth(g: &Gen, i: usize, name: &str) -> bool {
    let Global::Object { space, .. } = &g.tree.all[i].1 else { return false };
    g.prop(i, name).and_then(|e| g.tree.int(e, space)).is_some_and(|v| v != 0)
}

fn sampler(g: &Gen, i: usize) -> SamplerDef {
    let mut d = SamplerDef { address: [Address::Clamp; 3], linear: [true; 3], lod: [-1000.0, 1000.0, 0.0] };
    let Global::Object { props, space, .. } = &g.tree.all[i].1 else { return d };
    for (k, v) in props {
        let k = k.to_ascii_lowercase();
        let word = match &v.e {
            Ex::Name(n) => n.to_ascii_uppercase(),
            _ => String::new(),
        };
        let value = g.tree.eval(v, space).map(|v| v.1[0]);
        if let Some(n) = k.strip_prefix("address").and_then(|a| "uvw".find(a)).filter(|_| k.len() == 8) {
            d.address[n] = match (&*word, value) {
                ("WRAP" | "REPEAT", _) | (_, Some(1.0)) => Address::Repeat,
                ("MIRROR", _) | (_, Some(2.0)) => Address::Mirror,
                ("BORDER", _) | (_, Some(4.0)) => Address::Border,
                _ => Address::Clamp,
            };
        }
        let linear = !(word == "POINT" || word == "NONE" || value == Some(0.0));
        match &*k {
            "minfilter" => d.linear[0] = linear,
            "magfilter" => d.linear[1] = linear,
            "mipfilter" => d.linear[2] = linear,
            // MIN_MAG_LINEAR_MIP_POINT: a list where the last word said holds.
            "filter" => {
                let mut now = true;
                for w in word.split('_').rev() {
                    match w {
                        "POINT" => now = false,
                        "LINEAR" | "ANISOTROPIC" => now = true,
                        "MIN" => d.linear[0] = now,
                        "MAG" => d.linear[1] = now,
                        "MIP" => d.linear[2] = now,
                        _ => {}
                    }
                }
                if !word.contains("MI") && !word.contains("MAG") {
                    d.linear = [linear; 3];
                }
            }
            "minlod" => d.lod[0] = value.unwrap_or(-1000.0) as f32,
            "maxlod" => d.lod[1] = value.unwrap_or(1000.0) as f32,
            "miplodbias" => d.lod[2] = value.unwrap_or(0.0) as f32,
            _ => {}
        }
    }
    d
}

fn texture(g: &mut Gen, name: &str, args: &[Expr], handle: usize) -> Res<Val> {
    let Some((dims, rest)) = name.strip_prefix("tex").and_then(|r| Some((r.as_bytes().first()?.checked_sub(b'0')?, r.get(2..)?))).filter(|(d, _)| (1..=3).contains(d)) else {
        return Err(if name.starts_with("atomic") { format!("{name} isn't supported yet") } else { format!("{name} doesn't take a texture") });
    };
    let mut v = vec![];
    for a in &args[1..] {
        v.push(g.expr(a)?);
    }
    let int = |n: u8| Ty::vec(Base::Int, n);
    let Global::Object { ty, .. } = &g.tree.all[handle].1 else { unreachable!() };
    if let Kind::Storage(_) = ty.kind {
        let (base, _) = g.storage_format(handle)?;
        let n = match g.shared.storages.iter().position(|x| *x == handle) {
            Some(n) => n,
            None => {
                g.shared.storages.push(handle);
                g.shared.storages.len() - 1
            }
        };
        g.use_handle(handle);
        return match (rest, v.len()) {
            ("store", 2) => {
                let what = v.pop().unwrap();
                let at = place(g, v.pop().unwrap(), dims)?;
                // Fewer values than the texture has leave the rest at 0.
                let size = what.ty.size();
                let part = of(base, &what.ty);
                let mut s = g.cast(what, &part)?.s;
                if size < 4 {
                    s = format!("vec4<{}>({s}{})", scalar(base), format!(", {}", lit(base, 0.0)).repeat(4 - size as usize));
                }
                g.line(format!("textureStore(st{n}, {}, {s});", at));
                Ok(Gen::val("", Ty::num(Base::Void, 1, 1)))
            }
            ("size", _) => Ok(Gen::val(format!("{}(textureDimensions(st{n}){})", g.shape(&int(dims)), if dims == 1 { ".x" } else { "" }), int(dims))),
            _ => Err(format!("{name} on a storage isn't supported yet")),
        };
    }
    let tex = g.texture_of(handle)?;
    let srgb = truth(g, handle, "SRGBTexture");
    let base = g.texel(tex);
    g.use_handle(tex);
    let t = match g.shared.images.iter().position(|x| *x == (tex, srgb)) {
        Some(n) => n,
        None => {
            g.shared.images.push((tex, srgb));
            g.shared.images.len() - 1
        }
    };
    let out = Ty::vec(base, 4);
    let flat = dims.max(2);
    if rest == "size" {
        let lod = match v.pop() {
            Some(l) => g.cast(l, &int(1))?.s,
            None => "0i".into(),
        };
        return Ok(Gen::val(format!("{}(textureDimensions(t{t}, {lod}){})", g.shape(&int(dims)), if dims == 1 { ".x" } else { "" }), int(dims)));
    }
    if v.is_empty() {
        return Err(format!("{name} needs a position"));
    }
    if rest == "fetch" {
        let at = v.remove(0);
        let at = g.keep(at);
        let lod = match v.pop() {
            Some(l) => g.cast(l, &int(1))?.s,
            // The older form has the level last.
            None if at.ty.size() == 4 && dims == 2 => format!("i32({}.w)", at.s),
            None => "0i".into(),
        };
        let at = place(g, at, dims)?;
        return Ok(Gen::val(format!("textureLoad(t{t}, {at}, {lod})"), out));
    }
    if base != Base::Float && !rest.starts_with("gather") {
        return Err("whole-number textures can only be fetched".into());
    }
    let def = sampler(g, handle);
    let s = match g.shared.samplers.iter().position(|x| *x == def) {
        Some(n) => n,
        None => {
            g.shared.samplers.push(def);
            g.shared.samplers.len() - 1
        }
    };
    let (what, offset) = match rest.strip_suffix("offset") {
        Some(r) => (r, true),
        None => (rest, false),
    };
    let first = v.remove(0);
    let mut level = None;
    let uv = if matches!(what, "lod" | "bias") {
        let c = g.cast(first, &Ty::vec(Base::Float, 4))?;
        let c = g.keep(c);
        level = Some(format!("{}.w", c.s));
        Gen::val(format!("{}.{}", c.s, &"xyz"[..dims as usize]), Ty::vec(Base::Float, dims))
    } else {
        g.cast(first, &Ty::vec(Base::Float, dims))?
    };
    let wide = |s: String| if dims == 1 { format!("vec2<f32>({s}, 0.5f)") } else { s };
    let mut uv = wide(uv.s);
    let mut part = None;
    let mut slopes = String::new();
    match what {
        "grad" => {
            if v.len() < 2 {
                return Err(format!("{name} needs two slopes"));
            }
            for _ in 0..2 {
                let d = g.cast(v.remove(0), &Ty::vec(Base::Float, dims))?.s;
                slopes += &if dims == 1 { format!(", vec2<f32>({d}, 0.0f)") } else { format!(", {d}") };
            }
        }
        "gather" => {
            // Which one comes last, if it's said at all.
            part = Some(match v.pop() {
                Some(c) if c.ty.is_scalar() => c.number.ok_or("the component to gather has to be fixed")? as u8,
                Some(o) => {
                    v.push(o);
                    0
                }
                None => 0,
            })
        }
        "gatherR" | "gatherG" | "gatherB" | "gatherA" => part = "RGBA".find(&what[6..]).map(|i| i as u8),
        "" | "lod" | "bias" => {}
        _ => return Err(format!("{name} isn't supported yet")),
    }
    let mut fixed = String::new();
    if let Some(o) = v.pop() {
        let o = g.cast(o, &int(dims))?;
        let near = dims == 2 && o.s.strip_prefix("vec2<i32>(").and_then(|r| r.strip_suffix(')')).is_some_and(|r| r.split(", ").all(|n| n.trim_matches(['(', ')', 'i']).parse::<i32>().is_ok_and(|n| (-8..8).contains(&n))));
        if near {
            fixed = format!(", {}", o.s);
        } else {
            let o = if dims == 1 { format!("vec2<i32>({}, 0i)", o.s) } else { o.s };
            uv = format!("({uv} + vec{flat}<f32>({o}) / vec{flat}<f32>(textureDimensions(t{t})))");
        }
    } else if offset {
        return Err(format!("{name} needs an offset"));
    }
    let from = format!("t{t}, s{s}, {uv}");
    Ok(Gen::val(
        match (part, level) {
            (Some(p), _) if dims == 2 => format!("textureGather({p}, {from}{fixed})"),
            (Some(_), _) => return Err(format!("{name} isn't supported yet")),
            (_, Some(l)) if what == "lod" => format!("textureSampleLevel({from}, {l}{fixed})"),
            _ if what == "grad" => format!("textureSampleGrad({from}{slopes}{fixed})"),
            _ if g.stage != Stage::Pixel => format!("textureSampleLevel({from}, 0.0f{fixed})"),
            (_, Some(b)) => format!("textureSampleBias({from}, clamp({b}, -16.0f, 15.99f){fixed})"),
            _ => format!("textureSample({from}{fixed})"),
        },
        out,
    ))
}

/// A whole-number position in a texture.
fn place(g: &mut Gen, v: Val, dims: u8) -> Res<String> {
    let v = g.cast(v, &Ty::vec(Base::Int, dims))?;
    Ok(if dims == 1 { format!("vec2<i32>({}, 0i)", v.s) } else { v.s })
}

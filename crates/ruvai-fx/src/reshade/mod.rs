//! ReShade effects (`.fx` files): read, checked and turned into SPIR-V.

mod ast;
mod consts;
mod pre;
pub mod keep;
pub mod preset;
pub mod run;
mod wgsl;

pub use ast::Base;
use ast::*;
pub use pre::insensitive;
use pre::{Pre, Res};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
pub use wgsl::{Address, SamplerDef};
use wgsl::{Gen, Shared, Stage};

/// What effects are told about where they run.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub width: u32,
    pub height: u32,
    pub reversed: bool,
    pub vendor: u32,
    pub device: u32,
    /// The user's own, which come first.
    pub defines: Vec<(String, String)>,
    pub include: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Text(String),
    Number(Vec<f64>),
}

pub type NoteMap = BTreeMap<String, Note>;

#[derive(Clone, Debug)]
pub struct Uniform {
    pub name: String,
    pub base: Base,
    pub rows: u8,
    pub cols: u8,
    pub array: Option<u32>,
    pub notes: NoteMap,
    pub start: Vec<f64>,
    /// Its place in the buffer, in vec4s; none if no shader reads it.
    pub slot: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// The picture so far.
    Colour,
    Depth,
    Own,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub name: String,
    pub role: Role,
    pub size: [u32; 3],
    pub volume: bool,
    pub mips: u32,
    pub format: String,
    /// A picture file to fill it from.
    pub source: Option<String>,
    pub stored: bool,
    pub drawn: bool,
}

#[derive(Clone, Debug)]
pub struct Pass {
    pub name: String,
    pub vertex: Vec<u32>,
    pub pixel: Vec<u32>,
    pub compute: Vec<u32>,
    pub groups: [u32; 3],
    /// Textures drawn to; none is the screen.
    pub targets: Vec<usize>,
    pub clear: bool,
    pub srgb: bool,
    pub mipmaps: bool,
    pub vertices: u32,
    pub topology: Topology,
    pub mask: u32,
    pub blend: Option<[u32; 6]>,
    /// May leave some of the target as it was.
    pub partial: bool,
    /// Reads the picture so far.
    pub reads: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Topology {
    Points,
    Lines,
    LineStrip,
    Triangles,
    TriangleStrip,
}

#[derive(Clone, Debug)]
pub struct Technique {
    pub name: String,
    pub notes: NoteMap,
    pub passes: Vec<Pass>,
}

#[derive(Clone, Debug, Default)]
pub struct Effect {
    pub uniforms: Vec<Uniform>,
    pub textures: Vec<Texture>,
    pub techniques: Vec<Technique>,
    pub slots: u32,
    /// Bindings of set 1: a texture, and whether read as sRGB.
    pub images: Vec<(usize, bool)>,
    /// Of set 2.
    pub samplers: Vec<SamplerDef>,
    /// Of set 3.
    pub storages: Vec<usize>,
    pub files: Vec<PathBuf>,
}

fn notes(tree: &Tree, n: &Notes) -> NoteMap {
    n.iter()
        .filter_map(|(k, e)| {
            let v = match &e.e {
                Ex::Str(s) => Note::Text(s.to_string()),
                _ => Note::Number(tree.eval(e, &Space::default())?.1),
            };
            Some((k.to_string(), v))
        })
        .collect()
}

/// Compile one file. `only` picks the techniques to make shaders for.
pub fn compile(file: &Path, s: &Setting, only: Option<&[String]>) -> Res<Effect> {
    let mut p = Pre::new(s.include.clone());
    let (w, h) = (s.width.to_string(), s.height.to_string());
    let (vendor, device) = (format!("0x{:X}", s.vendor), format!("0x{:X}", s.device));
    for (k, v) in [
        ("__RESHADE__", "60000"),
        ("__RESHADE_PERMUTATION__", "0"),
        ("__RESHADE_PERFORMANCE_MODE__", "0"),
        ("__RENDERER__", "0x20000"),
        ("__VENDOR__", &vendor),
        ("__DEVICE__", &device),
        ("__APPLICATION__", "1"),
        ("BUFFER_WIDTH", &w),
        ("BUFFER_HEIGHT", &h),
        ("BUFFER_RCP_WIDTH", "(1.0 / BUFFER_WIDTH)"),
        ("BUFFER_RCP_HEIGHT", "(1.0 / BUFFER_HEIGHT)"),
        ("BUFFER_COLOR_SPACE", "1"),
        ("BUFFER_COLOR_FORMAT", "28"),
        ("BUFFER_COLOR_BIT_DEPTH", "8"),
        ("RESHADE_DEPTH_INPUT_IS_REVERSED", if s.reversed { "1" } else { "0" }),
        ("RESHADE_DEPTH_INPUT_IS_LOGARITHMIC", "0"),
        ("RESHADE_DEPTH_INPUT_IS_UPSIDE_DOWN", "0"),
    ] {
        p.define(k, v)?;
    }
    for (k, v) in &s.defines {
        p.define(k, v)?;
    }
    let (tokens, files) = p.run(file)?;
    let tree = ast::parse(tokens)?;
    let mut fx = lower(&tree, only)?;
    fx.files = files;
    Ok(fx)
}

fn word(e: &Expr) -> String {
    match &e.e {
        Ex::Name(n) => n.to_ascii_uppercase(),
        _ => String::new(),
    }
}

fn lower(tree: &Tree, only: Option<&[String]>) -> Res<Effect> {
    let mut fx = Effect::default();
    // From a global's number to the texture's.
    let mut textures: HashMap<usize, usize> = HashMap::new();
    for (i, (name, g)) in tree.all.iter().enumerate() {
        let Global::Object { ty, props, notes: n, semantic, space } = g else { continue };
        let Kind::Texture(dims) = ty.kind else { continue };
        let prop = |k: &str| props.iter().rev().find(|p| p.0.eq_ignore_ascii_case(k)).map(|p| &p.1);
        let size = |k: &str| match prop(k) {
            Some(e) => tree.int(e, space).map(|v| v.max(1) as u32).ok_or_else(|| format!("{}({}): {k} of {name} isn't known up front", e.file, e.line)),
            None => Ok(1),
        };
        let n = notes(tree, n);
        textures.insert(i, fx.textures.len());
        fx.textures.push(Texture {
            name: name.to_string(),
            role: match semantic.as_deref() {
                Some("COLOR" | "SV_TARGET") => Role::Colour,
                Some("DEPTH" | "SV_DEPTH") => Role::Depth,
                _ => Role::Own,
            },
            size: [size("Width")?, size("Height")?, size("Depth")?],
            volume: dims == 3,
            mips: size("MipLevels")?,
            format: prop("Format").map_or("RGBA8".into(), word),
            source: n.iter().find(|(k, _)| k.eq_ignore_ascii_case("source")).and_then(|(_, v)| match v {
                Note::Text(t) => Some(t.clone()),
                _ => None,
            }),
            stored: false,
            drawn: false,
        });
    }

    let mut shared = Shared::default();
    // Sources wait here until every slot of the uniform buffer is given out.
    let mut waiting = vec![];
    let mut cache: HashMap<(Rc<str>, Rc<str>, Option<Rc<str>>), (usize, usize)> = HashMap::new();
    for t in &tree.techs {
        if only.is_some_and(|o| !o.iter().any(|n| **n == *t.name)) {
            continue;
        }
        let mut passes = vec![];
        for p in &t.passes {
            let state = |k: &str| p.states.iter().rev().find(|s| s.0.eq_ignore_ascii_case(k)).map(|s| &s.1);
            let number = |k: &str, or: i64| state(k).and_then(|e| tree.int(e, &t.space)).unwrap_or(or);
            let mut pass = Pass {
                name: p.name.to_string(),
                vertex: vec![],
                pixel: vec![],
                compute: vec![],
                groups: [1; 3],
                targets: vec![],
                clear: number("ClearRenderTargets", 0) != 0,
                srgb: number("SRGBWriteEnable", 0) != 0,
                mipmaps: number("GenerateMipmaps", number("GenerateMipMaps", 1)) != 0,
                vertices: number("VertexCount", 3).clamp(0, 10_000_000) as u32,
                topology: match state("PrimitiveTopology").or(state("PrimitiveType")).map(word).as_deref() {
                    Some("POINTLIST") => Topology::Points,
                    Some("LINELIST") => Topology::Lines,
                    Some("LINESTRIP") => Topology::LineStrip,
                    Some("TRIANGLESTRIP") => Topology::TriangleStrip,
                    _ => Topology::Triangles,
                },
                mask: number("RenderTargetWriteMask", number("ColorWriteMask", 15)) as u32 & 15,
                blend: None,
                partial: false,
                reads: vec![],
            };
            if number("BlendEnable", number("BlendEnable0", 0)) != 0 {
                let factor = |k: &str, or: u32| match state(k).map(|e| (word(e), tree.int(e, &t.space))) {
                    Some((w, v)) => match (&*w, v) {
                        ("ZERO", _) | (_, Some(0)) => 0,
                        ("ONE", _) | (_, Some(1)) => 1,
                        ("SRCCOLOR", _) => 2,
                        ("INVSRCCOLOR", _) => 3,
                        ("DESTCOLOR", _) => 4,
                        ("INVDESTCOLOR", _) => 5,
                        ("SRCALPHA", _) => 6,
                        ("INVSRCALPHA", _) => 7,
                        ("DESTALPHA" | "DSTALPHA", _) => 8,
                        ("INVDESTALPHA" | "INVDSTALPHA", _) => 9,
                        _ => or,
                    },
                    None => or,
                };
                let op = |k: &str, or: u32| match state(k).map(word).as_deref() {
                    Some("ADD") => 0,
                    Some("SUBTRACT") => 1,
                    Some("REVSUBTRACT") => 2,
                    Some("MIN") => 3,
                    Some("MAX") => 4,
                    _ => or,
                };
                let (src, dst, o) = (factor("SrcBlend", 1), factor("DestBlend", 0), op("BlendOp", 0));
                pass.blend = Some([src, dst, o, factor("SrcBlendAlpha", src), factor("DestBlendAlpha", dst), op("BlendOpAlpha", o)]);
            }
            for n in 0..8 {
                let k = format!("RenderTarget{n}");
                let Some(e) = state(&k).or(if n == 0 { state("RenderTarget") } else { None }) else { continue };
                let Ex::Name(name) = &e.e else { continue };
                let g = tree.global(name, &t.space).and_then(|g| textures.get(&g)).ok_or_else(|| format!("{}({}): {name} isn't a texture", e.file, e.line))?;
                fx.textures[*g].drawn = true;
                pass.targets.push(*g);
            }
            let func = |k: &str| {
                state(k).map(|e| match &e.e {
                    Ex::Name(n) => Ok((n.clone(), vec![])),
                    Ex::Call(n, a) => Ok((n.clone(), a.clone())),
                    _ => Err(format!("{}({}): {k} needs a function", e.file, e.line)),
                })
            };
            let mut read = |list: &[usize]| {
                for r in list {
                    if let Some(t) = textures.get(r) && !pass.reads.contains(t) {
                        pass.reads.push(*t);
                    }
                }
            };
            if let Some(cs) = func("ComputeShader") {
                let (name, size) = cs?;
                let f = consts::candidates(&name, &t.space).iter().find_map(|c| tree.funcs.get(c)).ok_or_else(|| format!("{name} isn't defined"))?[0];
                let size = if size.is_empty() { tree.list[f].threads.clone().unwrap_or_default() } else { size };
                let mut threads = [1; 3];
                for (a, b) in threads.iter_mut().zip(&size) {
                    *a = tree.int(b, &t.space).unwrap_or(1).max(1) as u32;
                }
                let e = Gen::new(tree, Stage::Compute, &mut shared).entry(&name, &t.space, threads, &mut vec![])?;
                read(&e.reads);
                pass.groups = ["DispatchSizeX", "DispatchSizeY", "DispatchSizeZ"].map(|k| number(k, 1).max(1) as u32);
                waiting.push(((fx.techniques.len(), passes.len()), Stage::Compute, e.source));
                passes.push(pass);
                continue;
            }
            let vs = func("VertexShader").ok_or_else(|| format!("{}: a pass has no vertex shader", t.name))??.0;
            let ps = func("PixelShader").transpose()?.map(|p| p.0);
            // Many passes share their shaders; the first one's are used again.
            let key = (t.space.path.clone(), vs.clone(), ps.clone());
            let mut passed = vec![];
            let v = Gen::new(tree, Stage::Vertex, &mut shared).entry(&vs, &t.space, [1; 3], &mut passed)?;
            read(&v.reads);
            let here = (fx.techniques.len(), passes.len());
            if let Some(ps) = &ps {
                let e = Gen::new(tree, Stage::Pixel, &mut shared).entry(ps, &t.space, [1; 3], &mut passed)?;
                read(&e.reads);
                pass.partial = e.discards;
                if !cache.contains_key(&key) {
                    waiting.push((here, Stage::Pixel, e.source));
                }
            }
            if !cache.contains_key(&key) {
                waiting.push((here, Stage::Vertex, v.source));
                cache.insert(key.clone(), here);
            }
            pass.partial |= pass.blend.is_some() || pass.mask != 15 || pass.vertices != 3 || pass.topology != Topology::Triangles;
            passes.push(pass);
            if cache[&key] != here {
                waiting.push((here, Stage::Compute, format!("same {} {}", cache[&key].0, cache[&key].1)));
            }
        }
        fx.techniques.push(Technique { name: t.name.to_string(), notes: notes(tree, &t.notes), passes });
    }

    fx.slots = shared.slot_count.max(1);
    for ((t, p), stage, source) in waiting {
        if let Some(from) = source.strip_prefix("same ") {
            let (a, b) = from.split_once(' ').unwrap();
            let from = &fx.techniques[a.parse::<usize>().unwrap()].passes[b.parse::<usize>().unwrap()];
            let (v, x) = (from.vertex.clone(), from.pixel.clone());
            let to = &mut fx.techniques[t].passes[p];
            (to.vertex, to.pixel) = (v, x);
            continue;
        }
        let source = source.replacen("SLOTS", &fx.slots.to_string(), 1);
        let points = stage == Stage::Vertex && fx.techniques[t].passes[p].topology == Topology::Points;
        let code = spirv(&source, points).map_err(|m| format!("{}: {m}", fx.techniques[t].name))?;
        let to = &mut fx.techniques[t].passes[p];
        match stage {
            Stage::Vertex => to.vertex = code,
            Stage::Pixel => to.pixel = code,
            Stage::Compute => to.compute = code,
        }
    }
    fx.images = shared.images.iter().map(|(g, s)| textures.get(g).map(|t| (*t, *s)).ok_or("a sampler of something else")).collect::<Result<_, _>>()?;
    fx.samplers = shared.samplers;
    for g in &shared.storages {
        let Global::Object { props, space, .. } = &tree.all[*g].1 else { unreachable!() };
        let t = props.iter().find(|p| p.0.eq_ignore_ascii_case("Texture")).and_then(|p| match &p.1.e {
            Ex::Name(n) => tree.global(n, space),
            _ => None,
        });
        let t = *t.and_then(|t| textures.get(&t)).ok_or("a storage without a texture")?;
        fx.textures[t].stored = true;
        fx.storages.push(t);
    }

    for (i, (name, g)) in tree.all.iter().enumerate() {
        let Global::Var { var, space, store: Store::Uniform, notes: n } = g else { continue };
        if !matches!(var.ty.kind, Kind::Num(_)) {
            continue;
        }
        let array = var.sizes.first().map(|s| s.as_ref().and_then(|e| tree.int(e, space)).unwrap_or(1) as u32);
        let start = match (&var.init, array) {
            (Some(e), None) => tree.eval(e, space).and_then(|v| consts::convert(v, &var.ty)),
            _ => None,
        };
        fx.uniforms.push(Uniform {
            name: name.to_string(),
            base: var.ty.base(),
            rows: var.ty.rows,
            cols: var.ty.cols,
            array,
            notes: notes(tree, n),
            start: start.unwrap_or_else(|| vec![0.0; var.ty.size() as usize]),
            slot: shared.slots.get(&i).copied(),
        });
    }
    Ok(fx)
}

fn spirv(source: &str, points: bool) -> Res<Vec<u32>> {
    use naga::{back::spv, valid};
    if std::env::var_os("RUVAI_FX_DUMP").is_some() {
        eprintln!("{source}");
    }
    let module = naga::front::wgsl::parse_str(source).map_err(|e| shorten(&e.emit_to_string(source)))?;
    // Slopes in branches are the effect's own business, as they are elsewhere.
    let flags = valid::ValidationFlags::all() - valid::ValidationFlags::CONTROL_FLOW_UNIFORMITY;
    let info = valid::Validator::new(flags, valid::Capabilities::all()).validate(&module).map_err(|e| shorten(&e.emit_to_string(source)))?;
    let options = spv::Options {
        // `.fx` files have up as up.
        flags: spv::WriterFlags::ADJUST_COORDINATE_SPACE | if points { spv::WriterFlags::FORCE_POINT_SIZE } else { spv::WriterFlags::empty() },
        bounds_check_policies: naga::proc::BoundsCheckPolicies { image_load: naga::proc::BoundsCheckPolicy::ReadZeroSkipWrite, ..Default::default() },
        ..Default::default()
    };
    spv::write_vec(&module, &info, &options, None).map_err(|e| e.to_string())
}

fn shorten(m: &str) -> String {
    let m: Vec<_> = m.lines().filter(|l| !l.trim().is_empty()).take(8).map(str::trim).collect();
    m.join(" | ")
}

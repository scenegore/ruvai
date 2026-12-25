//! ReShade's preset files, and finding the shaders and pictures they name.

use super::insensitive;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preset {
    /// Techniques in the order they run, with their file if it's said.
    pub techniques: Vec<(String, Option<String>)>,
    pub defines: Vec<(String, String)>,
    /// By file name in lower case, then by the name of the value.
    pub values: BTreeMap<String, BTreeMap<String, String>>,
}

fn list(s: &str) -> impl Iterator<Item = &str> {
    s.split(',').map(str::trim).filter(|s| !s.is_empty())
}

fn defines(s: &str) -> Vec<(String, String)> {
    list(s).map(|d| d.split_once('=').map_or((d.into(), "1".into()), |(k, v)| (k.trim().into(), v.trim().into()))).collect()
}

impl Preset {
    pub fn parse(text: &str) -> Self {
        let mut p = Self::default();
        let mut section = String::new();
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = s.trim().to_ascii_lowercase();
                continue;
            }
            if line.starts_with(';') || line.starts_with("//") {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match (&*section, k) {
                ("", "Techniques") => {
                    p.techniques = list(v).map(|t| t.split_once('@').map_or((t.into(), None), |(n, f)| (n.into(), Some(f.into())))).collect();
                }
                ("", "PreprocessorDefinitions") => p.defines = defines(v),
                _ => {
                    p.values.entry(section.clone()).or_default().insert(k.into(), v.into());
                }
            }
        }
        p
    }

    pub fn defines_for(&self, file: &str) -> Vec<(String, String)> {
        let own = self.values.get(&file.to_ascii_lowercase()).and_then(|v| v.get("PreprocessorDefinitions")).map(|d| defines(d)).unwrap_or_default();
        self.defines.iter().cloned().chain(own).collect()
    }

    /// The numbers saved for a value.
    pub fn numbers(&self, file: &str, name: &str) -> Option<Vec<f64>> {
        let v = self.values.get(&file.to_ascii_lowercase())?;
        // Older presets leave the namespace out, some keep it.
        let v = v.get(name).or_else(|| v.get(name.rsplit("::").next()?))?;
        list(v)
            .map(|n| match n {
                "true" | "True" => Some(1.0),
                "false" | "False" => Some(0.0),
                n => n.parse().ok().filter(|v: &f64| v.is_finite()),
            })
            .collect()
    }

    /// What has to be compiled, as opposed to only set.
    pub fn same_shaders(&self, o: &Self) -> bool {
        let own = |p: &Self| -> Vec<_> { p.values.iter().filter_map(|(k, v)| Some((k.clone(), v.get("PreprocessorDefinitions")?.clone()))).collect() };
        self.techniques == o.techniques && self.defines == o.defines && own(self) == own(o)
    }
}

/// The files under a folder of shader packs.
#[derive(Default)]
pub struct Library {
    pub effects: Vec<PathBuf>,
    pub include: Vec<PathBuf>,
    pictures: Vec<PathBuf>,
}

impl Library {
    pub fn new(root: &Path) -> Self {
        let mut l = Self::default();
        l.walk(root, 0);
        l.effects.sort();
        l.pictures.sort();
        l.include.sort();
        // Folders higher up first: that's where the shared headers are.
        l.include.sort_by_key(|p| p.components().count());
        l
    }

    fn walk(&mut self, dir: &Path, depth: u32) {
        let mut headers = false;
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 8 && !e.file_name().to_string_lossy().starts_with('.') {
                    self.walk(&p, depth + 1);
                }
                continue;
            }
            match p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).as_deref() {
                Some("fx") => self.effects.push(p),
                Some("fxh") => headers = true,
                Some("png" | "jpg" | "jpeg" | "bmp" | "tga") => self.pictures.push(p),
                _ => {}
            }
        }
        if headers {
            self.include.push(dir.into());
        }
    }

    pub fn effect(&self, technique: &str, file: Option<&str>) -> Option<PathBuf> {
        if let Some(f) = file {
            let f = f.rsplit(['/', '\\']).next()?;
            return self.effects.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(f))).cloned();
        }
        // Old presets name no file: look for the one that has it.
        self.effects
            .iter()
            .find(|p| {
                let text = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                text.split_whitespace().zip(text.split_whitespace().skip(1)).any(|(a, b)| a == "technique" && b.split(['{', '<']).next() == Some(technique))
            })
            .cloned()
    }

    pub fn picture(&self, name: &str) -> Option<PathBuf> {
        let name = name.replace('\\', "/");
        let last = name.rsplit('/').next()?;
        let mut found = self.pictures.iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(last)));
        let first = found.clone().next()?;
        let parent = |p: &&PathBuf| p.ancestors().any(|a| insensitive(a, &name).as_ref() == Some(p));
        Some(found.find(parent).unwrap_or(first).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_as_reshade_writes_them() {
        let p = Preset::parse("PreprocessorDefinitions=A=1,B\nTechniques=LumaSharpen@LumaSharpen.fx,Old\nTechniqueSorting=x\n\n[LumaSharpen.fx]\nsharp_strength=0.65\nflag=true\nc=0.1,0.2,0.3\nPreprocessorDefinitions=Q=2\n");
        assert_eq!(p.techniques, [("LumaSharpen".into(), Some("LumaSharpen.fx".into())), ("Old".into(), None)]);
        assert_eq!(p.defines_for("lumasharpen.FX"), [("A".into(), "1".into()), ("B".into(), "1".into()), ("Q".into(), "2".into())]);
        assert_eq!(p.numbers("LumaSharpen.fx", "ns::c"), Some(vec![0.1, 0.2, 0.3]));
        assert_eq!(p.numbers("LumaSharpen.fx", "flag"), Some(vec![1.0]));
        assert_eq!(p.numbers("Other.fx", "flag"), None);
        let mut q = p.clone();
        q.values.get_mut("lumasharpen.fx").unwrap().insert("flag".into(), "0".into());
        assert!(p.same_shaders(&q));
        q.defines.clear();
        assert!(!p.same_shaders(&q));
    }
}

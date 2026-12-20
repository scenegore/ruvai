//! An APK's identity from its `AndroidManifest.xml`: package name and
//! version. The manifest is Android's binary XML (AXML): a string pool, then
//! element chunks whose attributes point into it. Only the `<manifest>`
//! element's attributes are read.

use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApkInfo {
    /// `package`, e.g. `com.roblox.client`.
    pub package: String,
    /// `android:versionName`, e.g. `2.750.2046` (empty in a split APK,
    /// which only carries the version code).
    pub version_name: String,
    /// `android:versionCode`.
    pub version_code: u32,
    /// `split`, e.g. `config.x86_64`, for a split APK.
    pub split: Option<String>,
}

/// Read an APK's package and version.
pub fn read(apk: &Path) -> Result<ApkInfo, String> {
    let f = std::fs::File::open(apk).map_err(|e| format!("can't open {}: {e}", apk.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("{} is not an APK: {e}", apk.display()))?;
    let mut entry = zip.by_name("AndroidManifest.xml").map_err(|_| format!("{} has no manifest", apk.display()))?;
    if entry.size() > 16 << 20 {
        return Err("the manifest is too large".into());
    }
    let mut b = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut b).map_err(|e| e.to_string())?;
    parse(&b)
}

const RES_XML: u16 = 0x0003;
const RES_STRING_POOL: u16 = 0x0001;
const RES_XML_START_ELEMENT: u16 = 0x0102;
const UTF8_FLAG: u32 = 0x100;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;

fn u16_at(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?))
}

/// The string pool's strings (UTF-8 or UTF-16).
fn strings(b: &[u8], chunk: usize) -> Option<Vec<String>> {
    let count = u32_at(b, chunk + 8)? as usize;
    let flags = u32_at(b, chunk + 16)?;
    let start = chunk + u32_at(b, chunk + 20)? as usize;
    let utf8 = flags & UTF8_FLAG != 0;
    let mut out = Vec::with_capacity(count.min(1 << 16));
    for i in 0..count {
        let mut p = start + u32_at(b, chunk + 28 + i * 4)? as usize;
        if utf8 {
            // The length in UTF-16 units (skipped), then in bytes: each one
            // byte, or two with the top bit set.
            p += if b.get(p)? & 0x80 != 0 { 2 } else { 1 };
            let hi = *b.get(p)? as usize;
            let (n, skip) = if hi & 0x80 != 0 { (((hi & 0x7f) << 8) | *b.get(p + 1)? as usize, 2) } else { (hi, 1) };
            p += skip;
            out.push(String::from_utf8_lossy(b.get(p..p + n)?).into_owned());
        } else {
            let hi = u16_at(b, p)? as usize;
            let (n, skip) = if hi & 0x8000 != 0 { (((hi & 0x7fff) << 16) | u16_at(b, p + 2)? as usize, 4) } else { (hi, 2) };
            p += skip;
            let units: Vec<u16> = (0..n).map(|k| u16_at(b, p + k * 2)).collect::<Option<_>>()?;
            out.push(String::from_utf16_lossy(&units));
        }
    }
    Some(out)
}

/// Parse a binary manifest.
pub fn parse(b: &[u8]) -> Result<ApkInfo, String> {
    let bad = || "the manifest isn't valid binary XML".to_string();
    if u16_at(b, 0) != Some(RES_XML) {
        return Err(bad());
    }
    let mut p = u16_at(b, 2).ok_or_else(bad)? as usize;
    let mut pool: Option<Vec<String>> = None;
    while p + 8 <= b.len() {
        let ty = u16_at(b, p).ok_or_else(bad)?;
        let size = u32_at(b, p + 4).ok_or_else(bad)? as usize;
        if size < 8 {
            return Err(bad());
        }
        match ty {
            RES_STRING_POOL if pool.is_none() => pool = Some(strings(b, p).ok_or_else(bad)?),
            RES_XML_START_ELEMENT => {
                let pool = pool.as_ref().ok_or_else(bad)?;
                let s = |i: u32| pool.get(i as usize).cloned();
                // Header (16) + ns, name, attributeStart(2), attributeSize(2), attributeCount(2).
                let ext = p + u16_at(b, p + 2).ok_or_else(bad)? as usize;
                if s(u32_at(b, ext + 4).ok_or_else(bad)?).as_deref() != Some("manifest") {
                    return Err("the manifest's first element isn't <manifest>".into());
                }
                let attr_start = ext + u16_at(b, ext + 8).ok_or_else(bad)? as usize;
                let attr_size = u16_at(b, ext + 10).ok_or_else(bad)? as usize;
                let count = u16_at(b, ext + 12).ok_or_else(bad)? as usize;
                let (mut package, mut name, mut code, mut split) = (None, None, None, None);
                for i in 0..count {
                    let a = attr_start + i * attr_size.max(20);
                    let key = s(u32_at(b, a + 4).ok_or_else(bad)?).unwrap_or_default();
                    let raw = u32_at(b, a + 8).ok_or_else(bad)?;
                    let ty = *b.get(a + 15).ok_or_else(bad)?;
                    let data = u32_at(b, a + 16).ok_or_else(bad)?;
                    let text = if raw != u32::MAX { s(raw) } else if ty == TYPE_STRING { s(data) } else { None };
                    match key.as_str() {
                        "package" => package = text,
                        "versionName" => name = text,
                        "split" => split = text,
                        "versionCode" if matches!(ty, TYPE_INT_DEC | TYPE_INT_HEX) => code = Some(data),
                        "versionCode" => code = text.and_then(|t| t.parse().ok()),
                        _ => {}
                    }
                }
                return Ok(ApkInfo {
                    package: package.ok_or("the manifest has no package")?,
                    version_name: name.unwrap_or_default(),
                    version_code: code.unwrap_or(0),
                    split,
                });
            }
            _ => {}
        }
        p += size;
    }
    Err(bad())
}

#[cfg(test)]
mod tests {
    /// Point `RUVAI_TEST_APK` at a Roblox base.apk to check against a real one.
    #[test]
    fn reads_a_real_manifest() {
        let Some(apk) = std::env::var_os("RUVAI_TEST_APK") else { return };
        let info = super::read(std::path::Path::new(&apk)).unwrap();
        assert_eq!(info.package, "com.roblox.client");
        // Splits carry only the version code.
        assert!(info.version_code > 0, "{info:?}");
        assert!(info.split.is_some() || info.version_name.starts_with("2."), "{info:?}");
        eprintln!("{info:?}");
    }
}

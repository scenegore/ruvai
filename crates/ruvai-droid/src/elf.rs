//! Minimal ELF64 little-endian reader: enough to list a shared library's
//! DT_NEEDED entries and count imported / exported dynamic symbols.

#[derive(Debug, Default, Clone)]
pub struct DynamicInfo {
    pub needed: Vec<String>,
    pub soname: Option<String>,
    pub imports: usize,
    pub exports: usize,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}
fn cstr(b: &[u8], o: usize) -> Option<String> {
    let s = b.get(o..)?;
    let end = s.iter().position(|&c| c == 0)?;
    Some(String::from_utf8_lossy(&s[..end]).into_owned())
}

struct Section {
    kind: u32,
    offset: u64,
    size: u64,
    link: u32,
    entsize: u64,
}

pub fn dynamic_info(b: &[u8]) -> Result<DynamicInfo, &'static str> {
    if b.get(0..4) != Some(b"\x7fELF") {
        return Err("not an ELF file");
    }
    if b.get(4) != Some(&2) || b.get(5) != Some(&1) {
        return Err("only 64-bit little-endian ELF is supported");
    }
    let shoff = u64_at(b, 0x28).ok_or("truncated")? as usize;
    let shentsize = u16_at(b, 0x3a).ok_or("truncated")? as usize;
    let shnum = u16_at(b, 0x3c).ok_or("truncated")? as usize;
    let mut sections = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let o = shoff + i * shentsize;
        sections.push(Section {
            kind: u32_at(b, o + 4).ok_or("truncated")?,
            offset: u64_at(b, o + 0x18).ok_or("truncated")?,
            size: u64_at(b, o + 0x20).ok_or("truncated")?,
            link: u32_at(b, o + 0x28).ok_or("truncated")?,
            entsize: u64_at(b, o + 0x38).ok_or("truncated")?,
        });
    }
    const SHT_DYNSYM: u32 = 11;
    const SHT_DYNAMIC: u32 = 6;
    let mut info = DynamicInfo::default();
    if let Some(dynsec) = sections.iter().find(|s| s.kind == SHT_DYNAMIC) {
        let strtab = sections.get(dynsec.link as usize).ok_or("bad link")?;
        let n = (dynsec.size / 16) as usize;
        for i in 0..n {
            let o = dynsec.offset as usize + i * 16;
            let tag = u64_at(b, o).ok_or("truncated")?;
            let val = u64_at(b, o + 8).ok_or("truncated")?;
            match tag {
                0 => break,
                1 => info.needed.extend(cstr(b, strtab.offset as usize + val as usize)),
                14 => info.soname = cstr(b, strtab.offset as usize + val as usize),
                _ => {}
            }
        }
    }
    if let Some(sym) = sections.iter().find(|s| s.kind == SHT_DYNSYM) {
        let ent = if sym.entsize == 0 { 24 } else { sym.entsize as usize };
        for i in 1..(sym.size as usize / ent) {
            let o = sym.offset as usize + i * ent;
            let shndx = u16_at(b, o + 6).ok_or("truncated")?;
            if shndx == 0 { info.imports += 1 } else { info.exports += 1 }
        }
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_own_libc() {
        // Any 64-bit host library will do; skip quietly if none is found.
        for p in ["/usr/lib64/libz.so.1", "/usr/lib/x86_64-linux-gnu/libz.so.1", "/usr/lib/libz.so.1"] {
            if let Ok(b) = std::fs::read(p) {
                let i = super::dynamic_info(&b).unwrap();
                assert!(i.needed.iter().any(|n| n.starts_with("libc")));
                return;
            }
        }
    }
}

//! Milestone 1: an ELF loader for Android x86_64 shared libraries.
//!
//! Loads a `.so` into this process the way Android's linker would: maps its
//! `PT_LOAD` segments, applies relocations (plain RELA tables and Android's
//! packed `APS2` format), resolves imported symbols through a resolver the
//! caller provides, and can run its constructors (`DT_INIT`, `init_array`)
//! and look up exports.
//!
//! Imports the resolver doesn't know are pointed at labelled stubs: calling
//! one prints which function was missing and aborts, so gaps show up by name
//! instead of as random crashes. Data imports get a zeroed block.
//!
//! Loading never runs the library's code; only [`Library::run_init`] and
//! calls through [`Library::sym`] do.

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

// ── ELF constants ───────────────────────────────────────────────────────────

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_TLS: u32 = 7;
const PT_GNU_RELRO: u32 = 0x6474_e552;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_PLTRELSZ: u64 = 2;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_STRSZ: u64 = 10;
const DT_INIT: u64 = 12;
const DT_SONAME: u64 = 14;
const DT_JMPREL: u64 = 23;
const DT_INIT_ARRAY: u64 = 25;
const DT_INIT_ARRAYSZ: u64 = 27;
const DT_HASH: u64 = 4;
const DT_GNU_HASH: u64 = 0x6fff_fef5;
const DT_ANDROID_RELA: u64 = 0x6000_0011;
const DT_ANDROID_RELASZ: u64 = 0x6000_0012;
const DT_RELR: u64 = 36;
const DT_RELRSZ: u64 = 35;
const DT_ANDROID_RELR: u64 = 0x6fff_e000;
const DT_ANDROID_RELRSZ: u64 = 0x6fff_e001;

pub const R_X86_64_NONE: u32 = 0;
pub const R_X86_64_64: u32 = 1;
pub const R_X86_64_GLOB_DAT: u32 = 6;
pub const R_X86_64_JUMP_SLOT: u32 = 7;
pub const R_X86_64_RELATIVE: u32 = 8;
pub const R_X86_64_DTPMOD64: u32 = 16;
pub const R_X86_64_DTPOFF64: u32 = 17;
pub const R_X86_64_TPOFF64: u32 = 18;
pub const R_X86_64_IRELATIVE: u32 = 37;

const STT_OBJECT: u8 = 1;
const STT_TLS: u8 = 6;
const SHN_UNDEF: u16 = 0;

#[derive(Debug)]
pub enum LoadError {
    Format(&'static str),
    Unsupported(String),
    Map(std::io::Error),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Format(s) => write!(f, "bad ELF: {s}"),
            LoadError::Unsupported(s) => write!(f, "unsupported: {s}"),
            LoadError::Map(e) => write!(f, "mapping failed: {e}"),
        }
    }
}
impl std::error::Error for LoadError {}

fn rd<const N: usize>(b: &[u8], o: usize) -> Result<[u8; N], LoadError> {
    b.get(o..o + N).and_then(|s| s.try_into().ok()).ok_or(LoadError::Format("truncated"))
}
fn u16_at(b: &[u8], o: usize) -> Result<u16, LoadError> {
    Ok(u16::from_le_bytes(rd(b, o)?))
}
fn u32_at(b: &[u8], o: usize) -> Result<u32, LoadError> {
    Ok(u32::from_le_bytes(rd(b, o)?))
}
fn u64_at(b: &[u8], o: usize) -> Result<u64, LoadError> {
    Ok(u64::from_le_bytes(rd(b, o)?))
}

#[derive(Clone, Copy, Debug)]
struct Phdr {
    kind: u32,
    flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
}

/// One relocation, already decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rela {
    pub offset: u64,
    pub kind: u32,
    pub sym: u32,
    pub addend: i64,
}

impl Rela {
    fn from_info(offset: u64, info: u64, addend: i64) -> Self {
        Rela { offset, kind: info as u32, sym: (info >> 32) as u32, addend }
    }
}

// ── Android packed relocations (APS2) ───────────────────────────────────────

fn sleb(b: &[u8], pos: &mut usize) -> Result<i64, LoadError> {
    let mut result: i64 = 0;
    let mut shift = 0u32;
    loop {
        let byte = *b.get(*pos).ok_or(LoadError::Format("truncated packed relocations"))?;
        *pos += 1;
        if shift < 64 {
            result |= ((byte & 0x7f) as i64) << shift;
        }
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                result |= -1i64 << shift;
            }
            return Ok(result);
        }
    }
}

/// Decode Android's `APS2` packed RELA format (as bionic's linker does).
pub fn decode_aps2(b: &[u8]) -> Result<Vec<Rela>, LoadError> {
    if b.get(0..4) != Some(b"APS2") {
        return Err(LoadError::Format("packed relocations without APS2 magic"));
    }
    const BY_INFO: i64 = 1;
    const BY_OFFSET_DELTA: i64 = 2;
    const BY_ADDEND: i64 = 4;
    const HAS_ADDEND: i64 = 8;
    let mut pos = 4;
    let count = sleb(b, &mut pos)?;
    let mut offset = sleb(b, &mut pos)? as u64;
    let mut info: u64 = 0;
    let mut addend: i64 = 0;
    let mut out = Vec::with_capacity(count.max(0) as usize);
    while (out.len() as i64) < count {
        let size = sleb(b, &mut pos)?;
        let flags = sleb(b, &mut pos)?;
        let delta = if flags & BY_OFFSET_DELTA != 0 { sleb(b, &mut pos)? } else { 0 };
        if flags & BY_INFO != 0 {
            info = sleb(b, &mut pos)? as u64;
        }
        if flags & HAS_ADDEND != 0 && flags & BY_ADDEND != 0 {
            addend = addend.wrapping_add(sleb(b, &mut pos)?);
        } else if flags & HAS_ADDEND == 0 {
            addend = 0;
        }
        for _ in 0..size {
            offset = if flags & BY_OFFSET_DELTA != 0 { offset.wrapping_add(delta as u64) } else { offset.wrapping_add(sleb(b, &mut pos)? as u64) };
            if flags & BY_INFO == 0 {
                info = sleb(b, &mut pos)? as u64;
            }
            if flags & HAS_ADDEND != 0 && flags & BY_ADDEND == 0 {
                addend = addend.wrapping_add(sleb(b, &mut pos)?);
            }
            out.push(Rela::from_info(offset, info, addend));
        }
    }
    Ok(out)
}

/// Decode a RELR table (relative relocations as a bitmap) into offsets.
pub fn decode_relr(words: &[u64]) -> Vec<u64> {
    let mut out = vec![];
    let mut base: u64 = 0;
    for &w in words {
        if w & 1 == 0 {
            out.push(w);
            base = w + 8;
        } else {
            let mut bits = w >> 1;
            let mut at = base;
            while bits != 0 {
                if bits & 1 != 0 {
                    out.push(at);
                }
                bits >>= 1;
                at += 8;
            }
            base += 63 * 8;
        }
    }
    out
}

// ── Parsing ─────────────────────────────────────────────────────────────────

/// Everything about a library that loading needs, read from the file only.
#[derive(Debug, Default)]
pub struct Parsed {
    phdrs: Vec<Phdr>,
    pub soname: Option<String>,
    pub needed: Vec<String>,
    pub relocs: Vec<Rela>,
    pub relr: Vec<u64>,
    /// Dynamic symbols: (name, value, size, type, is_undefined).
    pub symbols: Vec<Symbol>,
    init: Option<u64>,
    init_array: Option<(u64, u64)>,
    pub has_tls: bool,
    pub span: u64,
    /// Section name → (address, size), for `__start_X` / `__stop_X`.
    pub sections: HashMap<String, (u64, u64)>,
    /// Program headers' address once mapped (relative), and count.
    pub phdr_vaddr: Option<u64>,
    pub phnum: u16,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub value: u64,
    pub size: u64,
    pub kind: u8,
    pub undefined: bool,
    /// STB_WEAK: if nothing provides it, it's 0 (as every ELF linker does).
    pub weak: bool,
}

/// Translate a virtual address to a file offset via the PT_LOAD segments.
fn file_off(phdrs: &[Phdr], vaddr: u64) -> Result<usize, LoadError> {
    phdrs
        .iter()
        .filter(|p| p.kind == PT_LOAD)
        .find(|p| vaddr >= p.vaddr && vaddr < p.vaddr + p.filesz)
        .map(|p| (p.offset + (vaddr - p.vaddr)) as usize)
        .ok_or(LoadError::Format("address outside the file's segments"))
}

pub fn parse(b: &[u8]) -> Result<Parsed, LoadError> {
    if b.get(0..4) != Some(b"\x7fELF") {
        return Err(LoadError::Format("not an ELF file"));
    }
    if b[4] != 2 || b[5] != 1 {
        return Err(LoadError::Unsupported("only 64-bit little-endian ELF".into()));
    }
    if u16_at(b, 0x12)? != 62 {
        return Err(LoadError::Unsupported("only x86_64".into()));
    }
    if u16_at(b, 0x10)? != 3 {
        return Err(LoadError::Unsupported("not a shared library (ET_DYN)".into()));
    }
    let phoff = u64_at(b, 0x20)? as usize;
    let phentsize = u16_at(b, 0x36)? as usize;
    let phnum = u16_at(b, 0x38)? as usize;
    let mut phdrs = vec![];
    for i in 0..phnum {
        let o = phoff + i * phentsize;
        phdrs.push(Phdr {
            kind: u32_at(b, o)?,
            flags: u32_at(b, o + 4)?,
            offset: u64_at(b, o + 8)?,
            vaddr: u64_at(b, o + 16)?,
            filesz: u64_at(b, o + 32)?,
            memsz: u64_at(b, o + 40)?,
        });
    }
    let span = phdrs.iter().filter(|p| p.kind == PT_LOAD).map(|p| p.vaddr + p.memsz).max().ok_or(LoadError::Format("no PT_LOAD"))?;
    let mut out = Parsed { has_tls: phdrs.iter().any(|p| p.kind == PT_TLS), span, phnum: phnum as u16, ..Default::default() };
    out.phdr_vaddr = phdrs.iter().filter(|p| p.kind == PT_LOAD).find(|p| (phoff as u64) >= p.offset && (phoff as u64) < p.offset + p.filesz).map(|p| p.vaddr + phoff as u64 - p.offset);
    // Section headers (optional; only for __start_/__stop_ symbols).
    let shoff = u64_at(b, 0x28)? as usize;
    let shentsize = u16_at(b, 0x3a)? as usize;
    let shnum = u16_at(b, 0x3c)? as usize;
    let shstrndx = u16_at(b, 0x3e)? as usize;
    if shoff != 0 && shnum > 0 && shstrndx < shnum {
        let names = u64_at(b, shoff + shstrndx * shentsize + 0x18).unwrap_or(0) as usize;
        for i in 0..shnum {
            let o = shoff + i * shentsize;
            let (Ok(n), Ok(addr), Ok(size)) = (u32_at(b, o), u64_at(b, o + 0x10), u64_at(b, o + 0x20)) else { break };
            if let Some(rest) = b.get(names + n as usize..) {
                let end = rest.iter().position(|&c| c == 0).unwrap_or(0);
                let name = String::from_utf8_lossy(&rest[..end]).into_owned();
                if !name.is_empty() && addr != 0 {
                    out.sections.insert(name, (addr, size));
                }
            }
        }
    }
    let dynp = phdrs.iter().find(|p| p.kind == PT_DYNAMIC).ok_or(LoadError::Format("no PT_DYNAMIC"))?;
    let mut tags: Vec<(u64, u64)> = vec![];
    let mut o = dynp.offset as usize;
    loop {
        let (t, v) = (u64_at(b, o)?, u64_at(b, o + 8)?);
        if t == DT_NULL {
            break;
        }
        tags.push((t, v));
        o += 16;
    }
    let tag = |t: u64| tags.iter().find(|(k, _)| *k == t).map(|(_, v)| *v);
    let strtab = file_off(&phdrs, tag(DT_STRTAB).ok_or(LoadError::Format("no DT_STRTAB"))?)?;
    let strsz = tag(DT_STRSZ).unwrap_or(0) as usize;
    let name_at = |off: u64| -> String {
        let s = &b[(strtab + off as usize).min(b.len())..(strtab + strsz).min(b.len())];
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf8_lossy(&s[..end]).into_owned()
    };
    out.soname = tag(DT_SONAME).map(name_at);
    out.needed = tags.iter().filter(|(k, _)| *k == DT_NEEDED).map(|(_, v)| name_at(*v)).collect();

    // Symbol count: from DT_HASH's nchain, or by walking DT_GNU_HASH.
    let symtab = file_off(&phdrs, tag(DT_SYMTAB).ok_or(LoadError::Format("no DT_SYMTAB"))?)?;
    let nsyms = if let Some(h) = tag(DT_HASH) {
        u32_at(b, file_off(&phdrs, h)? + 4)? as usize
    } else if let Some(h) = tag(DT_GNU_HASH) {
        let h = file_off(&phdrs, h)?;
        let nbuckets = u32_at(b, h)? as usize;
        let symoffset = u32_at(b, h + 4)? as usize;
        let bloom = u32_at(b, h + 8)? as usize;
        let buckets = h + 16 + bloom * 8;
        let chains = buckets + nbuckets * 4;
        let mut last = 0usize;
        for i in 0..nbuckets {
            last = last.max(u32_at(b, buckets + i * 4)? as usize);
        }
        if last < symoffset {
            symoffset
        } else {
            while u32_at(b, chains + (last - symoffset) * 4)? & 1 == 0 {
                last += 1;
            }
            last + 1
        }
    } else {
        return Err(LoadError::Format("no symbol hash table"));
    };
    for i in 0..nsyms {
        let s = symtab + i * 24;
        out.symbols.push(Symbol {
            name: name_at(u32_at(b, s)? as u64),
            kind: b[s + 4] & 0xf,
            weak: b[s + 4] >> 4 == 2,
            undefined: u16_at(b, s + 6)? == SHN_UNDEF,
            value: u64_at(b, s + 8)?,
            size: u64_at(b, s + 16)?,
        });
    }

    // Relocations: plain RELA, PLT, Android packed, RELR.
    let read_rela = |at: u64, size: u64| -> Result<Vec<Rela>, LoadError> {
        let o = file_off(&phdrs, at)?;
        (0..size as usize / 24).map(|i| Ok(Rela::from_info(u64_at(b, o + i * 24)?, u64_at(b, o + i * 24 + 8)?, u64_at(b, o + i * 24 + 16)? as i64))).collect()
    };
    if let (Some(a), Some(s)) = (tag(DT_RELA), tag(DT_RELASZ)) {
        out.relocs.extend(read_rela(a, s)?);
    }
    if let (Some(a), Some(s)) = (tag(DT_ANDROID_RELA), tag(DT_ANDROID_RELASZ)) {
        let o = file_off(&phdrs, a)?;
        out.relocs.extend(decode_aps2(b.get(o..o + s as usize).ok_or(LoadError::Format("truncated packed relocations"))?)?);
    }
    if let (Some(a), Some(s)) = (tag(DT_JMPREL), tag(DT_PLTRELSZ)) {
        out.relocs.extend(read_rela(a, s)?);
    }
    for (at, sz) in [(DT_RELR, DT_RELRSZ), (DT_ANDROID_RELR, DT_ANDROID_RELRSZ)] {
        if let (Some(a), Some(s)) = (tag(at), tag(sz)) {
            let o = file_off(&phdrs, a)?;
            let words: Vec<u64> = (0..s as usize / 8).map(|i| u64_at(b, o + i * 8)).collect::<Result<_, _>>()?;
            out.relr.extend(decode_relr(&words));
        }
    }
    out.init = tag(DT_INIT).filter(|v| *v != 0);
    out.init_array = tag(DT_INIT_ARRAY).zip(tag(DT_INIT_ARRAYSZ));
    out.phdrs = phdrs;
    Ok(out)
}

// ── Stubs for missing imports ───────────────────────────────────────────────

fn stub_names() -> &'static Mutex<Vec<String>> {
    static NAMES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    NAMES.get_or_init(Default::default)
}

extern "C" fn missing_import(index: u32) -> ! {
    let name = stub_names().lock().ok().and_then(|n| n.get(index as usize).cloned()).unwrap_or_else(|| format!("#{index}"));
    eprintln!("ruvai-droid: the library called `{name}`, which the runtime doesn't provide yet");
    std::process::abort();
}

/// Executable stubs: `mov edi, index; movabs rax, missing_import; jmp rax`.
struct StubPage {
    base: *mut u8,
    len: usize,
}

unsafe impl Send for StubPage {}
unsafe impl Sync for StubPage {}

impl StubPage {
    fn new(names: &[String]) -> Result<Self, LoadError> {
        const STUB: usize = 32;
        let len = (names.len().max(1) * STUB).next_multiple_of(4096);
        let base = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if base == libc::MAP_FAILED {
            return Err(LoadError::Map(std::io::Error::last_os_error()));
        }
        let base = base as *mut u8;
        let mut reg = stub_names().lock().unwrap();
        for (i, n) in names.iter().enumerate() {
            let idx = reg.len() as u32;
            reg.push(n.clone());
            let mut code = [0xCCu8; STUB];
            code[0] = 0xBF;
            code[1..5].copy_from_slice(&idx.to_le_bytes());
            code[5] = 0x48;
            code[6] = 0xB8;
            code[7..15].copy_from_slice(&(missing_import as *const () as usize as u64).to_le_bytes());
            code[15] = 0xFF;
            code[16] = 0xE0;
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), base.add(i * STUB), STUB) };
        }
        if unsafe { libc::mprotect(base as *mut c_void, len, libc::PROT_READ | libc::PROT_EXEC) } != 0 {
            return Err(LoadError::Map(std::io::Error::last_os_error()));
        }
        Ok(StubPage { base, len })
    }
    fn addr(&self, i: usize) -> u64 {
        self.base as u64 + (i * 32) as u64
    }
}

impl Drop for StubPage {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.base as *mut c_void, self.len) };
    }
}

// ── Loading ─────────────────────────────────────────────────────────────────

/// What loading did, for reports and tests.
#[derive(Debug, Default, Clone)]
pub struct LoadReport {
    pub base: u64,
    pub span: u64,
    pub relocations: BTreeMap<u32, usize>,
    pub relr: usize,
    /// Imports the resolver provided.
    pub resolved: usize,
    /// Function imports pointed at labelled stubs.
    pub stubbed: Vec<String>,
    /// Data imports given a zeroed block.
    pub data_stubbed: Vec<String>,
    /// Weak imports nobody provides (0, like the Android linker).
    pub weak_null: Vec<String>,
    pub init_functions: usize,
}

/// A loaded library. Unmapped on drop.
pub struct Library {
    pub phdr: u64,
    pub phnum: u16,
    base: *mut u8,
    span: usize,
    exports: HashMap<String, u64>,
    init: Vec<u64>,
    _stubs: Option<StubPage>,
    _data: Vec<Box<[u64; 32]>>,
    pub report: LoadReport,
}

unsafe impl Send for Library {}

impl Library {
    /// Map and relocate `bytes`. `resolve` maps an imported name to an
    /// address (None → stub). Nothing in the library runs.
    pub fn load(bytes: &[u8], mut resolve: impl FnMut(&str) -> Option<u64>) -> Result<Library, LoadError> {
        let parsed = parse(bytes)?;
        if parsed.has_tls {
            return Err(LoadError::Unsupported("libraries with thread-local storage (PT_TLS) aren't handled yet".into()));
        }
        let span = parsed.span.next_multiple_of(4096) as usize;
        // Reserve the whole range, then fill it.
        let base = unsafe { libc::mmap(std::ptr::null_mut(), span, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if base == libc::MAP_FAILED {
            return Err(LoadError::Map(std::io::Error::last_os_error()));
        }
        let base = base as *mut u8;
        let mut lib = Library { phdr: parsed.phdr_vaddr.map(|v| base as u64 + v).unwrap_or(0), phnum: parsed.phnum, base, span, exports: HashMap::new(), init: vec![], _stubs: None, _data: vec![], report: LoadReport { base: base as u64, span: span as u64, ..Default::default() } };
        for p in parsed.phdrs.iter().filter(|p| p.kind == PT_LOAD) {
            let src = bytes.get(p.offset as usize..(p.offset + p.filesz) as usize).ok_or(LoadError::Format("segment past end of file"))?;
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), base.add(p.vaddr as usize), src.len()) };
        }
        let b = base as u64;

        // Resolve symbols that relocations use.
        let mut addr_of: HashMap<u32, u64> = HashMap::new();
        let mut want_stub: Vec<(u32, String)> = vec![];
        let used: std::collections::BTreeSet<u32> = parsed.relocs.iter().map(|r| r.sym).filter(|s| *s != 0).collect();
        for &si in &used {
            let s = parsed.symbols.get(si as usize).ok_or(LoadError::Format("relocation refers past the symbol table"))?;
            if !s.undefined {
                addr_of.insert(si, b + s.value);
                continue;
            }
            // Linker-made section bounds: __start_X / __stop_X.
            let bound = s.name.strip_prefix("__start_").and_then(|x| parsed.sections.get(x)).map(|(a, _)| b + a).or_else(|| s.name.strip_prefix("__stop_").and_then(|x| parsed.sections.get(x)).map(|(a, z)| b + a + z));
            if let Some(a) = bound {
                addr_of.insert(si, a);
                continue;
            }
            match resolve(&s.name) {
                Some(a) => {
                    lib.report.resolved += 1;
                    addr_of.insert(si, a);
                }
                None if s.weak => {
                    addr_of.insert(si, 0);
                    lib.report.weak_null.push(s.name.clone());
                }
                None if s.kind == STT_OBJECT => {
                    let block = Box::new([0u64; 32]);
                    addr_of.insert(si, block.as_ptr() as u64);
                    lib._data.push(block);
                    lib.report.data_stubbed.push(s.name.clone());
                }
                None if s.kind == STT_TLS => return Err(LoadError::Unsupported(format!("thread-local import {}", s.name))),
                None => want_stub.push((si, s.name.clone())),
            }
        }
        if !want_stub.is_empty() {
            let names: Vec<String> = want_stub.iter().map(|(_, n)| n.clone()).collect();
            let page = StubPage::new(&names)?;
            for (i, (si, _)) in want_stub.iter().enumerate() {
                addr_of.insert(*si, page.addr(i));
            }
            lib.report.stubbed = names;
            lib._stubs = Some(page);
        }

        // Apply.
        let in_range = |off: u64| (off as usize).checked_add(8).is_some_and(|e| e <= span);
        let mut irelative = vec![];
        for r in &parsed.relocs {
            *lib.report.relocations.entry(r.kind).or_default() += 1;
            if !in_range(r.offset) {
                return Err(LoadError::Format("relocation outside the library"));
            }
            let s = || addr_of.get(&r.sym).copied().unwrap_or(0);
            let value = match r.kind {
                R_X86_64_NONE => continue,
                R_X86_64_RELATIVE => b.wrapping_add(r.addend as u64),
                R_X86_64_64 => s().wrapping_add(r.addend as u64),
                R_X86_64_GLOB_DAT | R_X86_64_JUMP_SLOT => s(),
                R_X86_64_IRELATIVE => {
                    irelative.push(*r);
                    continue;
                }
                R_X86_64_DTPMOD64 | R_X86_64_DTPOFF64 | R_X86_64_TPOFF64 => return Err(LoadError::Unsupported("TLS relocations".into())),
                k => return Err(LoadError::Unsupported(format!("relocation type {k}"))),
            };
            unsafe { (base.add(r.offset as usize) as *mut u64).write_unaligned(value) };
        }
        for &off in &parsed.relr {
            if !in_range(off) {
                return Err(LoadError::Format("RELR relocation outside the library"));
            }
            unsafe {
                let p = base.add(off as usize) as *mut u64;
                p.write_unaligned(p.read_unaligned().wrapping_add(b));
            }
        }
        lib.report.relr = parsed.relr.len();
        if !irelative.is_empty() {
            return Err(LoadError::Unsupported(format!("{} IRELATIVE relocations (ifuncs)", irelative.len())));
        }

        // Final protections: code read+exec, RELRO read-only, data read+write.
        let page = |x: u64| x & !4095;
        for p in parsed.phdrs.iter().filter(|p| p.kind == PT_LOAD) {
            let mut prot = 0;
            if p.flags & PF_R != 0 {
                prot |= libc::PROT_READ;
            }
            if p.flags & PF_W != 0 {
                prot |= libc::PROT_WRITE;
            }
            if p.flags & PF_X != 0 {
                prot |= libc::PROT_EXEC;
            }
            let start = page(p.vaddr);
            let end = (p.vaddr + p.memsz).next_multiple_of(4096);
            unsafe { libc::mprotect(base.add(start as usize) as *mut c_void, (end - start) as usize, prot) };
        }
        for p in parsed.phdrs.iter().filter(|p| p.kind == PT_GNU_RELRO) {
            let start = page(p.vaddr);
            let end = page(p.vaddr + p.memsz);
            if end > start {
                unsafe { libc::mprotect(base.add(start as usize) as *mut c_void, (end - start) as usize, libc::PROT_READ) };
            }
        }

        // Exports and constructors.
        for s in parsed.symbols.iter().filter(|s| !s.undefined && !s.name.is_empty() && s.value != 0) {
            lib.exports.insert(s.name.clone(), b + s.value);
        }
        if let Some(i) = parsed.init {
            lib.init.push(b + i);
        }
        if let Some((at, size)) = parsed.init_array {
            for k in 0..size / 8 {
                let f = unsafe { (base.add((at + k * 8) as usize) as *const u64).read_unaligned() };
                if f != 0 && f != u64::MAX {
                    lib.init.push(f);
                }
            }
        }
        lib.report.init_functions = lib.init.len();
        Ok(lib)
    }

    pub fn base(&self) -> u64 {
        self.base as u64
    }

    /// Address of an exported symbol.
    pub fn sym(&self, name: &str) -> Option<u64> {
        self.exports.get(name).copied()
    }

    /// Load, then make the library visible to the engine's dlopen/dlsym and
    /// to C++ exception unwinding (dl_iterate_phdr). Uses the bionic shim.
    /// Android never unloads these (exit handlers point into them), so the
    /// library stays mapped for the life of the process.
    pub fn load_android(name: &str, bytes: &[u8]) -> Result<&'static Library, LoadError> {
        let lib = Library::load(bytes, crate::bionic::resolve)?;
        crate::bionic::register(crate::bionic::Loaded {
            name: std::ffi::CString::new(name).unwrap_or_default(),
            base: lib.base(),
            span: lib.span as u64,
            phdr: lib.phdr,
            phnum: lib.phnum,
            exports: lib.exports.clone(),
        });
        Ok(Box::leak(Box::new(lib)))
    }

    /// Constructors in the order the linker runs them.
    pub fn init_functions(&self) -> &[u64] {
        &self.init
    }

    /// Run `DT_INIT` then `init_array`, as the Android linker does.
    ///
    /// # Safety
    /// Runs the library's own code. Its imports must be real functions (or
    /// it will hit a stub and abort).
    pub unsafe fn run_init(&self) {
        for &f in &self.init {
            let f: extern "C" fn() = unsafe { std::mem::transmute(f as usize) };
            f();
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.base as *mut c_void, self.span) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc_sleb(mut v: i64, out: &mut Vec<u8>) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
            out.push(if done { byte } else { byte | 0x80 });
            if done {
                break;
            }
        }
    }

    #[test]
    fn sleb_roundtrip() {
        for v in [0i64, 1, -1, 63, 64, -64, -65, 300, -300, i64::MAX / 3, i64::MIN / 5] {
            let mut b = vec![];
            enc_sleb(v, &mut b);
            let mut pos = 0;
            assert_eq!(sleb(&b, &mut pos).unwrap(), v);
            assert_eq!(pos, b.len());
        }
    }

    #[test]
    fn aps2_groups() {
        // Two groups: 3 RELATIVE relocs 8 bytes apart with addends grouped
        // per reloc, then 2 JUMP_SLOTs with explicit offsets and no addend.
        let mut b = b"APS2".to_vec();
        enc_sleb(5, &mut b); // count
        enc_sleb(0x1000, &mut b); // initial offset
        enc_sleb(3, &mut b); // group size
        enc_sleb(1 | 2 | 8, &mut b); // by info, by offset delta, has addend
        enc_sleb(8, &mut b); // offset delta
        enc_sleb(R_X86_64_RELATIVE as i64, &mut b); // info
        for a in [0x10, 0x10, -0x8] {
            enc_sleb(a, &mut b);
        }
        enc_sleb(2, &mut b);
        enc_sleb(1, &mut b); // by info only, no addend
        enc_sleb(((5i64) << 32) | R_X86_64_JUMP_SLOT as i64, &mut b);
        enc_sleb(0x100, &mut b);
        enc_sleb(0x8, &mut b);
        let r = decode_aps2(&b).unwrap();
        let want = [
            Rela { offset: 0x1008, kind: R_X86_64_RELATIVE, sym: 0, addend: 0x10 },
            Rela { offset: 0x1010, kind: R_X86_64_RELATIVE, sym: 0, addend: 0x20 },
            Rela { offset: 0x1018, kind: R_X86_64_RELATIVE, sym: 0, addend: 0x18 },
            Rela { offset: 0x1118, kind: R_X86_64_JUMP_SLOT, sym: 5, addend: 0 },
            Rela { offset: 0x1120, kind: R_X86_64_JUMP_SLOT, sym: 5, addend: 0 },
        ];
        assert_eq!(r, want);
    }

    #[test]
    fn relr_bitmap() {
        // Address 0x1000, then a bitmap marking the 1st and 3rd words after it.
        let r = decode_relr(&[0x1000, (0b101 << 1) | 1]);
        assert_eq!(r, vec![0x1000, 0x1008, 0x1018]);
    }

    static HOST_VALUE: i32 = 7;
    extern "C" fn host_add(a: i32, b: i32) -> i32 {
        a + b
    }

    /// Build a tiny shared library with the host compiler (no libc), load it
    /// with our loader, run its constructor and call into it.
    #[test]
    fn loads_and_runs_a_library() {
        let dir = std::env::temp_dir().join(format!("ruvai-droid-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("t.c");
        std::fs::write(
            &src,
            r#"
            extern int host_add(int, int);
            extern const int host_value;
            static int counter;
            int *ptr_to_counter = &counter;                 /* R_X86_64_RELATIVE */
            __attribute__((constructor)) static void init(void) { counter = 41; }
            int get_counter(void) { return *ptr_to_counter + 1; }
            int call_host(int a) { return host_add(a, host_value); }   /* JUMP_SLOT/GLOB_DAT */
            int call_missing(void);
            int uses_missing(int go) { return go ? call_missing() : 3; }
            "#,
        )
        .unwrap();
        let so = dir.join("t.so");
        let ok = std::process::Command::new("cc")
            .args(["-shared", "-fPIC", "-nostdlib", "-O1", "-Wl,-z,now", "-o"])
            .arg(&so)
            .arg(&src)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("no C compiler; skipping");
            return;
        }
        let bytes = std::fs::read(&so).unwrap();
        let lib = Library::load(&bytes, |name| match name {
            "host_add" => Some(host_add as *const () as usize as u64),
            "host_value" => Some(&HOST_VALUE as *const i32 as u64),
            _ => None,
        })
        .unwrap();
        assert_eq!(lib.report.stubbed, vec!["call_missing".to_string()]);
        assert!(lib.report.init_functions >= 1);
        unsafe { lib.run_init() };
        let get: extern "C" fn() -> i32 = unsafe { std::mem::transmute(lib.sym("get_counter").unwrap() as usize) };
        let call: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(lib.sym("call_host").unwrap() as usize) };
        let uses: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(lib.sym("uses_missing").unwrap() as usize) };
        assert_eq!(get(), 42);
        assert_eq!(call(5), 12);
        assert_eq!(uses(0), 3); // the stub is only hit when actually called
        let _ = std::fs::remove_dir_all(&dir);
    }
}

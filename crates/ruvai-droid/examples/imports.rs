//! cargo run -p ruvai-droid --example imports -- <lib.so>
//! Sorts a library's imports by what the host already provides. Runs nothing.
use std::ffi::CString;
fn main() {
    let path = std::env::args().nth(1).expect("path to a .so");
    let bytes = std::fs::read(&path).unwrap();
    let parsed = ruvai_droid::loader::parse(&bytes).unwrap();
    let host = ["libc.so.6", "libm.so.6", "libEGL.so.1", "libGLESv2.so.2"];
    let handles: Vec<_> = host.iter().map(|h| unsafe { libc::dlopen(CString::new(*h).unwrap().as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }).collect();
    let mut by: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    let mut seen = std::collections::BTreeSet::new();
    for s in parsed.symbols.iter().filter(|s| s.undefined && !s.name.is_empty()) {
        if !seen.insert(s.name.clone()) { continue; }
        let c = CString::new(s.name.clone()).unwrap();
        let found = host.iter().zip(&handles).find(|(_, h)| !h.is_null() && !unsafe { libc::dlsym(**h, c.as_ptr()) }.is_null()).map(|(n, _)| *n);
        by.entry(found.unwrap_or("ANDROID-ONLY")).or_default().push(s.name.clone());
    }
    for (k, v) in &by {
        println!("== {k}: {}", v.len());
        println!("{}", v.join(" "));
    }
}

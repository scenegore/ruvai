//! cargo run -p ruvai-droid --example load_so -- <lib.so>
//! Maps and relocates a library with every import stubbed and reports what
//! happened. Never runs the library's code (no constructors, no calls).
fn main() {
    let path = std::env::args().nth(1).expect("path to a .so");
    let bytes = std::fs::read(&path).expect("read");
    let t = std::time::Instant::now();
    match ruvai_droid::loader::Library::load(&bytes, |_| None) {
        Ok(lib) => {
            let r = &lib.report;
            println!("{path}: loaded at {:#x}, {} MB mapped, in {:?}", r.base, r.span / 1_048_576, t.elapsed());
            for (k, n) in &r.relocations {
                let name = match *k {
                    1 => "64",
                    6 => "GLOB_DAT",
                    7 => "JUMP_SLOT",
                    8 => "RELATIVE",
                    _ => "other",
                };
                println!("  relocations {name:>9} ({k}): {n}");
            }
            println!("  RELR relocations: {}", r.relr);
            println!("  imports stubbed: {} functions, {} data", r.stubbed.len(), r.data_stubbed.len());
            println!("  data imports: {:?}", r.data_stubbed);
            println!("  constructors waiting to run: {}", r.init_functions);
            println!("  JNI_OnLoad exported: {}", lib.sym("JNI_OnLoad").is_some());
        }
        Err(e) => println!("{path}: {e}"),
    }
}

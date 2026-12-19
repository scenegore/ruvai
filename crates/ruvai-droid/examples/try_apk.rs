//! cargo run -p ruvai-droid --example try_apk -- <apk>...
//! Inspects the Roblox APK(s) and reports how far the runtime gets.
fn main() {
    let p = ruvai_droid::probe();
    println!("runtime: {}\n", p.summary);
    for a in std::env::args().skip(1) {
        match ruvai_droid::inspect_apk(std::path::Path::new(&a)) {
            Ok(r) => {
                println!("{a}: {} entries, ABIs {:?}", r.entries, r.abis);
                for l in &r.libs {
                    println!("  {} ({} MB) imports {} exports {}\n    needs {:?}", l.path, l.size / 1_048_576, l.imports, l.exports, l.needed);
                }
            }
            Err(e) => println!("{a}: {e}"),
        }
    }
    println!("\nmissing before a game can start: {}", p.steps_missing.join(", "));
}

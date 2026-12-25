//! Compile `.fx` files and say how each went: `fxcheck <folder or file>...`

use ruvai_fx::reshade::{self, Setting};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn find(p: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            find(&e.path(), ext, out);
        }
    } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
        out.push(p.into());
    }
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (mut files, mut headers) = (vec![], vec![]);
    for a in &args {
        find(a, "fx", &mut files);
        find(a, "fxh", &mut headers);
    }
    files.sort();
    let mut include: Vec<PathBuf> = headers.iter().filter_map(|h| h.parent().map(Into::into)).collect();
    include.sort();
    include.dedup();
    // Shared headers last, so a pack's own come first.
    let setting = Setting { width: 1920, height: 1080, reversed: true, vendor: 0x1002, device: 0x67ef, defines: vec![], include };
    let (next, good) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..4 {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(s, || {
                    while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let start = std::time::Instant::now();
                        let r = std::panic::catch_unwind(|| reshade::compile(f, &setting, None));
                        let name = f.file_name().unwrap().to_string_lossy();
                        match r {
                            Ok(Ok(fx)) => {
                                good.fetch_add(1, Ordering::Relaxed);
                                println!("ok   {name}: {} techniques, {} passes, {} settings, {:.1?}", fx.techniques.len(), fx.techniques.iter().map(|t| t.passes.len()).sum::<usize>(), fx.uniforms.len(), start.elapsed());
                            }
                            Ok(Err(e)) => println!("FAIL {name}: {e}"),
                            Err(_) => println!("FAIL {name}: PANIC"),
                        }
                    }
                })
                .unwrap();
        }
    });
    println!("{} of {} compile", good.into_inner(), files.len());
}

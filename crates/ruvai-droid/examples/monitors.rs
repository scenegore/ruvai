//! Print the displays the game can open on.
fn main() {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    for m in ruvai_droid::window::monitors() {
        println!("{m:?}");
    }
}

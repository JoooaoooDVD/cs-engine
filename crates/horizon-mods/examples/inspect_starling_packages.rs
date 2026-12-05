//! Test the CS package readers against locally downloaded Starling releases.
//! This only inspects packages; it never installs, builds or executes them.
use std::path::Path;
fn main() {
    for arg in std::env::args().skip(1) {
        let path = Path::new(&arg);
        println!("--- {arg}");
        match horizon_mods::Package::read(path) {
            Ok(p) => println!(
                "CS .hmod reader: accepted id={} wasm={}",
                p.manifest.id,
                p.wasm.is_some()
            ),
            Err(e) => println!("CS .hmod reader: rejected: {e}"),
        }
        match horizon_mods::index::native::Bundle::read(path) {
            Ok(p) => println!(
                "CS legacy native reader: accepted id={} version={} target={}",
                p.manifest.id, p.manifest.version, p.manifest.horizon
            ),
            Err(e) => println!("CS legacy native reader: rejected: {e}"),
        }
    }
}

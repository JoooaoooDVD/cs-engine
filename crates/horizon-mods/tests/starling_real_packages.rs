//! Opt-in checks of actual upstream release packages; see
//! tools/probe_starling_mods.py. Package parsing is not execution compatibility.
#![cfg(feature = "index")]
use horizon_mods::{Package, index::native::Bundle};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn artifact(dir: &Path, name: &str, expected: &str) -> PathBuf {
    let path = dir.join(name);
    let data = std::fs::read(&path).expect("downloaded release asset");
    assert_eq!(format!("{:x}", Sha256::digest(data)), expected, "{name}");
    path
}

#[test]
fn real_starling_releases_have_distinct_formats() {
    let Some(dir) = std::env::var_os("CS_STARLING_ARTIFACT_DIR") else {
        return;
    };
    let dir = Path::new(&dir);
    let legacy = [
        (
            "autologin-1.1.1.hnmod",
            "f0d5138066a980f1a3291a36d696859913a9d2db48f6294d6b741441d186fd91",
            "autologin",
        ),
        (
            "locator-heads-1.0.0.hnmod",
            "107a97a227eaedc0265d93187d46d7c7cb6770e3276d6f00b4b16649c00e7db3",
            "locator_heads",
        ),
    ];
    for (name, hash, id) in legacy {
        let file = artifact(dir, name, hash);
        let bundle = Bundle::read(&file).expect("legacy bundle parses");
        assert_eq!(bundle.manifest.id, id);
        assert_eq!(
            bundle.manifest.horizon,
            "ac874422ed8f892505ff73d67ae486ecfee7a516"
        );
        assert!(
            Package::read(&file).is_err(),
            "legacy is not a content/WASM package"
        );
    }
    let newer = [
        (
            "autologin-1.1.8.hmod",
            "46955524fe0488719bdca5edab5b7e2345b1d83ed246e13b27a850b31d7902cb",
        ),
        (
            "letmein-1.2.1.smod",
            "d379e087433e60628dba7b48be39789c612e5113933612edfaac24d171109feb",
        ),
        (
            "locator_heads-1.1.1.smod",
            "bc33b6292e4adf52b1ffa55a719d3a710a3a26a53239116eea67923a87b38b79",
        ),
    ];
    for (name, hash) in newer {
        let file = artifact(dir, name, hash);
        assert!(
            Package::read(&file).is_err(),
            "{name} must not be presented as runnable"
        );
        assert!(
            Bundle::read(&file).is_err(),
            "{name} is not a legacy .hnmod"
        );
    }
}

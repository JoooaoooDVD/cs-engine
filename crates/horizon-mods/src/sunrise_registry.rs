//! Verified, read-only Sunrise v2 catalog metadata. This is not an installer
//! and intentionally grants no compatibility or execution capability.
use serde::Deserialize;

/// Registry signing key, pinned independently of network data.
pub const PUBLIC_KEY: &str = "RWTNJaFJ4AekHG/RgVrgmJpvy9B2EaeqbdSNuseKUx2XPxaOZkChLV0q";
pub const INDEX_URL: &str = "https://sunrise-org.github.io/sunrise-mods/v2/index.signed";
/// Limit memory for network responses before handing them to this parser.
pub const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct Index {
    pub schema: u32,
    pub projects: Vec<Project>,
}

#[derive(Debug, Deserialize)]
pub struct Project {
    pub id: String,
    /// In-game mod ID; the registry's project ID is a different identifier.
    #[serde(rename = "mod", default)]
    pub mod_id: Option<String>,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub releases: Vec<Release>,
}

#[derive(Debug, Deserialize)]
pub struct Release {
    pub version: String,
    pub sunrise: String,
    #[serde(default)]
    pub fits: Vec<String>,
    pub file: File,
}

#[derive(Debug, Deserialize)]
pub struct File {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// Parse only after checking the detached four-line minisign signature over
/// the exact remaining bytes. The key must come from the application, not the
/// downloaded index. A valid signature does not prove freshness or safety.
pub fn parse_signed(bytes: &[u8]) -> Result<Index, String> {
    parse_with_key(bytes, PUBLIC_KEY)
}

fn parse_with_key(bytes: &[u8], key: &str) -> Result<Index, String> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Err("registry index exceeds size limit".into());
    }
    let mut offset = 0;
    for _ in 0..4 {
        let n = bytes[offset..]
            .iter()
            .position(|b| *b == b'\n')
            .ok_or("truncated registry signature")?;
        offset += n + 1;
    }
    let signature =
        std::str::from_utf8(&bytes[..offset]).map_err(|_| "invalid signature encoding")?;
    let signature =
        minisign_verify::Signature::decode(signature).map_err(|e| format!("signature: {e}"))?;
    let key = minisign_verify::PublicKey::from_base64(key).map_err(|e| format!("key: {e}"))?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|e| format!("signature: {e}"))?;
    verifier.update(&bytes[offset..]);
    verifier
        .finalize()
        .map_err(|_| "registry signature does not match")?;
    let index: Index =
        serde_json::from_slice(&bytes[offset..]).map_err(|e| format!("registry JSON: {e}"))?;
    if index.schema != 2 {
        return Err(format!(
            "unsupported Sunrise registry schema {}",
            index.schema
        ));
    }
    Ok(index)
}

impl Index {
    /// Inspect bytes against a release entry from this index. Call this only on
    /// an index returned by `parse_signed`; this validates integrity and identity,
    /// not freshness, safety, native-code trust, installation or CS compatibility.
    pub fn inspect_smod(
        &self,
        project_id: &str,
        version: &str,
        bytes: &[u8],
    ) -> Result<crate::smod_inspect::Inspection, String> {
        let mut projects = self.projects.iter().filter(|p| p.id == project_id);
        let project = projects.next().ok_or("project not in registry")?;
        if projects.next().is_some() {
            return Err("duplicate registry project ID".into());
        }
        let mut releases = project.releases.iter().filter(|r| r.version == version);
        let release = releases.next().ok_or("version not in registry")?;
        if releases.next().is_some() {
            return Err("duplicate registry release version".into());
        }
        let id = project
            .mod_id
            .as_deref()
            .ok_or("registry project has no mod ID")?;
        let inspection = crate::smod_inspect::inspect(
            bytes,
            release.file.size,
            &release.file.sha256,
            id,
            &release.version,
        )?;
        match (project.kind.as_str(), inspection.native.is_some()) {
            ("native-mod", true) | ("mod", false) => Ok(inspection),
            _ => Err("package kind differs from registry entry".into()),
        }
    }
}

/// CS has neither Sunrise's content loader nor its matching native host/build
/// chain. A `fits` entry is a Sunrise build identity, not CS compatibility.
/// Fail closed until a CS-specific, verified compatibility contract exists.
pub fn cs_installable(_project: &Project, _release: &Release) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIGNED: &[u8] = include_bytes!("../tests/sunrise/index.signed");
    const TEST_KEY: &str = "RWQ/teyCh4Yxy4CnnP6DUZ6/Eg/sZSKYT7SRIDjvp7cCyP+VEEKfw4dY";
    #[test]
    fn verifies_before_parsing_and_never_claims_compatibility() {
        let index = parse_with_key(SIGNED, TEST_KEY).unwrap();
        assert_eq!(index.schema, 2);
        assert_eq!(index.projects[0].name, "Test Native");
        assert!(!cs_installable(
            &index.projects[0],
            &index.projects[0].releases[0]
        ));
    }
    #[test]
    fn verifies_live_snapshot_when_provided() {
        let Some(path) = std::env::var_os("CS_SUNRISE_SIGNED_SNAPSHOT") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let index = parse_signed(&bytes).expect("signed registry snapshot");
        assert!(!index.projects.is_empty());
        assert!(
            index
                .projects
                .iter()
                .flat_map(|p| &p.releases)
                .all(|r| !cs_installable(&index.projects[0], r))
        );
    }
    #[test]
    fn rejects_wrong_key_tampering_truncation_and_oversize() {
        assert!(parse_signed(SIGNED).is_err());
        let mut changed = SIGNED.to_vec();
        let last = changed.len() - 2;
        changed[last] ^= 1;
        assert!(parse_with_key(&changed, TEST_KEY).is_err());
        assert!(parse_with_key(b"bad\n", TEST_KEY).is_err());
        assert!(parse_with_key(&vec![0; MAX_INDEX_BYTES + 1], TEST_KEY).is_err());
    }
}

//! Explicit opt-in game package is read-only evidence. No game installation action,
//! path, runtime authorization, or caller-provided verification key exists here.
#[cfg(any(test, feature = "bundle-legacy-release"))]
use gge_installer::embedded::{self, ExpectedRelease};
#[cfg(any(test, feature = "bundle-legacy-release"))]
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GamePackage {
    ManagerOnly,
    Rejected,
    Verified {
        version: String,
        manifest_sha256: String,
        assets: usize,
        total_bytes: u64,
    },
}
impl GamePackage {
    pub fn allows_manager_actions(&self) -> bool {
        !matches!(self, Self::Rejected)
    }
}

#[cfg(any(test, feature = "bundle-legacy-release"))]
fn inspect(
    bytes: &[u8],
    version: &str,
    manifest_sha256: &str,
    envelope_sha256: &str,
) -> GamePackage {
    let Some(expected) = ExpectedRelease::parse(version, manifest_sha256) else {
        return GamePackage::Rejected;
    };
    if bytes.is_empty()
        || bytes.len() > 256 * 1024 * 1024
        || crate::bundle::hex(&Sha256::digest(bytes)) != envelope_sha256
    {
        return GamePackage::Rejected;
    }
    let Ok(verified) = embedded::verify_bound_embedded_release(bytes, expected) else {
        return GamePackage::Rejected;
    };
    let manifest = verified.manifest();
    GamePackage::Verified {
        version: manifest.release_version().to_owned(),
        manifest_sha256: crate::bundle::hex(&manifest.manifest_digest()),
        assets: manifest.assets().len(),
        total_bytes: manifest.total_bytes(),
    }
}

/// Verify once over the exact immutable embedded bytes. No startup or UI
/// callback can substitute another source or adopt a corrupted flavor.
pub fn compiled() -> &'static GamePackage {
    static STATUS: OnceLock<GamePackage> = OnceLock::new();
    STATUS.get_or_init(|| {
        #[cfg(feature = "bundle-legacy-release")]
        {
            inspect(
                include_bytes!(concat!(env!("OUT_DIR"), "/gge-legacy.payload")),
                env!("GGE_EMBEDDED_RELEASE_VERSION"),
                env!("GGE_EMBEDDED_RELEASE_MANIFEST_SHA256"),
                env!("GGE_EMBEDDED_RELEASE_ENVELOPE_SHA256"),
            )
        }
        #[cfg(not(feature = "bundle-legacy-release"))]
        {
            GamePackage::ManagerOnly
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_bundle_never_admits_even_with_exact_untrusted_envelope_hash() {
        let bytes = b"untrusted";
        let digest = crate::bundle::hex(&Sha256::digest(bytes));
        let result = inspect(bytes, "1.2.3", &"ab".repeat(32), &digest);
        assert_eq!(result, GamePackage::Rejected);
        assert!(!result.allows_manager_actions());
        assert!(GamePackage::ManagerOnly.allows_manager_actions());
        assert_eq!(
            inspect(bytes, "invalid", &"ab".repeat(32), &digest),
            GamePackage::Rejected
        );
        assert_eq!(
            inspect(bytes, "1.2.3", &"ab".repeat(32), "wrong"),
            GamePackage::Rejected
        );
        #[cfg(not(feature = "bundle-legacy-release"))]
        assert_eq!(compiled(), &GamePackage::ManagerOnly);
    }
}

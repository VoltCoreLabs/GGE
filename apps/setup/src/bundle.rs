#[cfg(any(test, feature = "bundle-manager"))]
use sha2::{Digest, Sha256};
pub const MAX_EXE_BYTES: u64 = 512 * 1024 * 1024;
#[derive(Clone, Copy)]
pub struct Bundle<'a> {
    version: &'a str,
    bytes: &'a [u8],
    digest: [u8; 32],
}
impl<'a> Bundle<'a> {
    pub fn version(self) -> &'a str {
        self.version
    }
    pub fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub fn digest(self) -> [u8; 32] {
        self.digest
    }
    pub fn len(self) -> u64 {
        self.bytes.len() as u64
    }
    pub fn is_empty(self) -> bool {
        self.bytes.is_empty()
    }
    #[cfg(test)]
    pub(crate) fn fixture(version: &'a str, bytes: &'a [u8]) -> Self {
        Self {
            version,
            bytes,
            digest: Sha256::digest(bytes).into(),
        }
    }
}
pub fn compiled() -> Option<Bundle<'static>> {
    #[cfg(feature = "bundle-manager")]
    {
        const BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/gge-manager.payload"));
        const EXPECTED: &str = env!("GGE_EMBEDDED_MANAGER_SHA256");
        let digest: [u8; 32] = Sha256::digest(BYTES).into();
        if BYTES.is_empty() || BYTES.len() as u64 > MAX_EXE_BYTES || hex(&digest) != EXPECTED {
            return None;
        }
        Some(Bundle {
            version: env!("GGE_EMBEDDED_MANAGER_VERSION"),
            bytes: BYTES,
            digest,
        })
    }
    #[cfg(not(feature = "bundle-manager"))]
    {
        None
    }
}
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in bytes {
        write!(&mut out, "{b:02x}").expect("hex");
    }
    out
}

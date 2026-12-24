//! Verified source-bundled local template data, not a signed external release or a runtime ACK.
use super::{Error, Preset};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum BuiltinProfile {
    Natural,
    Cinematic,
    Performance,
}
impl BuiltinProfile {
    pub const ALL: [Self; 3] = [Self::Natural, Self::Cinematic, Self::Performance];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::Cinematic => "cinematic",
            Self::Performance => "performance",
        }
    }
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == token)
    }
}

pub(super) fn load(profile: BuiltinProfile) -> Result<Preset, Error> {
    let (bytes, expected): (&[u8], &str) = match profile {
        BuiltinProfile::Natural => (
            include_bytes!("../builtin/natural.json"),
            "a0d37b00435f0dae3e92b0c5e414758d3d297c456d3506cb7f30456034db062a",
        ),
        BuiltinProfile::Cinematic => (
            include_bytes!("../builtin/cinematic.json"),
            "7751e28e4a861219d47ec5e42464ad3c61314c665efe9722c9321a9fdfc386c9",
        ),
        BuiltinProfile::Performance => (
            include_bytes!("../builtin/performance.json"),
            "8cd44977dfeb10caaa5213d0ce31755f964e3078c96682fb7c3bda6888d7ca75",
        ),
    };
    verify(bytes, expected)
}
fn verify(bytes: &[u8], expected: &str) -> Result<Preset, Error> {
    use std::fmt::Write;
    let mut actual = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(actual, "{byte:02x}").map_err(|_| Error::BundledProfile)?;
    }
    if actual != expected {
        return Err(Error::BundledProfile);
    }
    let preset = Preset::from_json(bytes).map_err(|_| Error::BundledProfile)?;
    if preset.schema_version() != super::SCHEMA_VERSION
        || preset.master_requested()
        || super::EffectId::ALL
            .into_iter()
            .any(|id| preset.effect_intent(id))
    {
        return Err(Error::BundledProfile);
    }
    Ok(preset)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tampered_builtin_is_refused() {
        let bytes = include_bytes!("../builtin/natural.json");
        let mut altered = bytes.to_vec();
        altered[0] = b' ';
        assert_eq!(
            verify(
                &altered,
                "a0d37b00435f0dae3e92b0c5e414758d3d297c456d3506cb7f30456034db062a"
            )
            .err(),
            Some(Error::BundledProfile)
        );
    }
}

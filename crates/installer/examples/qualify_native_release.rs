//! Existing hosted read-only exact release-copy observer plus explicit SDK-free
//! consumer preflight. No signing, trust changes, target launch or writer.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    Manager,
    Setup,
}
#[cfg(any(windows, test))]
impl Role {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "manager" => Some(Self::Manager),
            "setup" => Some(Self::Setup),
            _ => None,
        }
    }
}
#[cfg(any(windows, test))]
fn parse_version(value: &str) -> Option<[u16; 4]> {
    if value.len() > 23 {
        return None;
    }
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut result = [0; 4];
    for (out, part) in result.iter_mut().zip(parts) {
        if part.is_empty()
            || (part.len() > 1 && part.starts_with('0'))
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *out = part.parse().ok()?;
    }
    (result != [0; 4]).then_some(result)
}
#[cfg(any(windows, test))]
fn parse_bytes(value: &str) -> Option<u64> {
    if value.is_empty()
        || value.len() > 9
        || value.starts_with('0')
        || !value.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let result: u64 = value.parse().ok()?;
    (result <= 512 * 1024 * 1024).then_some(result)
}
#[cfg(any(windows, test))]
fn parse_digest(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut result = [0; 32];
    for (out, pair) in result.iter_mut().zip(value.as_bytes().as_chunks::<2>().0) {
        *out = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    (result != [0; 32]).then_some(result)
}
#[cfg(windows)]
fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").expect("String formatting");
    }
    out
}
#[cfg(windows)]
fn run() -> Result<(), String> {
    use gge_installer::{
        native::{
            NativeRoot,
            authenticode::{
                ArtifactRole, Disposition, ExpectedArtifact, qualify, qualify_consumer,
            },
        },
        preflight::Sha256,
    };
    use serde::Serialize;
    use std::io::Write as _;
    let mut args = std::env::args_os().skip(1);
    let first = args
        .next()
        .ok_or("missing selected artifact root or mode")?;
    let consumer = first == "--consumer-preflight";
    if !consumer
        && (std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted"))
    {
        return Err("hosted Windows release fixture only; explicitly select --consumer-preflight for read-only consumer observation".into());
    }
    let path = std::path::PathBuf::from(if consumer {
        args.next().ok_or("missing selected consumer root")?
    } else {
        first
    });
    let next = |args: &mut std::iter::Skip<std::env::ArgsOs>| -> Result<String, String> {
        args.next()
            .ok_or_else(|| "missing exact expected value".to_owned())?
            .into_string()
            .map_err(|_| "invalid expected value encoding".to_owned())
    };
    let role_text = next(&mut args)?;
    let role = match Role::parse(&role_text).ok_or("invalid fixed artifact role")? {
        Role::Manager => ArtifactRole::Manager,
        Role::Setup => ArtifactRole::Setup,
    };
    let version = parse_version(&next(&mut args)?).ok_or("invalid canonical version")?;
    let bytes = parse_bytes(&next(&mut args)?).ok_or("invalid canonical length")?;
    let digest = parse_digest(&next(&mut args)?).ok_or("invalid canonical SHA-256")?;
    if args.next().is_some() || !path.is_absolute() {
        return Err("unexpected args or nonabsolute selected root".into());
    }
    let root = NativeRoot::open(&path).map_err(|e| format!("fixture root refused: {e:?}"))?;
    let expected = ExpectedArtifact::new(role, version, bytes, Sha256(digest))
        .map_err(|e| format!("expected artifact refused: {e:?}"))?;
    let (observed, manifest) = if consumer {
        let report = qualify_consumer(&root, expected)
            .map_err(|e| format!("consumer qualification refused: {e:?}"))?;
        (
            report.artifact,
            Some((report.manifest, report.embedded_certificate_table_present)),
        )
    } else {
        (
            qualify(&root, expected).map_err(|e| format!("qualification refused: {e:?}"))?,
            None,
        )
    };
    #[derive(Serialize)]
    struct Receipt {
        schema_version: u32,
        artifact_role: String,
        qualification_scope: &'static str,
        copy_scope_id: String,
        version: [u16; 4],
        bytes: String,
        sha256: String,
        verify_status: i32,
        close_status: i32,
        signer_certificate_sha256: Option<String>,
        secondary_signatures: Option<u32>,
        disposition: &'static str,
        cache_only: bool,
        production_publisher_approved: bool,
    }
    let disposition = match observed.disposition {
        Disposition::NoSignatureObserved => "no_signature_observed",
        Disposition::OfflineChainOrRevocationUnavailable => {
            "offline_chain_or_revocation_unavailable"
        }
        Disposition::OsTrustRefused => "os_trust_refused",
        Disposition::ProviderStateUncertain => "provider_state_uncertain",
        Disposition::SignerIdentityUnavailable => "signer_identity_unavailable",
        Disposition::MultipleSignaturesUnqualified => "multiple_signatures_unqualified",
        Disposition::PublisherNotApproved => "publisher_not_approved",
        Disposition::ApprovedPublisherObservedOffline => "approved_publisher_observed_offline",
    };
    if let Some((manifest, embedded_certificate_table_present)) = manifest {
        #[derive(Serialize)]
        struct ManifestReceipt {
            resource_type: u16,
            resource_id: u16,
            language: u16,
            bytes: u32,
            sha256: String,
            execution_level: &'static str,
            ui_access: bool,
        }
        #[derive(Serialize)]
        struct ConsumerReceipt {
            schema_version: u32,
            artifact_role: String,
            qualification_scope: &'static str,
            artifact_scope_id: String,
            version: [u16; 4],
            bytes: String,
            sha256: String,
            manifest: ManifestReceipt,
            embedded_certificate_table_present: bool,
            verify_status: i32,
            close_status: i32,
            signer_certificate_sha256: Option<String>,
            secondary_signatures: Option<u32>,
            disposition: &'static str,
            cache_only: bool,
            production_publisher_approved: bool,
            install_authorized: bool,
        }
        let publisher_approved = embedded_certificate_table_present
            && observed.disposition == Disposition::ApprovedPublisherObservedOffline;
        let receipt = ConsumerReceipt {
            schema_version: 2,
            artifact_role: role_text,
            qualification_scope: "explicit_sdk_free_read_only_consumer_observation",
            artifact_scope_id: encode_hex(&observed.identity.scope_id().0),
            version: observed.version.0,
            bytes: observed.bytes.to_string(),
            sha256: encode_hex(&observed.digest),
            manifest: ManifestReceipt {
                resource_type: 24,
                resource_id: 1,
                language: manifest.language,
                bytes: manifest.bytes,
                sha256: encode_hex(&manifest.sha256),
                execution_level: "asInvoker",
                ui_access: false,
            },
            embedded_certificate_table_present,
            verify_status: observed.native.verify_status,
            close_status: observed.native.close_status,
            signer_certificate_sha256: observed
                .native
                .signer_certificate_sha256
                .as_ref()
                .map(|id| encode_hex(id)),
            secondary_signatures: observed.native.secondary_signatures,
            disposition,
            cache_only: true,
            production_publisher_approved: publisher_approved,
            install_authorized: false,
        };
        let encoded = serde_json::to_vec(&receipt).map_err(|_| "receipt encoding failed")?;
        let mut out = std::io::stdout().lock();
        out.write_all(&encoded)
            .and_then(|_| out.write_all(b"\n"))
            .and_then(|_| out.flush())
            .map_err(|_| "receipt output failed".to_owned())?;
        // Unlike the existing v1 hosted observation, the consumer mode
        // returns a refusal exit for unsigned, unknown, unapproved or failed
        // native trust. Even the future approved publisher observation is
        // never installation authorization; no publisher is approved today.
        return if publisher_approved {
            Ok(())
        } else {
            Err("consumer release publisher not approved; installation unauthorized".into())
        };
    }
    // Report exact observed native status, never convert a nonzero LONG into
    // success or infer a signature, approval or installation authorization.
    let receipt = Receipt {
        schema_version: 1,
        artifact_role: role_text,
        qualification_scope: "explicit_byte_identical_release_copy",
        copy_scope_id: encode_hex(&observed.identity.scope_id().0),
        version: observed.version.0,
        bytes: observed.bytes.to_string(),
        sha256: encode_hex(&observed.digest),
        verify_status: observed.native.verify_status,
        close_status: observed.native.close_status,
        signer_certificate_sha256: observed
            .native
            .signer_certificate_sha256
            .as_ref()
            .map(|id| encode_hex(id)),
        secondary_signatures: observed.native.secondary_signatures,
        disposition,
        cache_only: true,
        production_publisher_approved: observed.disposition
            == Disposition::ApprovedPublisherObservedOffline,
    };
    let encoded = serde_json::to_vec(&receipt).map_err(|_| "receipt encoding failed")?;
    let mut out = std::io::stdout().lock();
    out.write_all(&encoded)
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
        .map_err(|_| "receipt output failed".to_owned())
}
#[cfg(not(windows))]
fn run() -> Result<(), String> {
    Err("Windows hosted release fixture only".into())
}
fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_closed_role_and_canonical_expected_inputs() {
        assert_eq!(Role::parse("manager"), Some(Role::Manager));
        assert_eq!(Role::parse("setup"), Some(Role::Setup));
        for invalid in ["Manager", "Setup.exe", "../setup", ""] {
            assert!(Role::parse(invalid).is_none());
        }
        assert_eq!(parse_version("1.2.3.0"), Some([1, 2, 3, 0]));
        for invalid in [
            "1.2.3",
            "01.2.3.0",
            "1.2.3.65536",
            "0.0.0.0",
            "1.2.3.+0",
            " 1.2.3.0",
        ] {
            assert!(parse_version(invalid).is_none());
        }
        assert_eq!(parse_bytes("536870912"), Some(512 * 1024 * 1024));
        for invalid in ["0", "01", "536870913", "+1", " 1"] {
            assert!(parse_bytes(invalid).is_none());
        }
        assert_eq!(parse_digest(&"ab".repeat(32)), Some([0xab; 32]));
        for invalid in [
            "AB".repeat(32),
            "00".repeat(32),
            "ab".repeat(31),
            "gg".repeat(32),
        ] {
            assert!(parse_digest(&invalid).is_none());
        }
    }
}

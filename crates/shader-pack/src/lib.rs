//! Offline bundle integrity checks for GGE's original D3D11 reference pass.
//! This is not code signing, driver validation, or a parser for arbitrary HLSL.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

mod dxbc;

pub const MAX_SHADER_BYTES: usize = 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 16 * 1024;
const ABI: &str = "gge.d3d11.copy.v1";

#[derive(Clone, Copy)]
pub struct ShaderSpec {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    pub profile: &'static str,
    pub file: &'static str,
    version: u32,
}

pub const SHADERS: [ShaderSpec; 2] = [
    ShaderSpec {
        id: "fullscreen_vs",
        source: "fullscreen_vs.hlsl",
        entry: "VSMain",
        profile: "vs_5_0",
        file: "fullscreen_vs.dxbc",
        version: 0x0001_0050,
    },
    ShaderSpec {
        id: "copy_ps",
        source: "copy_ps.hlsl",
        entry: "PSMain",
        profile: "ps_5_0",
        file: "copy_ps.dxbc",
        version: 0x0000_0050,
    },
];

#[derive(Debug)]
pub struct PackError(String);

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PackError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    id: String,
    entry: String,
    profile: String,
    file: String,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    abi: String,
    shaders: [Artifact; 2],
}

/// Verified in-memory bytecode; pass these same bytes to Create*Shader, never reopen the file.
#[derive(Debug)]
pub struct VerifiedPack {
    pub fullscreen_vs: Box<[u8]>,
    pub copy_ps: Box<[u8]>,
}

fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, PackError> {
    let io = |error| PackError(format!("{}: {error}", path.display()));
    if !fs::symlink_metadata(path)
        .map_err(io)?
        .file_type()
        .is_file()
    {
        return Err(PackError(format!("not a regular file: {}", path.display())));
    }
    let file = File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > max as u64 {
        return Err(PackError(format!("file exceeds limit: {}", path.display())));
    }
    let mut buffer = Vec::with_capacity(len as usize);
    file.take(max as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(io)?;
    if buffer.len() > max {
        return Err(PackError(format!("file exceeds limit: {}", path.display())));
    }
    Ok(buffer)
}

fn digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        result.push(HEX[(b >> 4) as usize] as char);
        result.push(HEX[(b & 15) as usize] as char);
    }
    result
}

fn artifact(dir: &Path, spec: ShaderSpec) -> Result<Artifact, PackError> {
    let bytes = read_bounded(&dir.join(spec.file), MAX_SHADER_BYTES)?;
    dxbc::check(&bytes, spec.version).map_err(|why| PackError(format!("{}: {why}", spec.file)))?;
    Ok(Artifact {
        id: spec.id.into(),
        entry: spec.entry.into(),
        profile: spec.profile.into(),
        file: spec.file.into(),
        bytes: bytes.len(),
        sha256: digest(&bytes),
    })
}

/// Offline builder step. Only accepts the two fixed names and actual expected DXBC stage tokens.
pub fn reference_manifest(dir: &Path) -> Result<Vec<u8>, PackError> {
    let manifest = Manifest {
        schema: 1,
        abi: ABI.into(),
        shaders: [artifact(dir, SHADERS[0])?, artifact(dir, SHADERS[1])?],
    };
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| PackError(e.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn load_artifact(dir: &Path, spec: ShaderSpec, a: &Artifact) -> Result<Box<[u8]>, PackError> {
    if (
        a.id.as_str(),
        a.entry.as_str(),
        a.profile.as_str(),
        a.file.as_str(),
    ) != (spec.id, spec.entry, spec.profile, spec.file)
    {
        return Err(PackError(format!(
            "unexpected shader identity at {}",
            spec.id
        )));
    }
    // Never use a path supplied by the manifest.
    let bytes = read_bounded(&dir.join(spec.file), MAX_SHADER_BYTES)?;
    if a.bytes != bytes.len() || a.sha256 != digest(&bytes) {
        return Err(PackError(format!(
            "size or SHA-256 mismatch: {}",
            spec.file
        )));
    }
    dxbc::check(&bytes, spec.version).map_err(|why| PackError(format!("{}: {why}", spec.file)))?;
    Ok(bytes.into_boxed_slice())
}

/// Verify an explicitly selected trusted bundle directory. The domain is fixed and ordered.
/// A signed release manifest remains a separate requirement; hashes do not authenticate a publisher.
pub fn verify_bundle(dir: &Path) -> Result<VerifiedPack, PackError> {
    let bytes = read_bounded(&dir.join("manifest.json"), MAX_MANIFEST_BYTES)?;
    let m: Manifest =
        serde_json::from_slice(&bytes).map_err(|e| PackError(format!("invalid manifest: {e}")))?;
    if m.schema != 1 || m.abi != ABI {
        return Err(PackError("unsupported schema or bundle ABI".into()));
    }
    Ok(VerifiedPack {
        fullscreen_vs: load_artifact(dir, SHADERS[0], &m.shaders[0])?,
        copy_ps: load_artifact(dir, SHADERS[1], &m.shaders[1])?,
    })
}

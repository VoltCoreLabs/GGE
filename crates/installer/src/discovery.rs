//! A manifest locates a possible installation; it cannot establish a trusted edition,
//! build, active story session, or permission to write. Results never echo user paths.
use gge_core::compatibility::{Edition, GameBuild, Storefront};
use serde::Deserialize;

mod steam;
pub use steam::{SteamMatch, steam_appmanifest};

pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// Metadata supplied by a separate local adapter for exactly this selected directory.
/// Edition must not be inferred from its name or from a launcher display name.
pub struct SelectedFolder<'a> {
    pub location: &'a str,
    pub edition: Edition,
    pub build: Option<GameBuild>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownReason {
    InvalidLocation,
    SizeLimit,
    InvalidManifest,
    IncompleteInstall,
    FolderMismatch,
    UnknownEdition,
    MissingBuild,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    /// A hint for further read-only inspection. Neither the candidate nor its build
    /// should be interpreted as a compatible adapter or an installation target.
    LegacyCandidate {
        build: GameBuild,
        storefront: Option<Storefront>,
    },
    EnhancedUnsupported,
    Unknown(UnknownReason),
}

/// Match complete local drive directories conservatively. This is NOT a path resolver:
/// no drive-relative/UNC/device/ADS, dot segments, alternate short names or DOS devices.
/// ASCII case folding can identify distinct names in a case-sensitive Windows directory.
/// A match is not filesystem identity, containment proof, or a destination for writes.
fn location_key(root: &str) -> Option<String> {
    let b = root.as_bytes();
    if b.len() < 4
        || b.len() > 1024
        || !b[0].is_ascii_alphabetic()
        || b[1] != b':'
        || !matches!(b[2], b'\\' | b'/')
    {
        return None;
    }
    let rest = &root[3..];
    let rest = rest.strip_suffix(['\\', '/']).unwrap_or(rest);
    let mut key = String::from(&root[..2]);
    for (index, part) in rest.split(['\\', '/']).enumerate() {
        if index >= 64
            || part.is_empty()
            || part.ends_with(['.', ' '])
            || part.len() > 255
            || part.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '~')
            })
        {
            return None;
        }
        let stem = part
            .split('.')
            .next()?
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(
            &*stem,
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].into_iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|x| {
                matches!(
                    x,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return None;
        }
        key.push('\\');
        key.push_str(part);
    }
    key.make_ascii_lowercase();
    Some(key)
}

fn classify(folder: &SelectedFolder<'_>, storefront: Option<Storefront>) -> Discovery {
    match (folder.edition, folder.build) {
        (Edition::Enhanced, _) => Discovery::EnhancedUnsupported,
        (Edition::Unknown, _) => Discovery::Unknown(UnknownReason::UnknownEdition),
        (Edition::Legacy, None | Some(GameBuild([0, 0, 0, 0]))) => {
            Discovery::Unknown(UnknownReason::MissingBuild)
        }
        (Edition::Legacy, Some(build)) => Discovery::LegacyCandidate { build, storefront },
    }
}

/// A selected folder by itself is not evidence of its storefront.
pub fn selected_folder(folder: &SelectedFolder<'_>) -> Discovery {
    if location_key(folder.location).is_none() {
        return Discovery::Unknown(UnknownReason::InvalidLocation);
    }
    classify(folder, None)
}

#[derive(Deserialize)]
struct EpicItem {
    #[serde(rename = "InstallLocation")]
    location: String,
    #[serde(rename = "bIsIncompleteInstall")]
    incomplete: bool,
    #[serde(rename = "CatalogNamespace")]
    namespace: String,
    #[serde(rename = "CatalogItemId")]
    catalog_id: String,
    #[serde(rename = "AppName")]
    app: String,
}

/// Exact, caller-provided identity of the product being inspected. Display names,
/// LaunchExecutable, command-line options and application paths are never used as IDs.
/// There is deliberately no built-in claim about any commercial product/build ID.
pub struct EpicProductId<'a> {
    pub namespace: &'a str,
    pub catalog_id: &'a str,
    pub app: &'a str,
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpicMatch {
    /// An unrelated product is ignored, never used to reject the selected game.
    OtherProduct,
    Assessment(Discovery),
}

/// No I/O. Parsing a complete, matching .item only attributes an Epic candidate to
/// the explicitly selected folder. Never use a returned value to enable the engine.
pub fn epic_item(
    bytes: &[u8],
    expected: &EpicProductId<'_>,
    folder: &SelectedFolder<'_>,
) -> EpicMatch {
    let unknown = |why| EpicMatch::Assessment(Discovery::Unknown(why));
    if bytes.len() > MAX_MANIFEST_BYTES {
        return unknown(UnknownReason::SizeLimit);
    }
    // serde structs otherwise accept positional JSON arrays in addition to objects.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return unknown(UnknownReason::InvalidManifest);
    }
    let Ok(item) = serde_json::from_slice::<EpicItem>(bytes) else {
        return unknown(UnknownReason::InvalidManifest);
    };
    if ![
        expected.namespace,
        expected.catalog_id,
        expected.app,
        &item.namespace,
        &item.catalog_id,
        &item.app,
    ]
    .into_iter()
    .all(valid_id)
    {
        return unknown(UnknownReason::InvalidManifest);
    }
    if (
        item.namespace.as_str(),
        item.catalog_id.as_str(),
        item.app.as_str(),
    ) != (expected.namespace, expected.catalog_id, expected.app)
    {
        return EpicMatch::OtherProduct;
    }
    if item.incomplete {
        return unknown(UnknownReason::IncompleteInstall);
    }
    let (Some(a), Some(b)) = (location_key(&item.location), location_key(folder.location)) else {
        return unknown(UnknownReason::InvalidLocation);
    };
    if a != b {
        return unknown(UnknownReason::FolderMismatch);
    }
    EpicMatch::Assessment(classify(folder, Some(Storefront::Epic)))
}

#[cfg(windows)]
mod local;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use local::{
    Candidate, CandidateSource, ScanIssue, ScanReport, discover_windows, manual_candidate,
};

#[cfg(all(windows, test))]
pub(crate) use local::fixture;

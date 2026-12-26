//! Native bounded launcher-source discovery. A candidate is a local path plus pinned
//! directory identity. All source labels are hints, not edition/build/licence claims.
use super::steam::{MAX_LIBRARIES, library_paths, manifest_path};
use super::windows::{Hive, View, program_data, program_files, registry_path};
use super::{MAX_MANIFEST_BYTES, location_key};
use crate::native::{FileIdentity, NativeError, NativeRoot};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const MAX_CANDIDATES: usize = 32;
const MAX_EPIC_ITEMS: usize = 128;
const STEAM_LEGACY: u32 = 271590;
const STEAM_ENHANCED: u32 = 3240220;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateSource {
    SteamLegacyAppIdHint,
    SteamEnhancedAppIdHint,
    EpicMetadataHint,
    EpicEnhancedExecutableNameHint,
    RockstarLocationHint,
    Manual,
    #[cfg(test)]
    FixtureSteam,
    #[cfg(test)]
    FixtureEpic,
    #[cfg(test)]
    FixtureRockstar,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanIssue {
    SourceUnavailable,
    MalformedMetadata,
    SourceLimit,
    CandidateUnavailable,
}

/// The path is available only to the local UI for explicit selection; no automatic
/// selection, debug path, telemetry, process invocation, or permission to write.
pub struct Candidate {
    path: PathBuf,
    identity: FileIdentity,
    sources: Vec<CandidateSource>,
}
impl Candidate {
    pub fn local_path(&self) -> &Path {
        &self.path
    }
    pub fn sources(&self) -> &[CandidateSource] {
        &self.sources
    }
    /// Compare the actual retained candidate against an independently pinned
    /// read-only root without exposing its native identity or granting authority.
    pub fn matches_observed_root(&self, root: &NativeRoot) -> bool {
        self.path == root.path() && self.identity == root.identity()
    }
    pub(crate) fn reopen(&self) -> Result<NativeRoot, NativeError> {
        let root = NativeRoot::open(&self.path)?;
        if root.identity() != self.identity {
            return Err(NativeError::LinkOrAlias);
        }
        Ok(root)
    }
}

/// A bounded list; issues contain no private paths, registry data or manifest contents.
#[derive(Default)]
pub struct ScanReport {
    candidates: Vec<Candidate>,
    issues: Vec<(CandidateSource, ScanIssue)>,
}
impl ScanReport {
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }
    pub fn issues(&self) -> &[(CandidateSource, ScanIssue)] {
        &self.issues
    }
    pub fn into_candidates(self) -> Vec<Candidate> {
        self.candidates
    }
    fn issue(&mut self, source: CandidateSource, why: ScanIssue) {
        if !self.issues.contains(&(source, why)) {
            self.issues.push((source, why));
        }
    }
    fn add(&mut self, source: CandidateSource, root: NativeRoot) {
        if let Some(c) = self
            .candidates
            .iter_mut()
            .find(|c| c.identity == root.identity())
        {
            if !c.sources.contains(&source) {
                c.sources.push(source);
            }
            return;
        }
        if self.candidates.len() >= MAX_CANDIDATES {
            self.issue(source, ScanIssue::SourceLimit);
            return;
        }
        self.candidates.push(Candidate {
            path: root.path().to_owned(),
            identity: root.identity(),
            sources: vec![source],
        });
    }
    fn path_hint(&mut self, source: CandidateSource, path: &Path) {
        if path.to_str().and_then(location_key).is_none() {
            self.issue(source, ScanIssue::MalformedMetadata);
            return;
        }
        match NativeRoot::open_discovery_hint(path) {
            Ok(root) => self.add(source, root),
            Err(_) => self.issue(source, ScanIssue::CandidateUnavailable),
        }
    }
}

/// Explicit fallback: one selected local drive folder, independently reopened by
/// identity during preflight. No folder-name inference or root search.
pub fn manual_candidate(path: &Path) -> Result<Candidate, NativeError> {
    if path.to_str().and_then(location_key).is_none() {
        return Err(NativeError::InvalidPath);
    }
    let root = NativeRoot::open(path)?;
    Ok(Candidate {
        path: root.path().to_owned(),
        identity: root.identity(),
        sources: vec![CandidateSource::Manual],
    })
}

fn scan_steam(report: &mut ScanReport, roots: &[PathBuf], apps: &[(u32, CandidateSource)]) {
    // Registry roots are limited by the fixed queries. The VDF expands only to the
    // named library roots, never a sweep of the drive or arbitrary launcher commands.
    let mut libraries = Vec::new();
    for path in roots {
        let root = match NativeRoot::open_discovery_hint(path) {
            Ok(root) => root,
            Err(_) => {
                for &(_, s) in apps {
                    report.issue(s, ScanIssue::SourceUnavailable);
                }
                continue;
            }
        };
        // Preserve the actual pinned primary root as well as approved VDF library roots.
        // The extra read-only handle keeps source identity anchored while collecting paths.
        let primary = root.identity();
        if !libraries
            .iter()
            .any(|r: &NativeRoot| r.identity() == primary)
        {
            if libraries.len() >= MAX_LIBRARIES {
                for &(_, s) in apps {
                    report.issue(s, ScanIssue::SourceLimit);
                }
                break;
            }
            match NativeRoot::open(root.path()) {
                Ok(extra) if extra.identity() == primary => libraries.push(extra),
                _ => {
                    for &(_, s) in apps {
                        report.issue(s, ScanIssue::SourceUnavailable);
                    }
                    continue;
                }
            }
        }
        read_libraries(report, &mut libraries, &root, apps);
    }
    for library in &libraries {
        let Some(path) = library.path().to_str() else {
            continue;
        };
        for &(app, source) in apps {
            let rel = format!("steamapps/appmanifest_{app}.acf");
            let data = match library.read_relative(&rel, MAX_MANIFEST_BYTES) {
                Ok(Some(data)) => data,
                Ok(None) => continue,
                Err(_) => {
                    report.issue(source, ScanIssue::SourceUnavailable);
                    continue;
                }
            };
            let candidate = match manifest_path(&data.bytes, app, path) {
                Ok(Some(path)) => PathBuf::from(path),
                // A manifest with the wrong AppID cannot supply a matching branch hint.
                Ok(None) | Err(_) => {
                    report.issue(source, ScanIssue::MalformedMetadata);
                    continue;
                }
            };
            // Launcher metadata may spell an ordinary Windows directory with a
            // different case. Resolve the unique actual spelling only for this
            // narrowly derived source hint, then reopen strictly beneath the already
            // pinned library and require identical directory identity. Payload and
            // selected-root access never uses this discovery-only operation.
            let hinted = match NativeRoot::open_discovery_hint(&candidate) {
                Ok(root) => root,
                Err(_) => {
                    report.issue(source, ScanIssue::CandidateUnavailable);
                    continue;
                }
            };
            let Some(relative) = hinted
                .path()
                .strip_prefix(library.path())
                .ok()
                .and_then(Path::to_str)
            else {
                report.issue(source, ScanIssue::CandidateUnavailable);
                continue;
            };
            let relative = relative.replace('\\', "/");
            match library.open_subdir(&relative) {
                Ok(Some(root)) if root.identity() == hinted.identity() => report.add(source, root),
                _ => report.issue(source, ScanIssue::CandidateUnavailable),
            }
        }
    }
}
fn read_libraries(
    report: &mut ScanReport,
    libraries: &mut Vec<NativeRoot>,
    main: &NativeRoot,
    apps: &[(u32, CandidateSource)],
) {
    let raw = match main.read_relative("steamapps/libraryfolders.vdf", MAX_MANIFEST_BYTES) {
        Ok(Some(raw)) => raw,
        Ok(None) => return,
        Err(_) => {
            for &(_, s) in apps {
                report.issue(s, ScanIssue::SourceUnavailable);
            }
            return;
        }
    };
    let paths = match library_paths(&raw.bytes) {
        Ok(paths) => paths,
        Err(_) => {
            for &(_, s) in apps {
                report.issue(s, ScanIssue::MalformedMetadata);
            }
            return;
        }
    };
    for path in paths {
        if libraries.len() >= MAX_LIBRARIES {
            for &(_, s) in apps {
                report.issue(s, ScanIssue::SourceLimit);
            }
            break;
        }
        match NativeRoot::open_discovery_hint(Path::new(&path)) {
            Ok(root) if !libraries.iter().any(|r| r.identity() == root.identity()) => {
                libraries.push(root)
            }
            Ok(_) => {}
            Err(_) => {
                for &(_, s) in apps {
                    report.issue(s, ScanIssue::SourceUnavailable);
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct EpicHint {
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
    #[serde(rename = "LaunchExecutable")]
    launch_executable: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
struct EpicPathHint {
    path: PathBuf,
    enhanced_name: bool,
}
fn epic_path(
    bytes: &[u8],
    expected: Option<(&str, &str, &str)>,
) -> Result<Option<EpicPathHint>, ScanIssue> {
    if bytes.len() > MAX_MANIFEST_BYTES || !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(ScanIssue::MalformedMetadata);
    }
    let h: EpicHint = serde_json::from_slice(bytes).map_err(|_| ScanIssue::MalformedMetadata)?;
    if ![&h.namespace, &h.catalog_id, &h.app]
        .into_iter()
        .all(|s| super::valid_id(s))
    {
        return Err(ScanIssue::MalformedMetadata);
    }
    let enhanced_name = h
        .launch_executable
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("GTA5_Enhanced.exe"));
    let relevant = if let Some(expected) = expected {
        (h.namespace.as_str(), h.catalog_id.as_str(), h.app.as_str()) == expected
    } else {
        // No verified commercial Epic tuple. A fixed executable *name* narrows path
        // hints to the requested product; never use it as identity or execute it.
        h.launch_executable.as_deref().is_some_and(|s| {
            s.eq_ignore_ascii_case("GTA5.exe") || s.eq_ignore_ascii_case("GTA5_Enhanced.exe")
        })
    };
    if !relevant {
        return Ok(None);
    }
    if h.incomplete || location_key(&h.location).is_none() {
        return Err(ScanIssue::MalformedMetadata);
    }
    Ok(Some(EpicPathHint {
        path: PathBuf::from(h.location),
        enhanced_name,
    }))
}
fn scan_epic(
    report: &mut ScanReport,
    metadata: &Path,
    source: CandidateSource,
    expected: Option<(&str, &str, &str)>,
) {
    let root = match NativeRoot::open_discovery_hint(metadata) {
        Ok(root) => root,
        Err(_) => {
            report.issue(source, ScanIssue::SourceUnavailable);
            return;
        }
    };
    let names = match root.enumerate("", MAX_EPIC_ITEMS) {
        Ok(Some(names)) => names,
        Ok(None) => return,
        Err(NativeError::Limit) => {
            report.issue(source, ScanIssue::SourceLimit);
            return;
        }
        Err(_) => {
            report.issue(source, ScanIssue::SourceUnavailable);
            return;
        }
    };
    for name in names {
        if !name.to_ascii_lowercase().ends_with(".item") {
            continue;
        }
        let raw = match root.read_relative(&name, MAX_MANIFEST_BYTES) {
            Ok(Some(raw)) => raw,
            _ => {
                report.issue(source, ScanIssue::SourceUnavailable);
                continue;
            }
        };
        match epic_path(&raw.bytes, expected) {
            Ok(Some(p)) => report.path_hint(
                if p.enhanced_name {
                    CandidateSource::EpicEnhancedExecutableNameHint
                } else {
                    source
                },
                &p.path,
            ),
            Ok(None) => {}
            Err(why) => report.issue(source, why),
        }
    }
}

fn append_registry(
    report: &mut ScanReport,
    paths: &mut Vec<PathBuf>,
    source: CandidateSource,
    hive: Hive,
    view: View,
    key: &str,
    name: &str,
) {
    match registry_path(hive, view, key, name) {
        Ok(Some(path)) => {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        Ok(None) => {}
        Err(_) => report.issue(source, ScanIssue::SourceUnavailable),
    }
}

/// Automatic read-only discovery: only fixed local launcher registry fields, Steam
/// manifests and the official Epic ProgramData metadata location, plus Rockstar's
/// documented default folder. No user login, launcher API, remote/drive search or
/// inference of licensing/edition from a path or unverified Epic/Rockstar ID.
pub fn discover_windows() -> ScanReport {
    let mut report = ScanReport::default();
    let mut steam = Vec::new();
    append_registry(
        &mut report,
        &mut steam,
        CandidateSource::SteamLegacyAppIdHint,
        Hive::CurrentUser,
        View::Native,
        r"Software\Valve\Steam",
        "SteamPath",
    );
    for view in [View::X86, View::X64] {
        append_registry(
            &mut report,
            &mut steam,
            CandidateSource::SteamLegacyAppIdHint,
            Hive::LocalMachine,
            view,
            r"Software\Valve\Steam",
            "InstallPath",
        );
    }
    scan_steam(
        &mut report,
        &steam,
        &[
            (STEAM_LEGACY, CandidateSource::SteamLegacyAppIdHint),
            (STEAM_ENHANCED, CandidateSource::SteamEnhancedAppIdHint),
        ],
    );
    match program_data() {
        Ok(data) => scan_epic(
            &mut report,
            &data.join(r"Epic\EpicGamesLauncher\Data\Manifests"),
            CandidateSource::EpicMetadataHint,
            None,
        ),
        Err(_) => report.issue(
            CandidateSource::EpicMetadataHint,
            ScanIssue::SourceUnavailable,
        ),
    }
    let mut rockstar = Vec::new();
    // These known local field names are hints only: there is no verified Rockstar
    // commercial registry identity/manifest contract or product-ID binding here.
    for view in [View::X86, View::X64] {
        append_registry(
            &mut report,
            &mut rockstar,
            CandidateSource::RockstarLocationHint,
            Hive::LocalMachine,
            view,
            r"Software\Rockstar Games\Grand Theft Auto V",
            "InstallFolder",
        );
    }
    if let Ok(files) = program_files() {
        rockstar.push(files.join(r"Rockstar Games\Grand Theft Auto V"));
    }
    for path in rockstar {
        report.path_hint(CandidateSource::RockstarLocationHint, &path);
    }
    report
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    // Only the explicit unique test key and temp metadata root. Production queries
    // cannot be supplied a fixture policy/key or fixture storefront identifier.
    pub(crate) fn discover_epic_hint(epic: &Path) -> ScanReport {
        let mut report = ScanReport::default();
        scan_epic(&mut report, epic, CandidateSource::EpicMetadataHint, None);
        report
    }
    pub(crate) fn discover(key: &str, epic: &Path) -> ScanReport {
        let mut report = ScanReport::default();
        let mut steam = Vec::new();
        append_registry(
            &mut report,
            &mut steam,
            CandidateSource::FixtureSteam,
            Hive::CurrentUser,
            View::Native,
            key,
            "SteamPath",
        );
        scan_steam(
            &mut report,
            &steam,
            &[(900001, CandidateSource::FixtureSteam)],
        );
        scan_epic(
            &mut report,
            epic,
            CandidateSource::FixtureEpic,
            Some(("gge.fixture", "legacy", "fixture_app")),
        );
        let mut rockstar = Vec::new();
        append_registry(
            &mut report,
            &mut rockstar,
            CandidateSource::FixtureRockstar,
            Hive::CurrentUser,
            View::Native,
            key,
            "InstallFolder",
        );
        for path in rockstar {
            report.path_hint(CandidateSource::FixtureRockstar, &path);
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn epic_hint_scope_never_treats_display_or_executable_as_product_identity() {
        let item=br#"{"InstallLocation":"C:\\Fixture","bIsIncompleteInstall":false,"CatalogNamespace":"gge.fixture","CatalogItemId":"legacy","AppName":"fixture_app","LaunchExecutable":"GTA5.exe","DisplayName":"not identity"}"#;
        assert_eq!(
            epic_path(item, Some(("gge.fixture", "legacy", "fixture_app"))).unwrap(),
            Some(EpicPathHint {
                path: PathBuf::from(r"C:\Fixture"),
                enhanced_name: false
            })
        );
        assert_eq!(
            epic_path(item, Some(("different", "legacy", "fixture_app"))).unwrap(),
            None
        );
        // Production policy identifies only a path hint for this relevant name.
        assert_eq!(
            epic_path(item, None).unwrap(),
            Some(EpicPathHint {
                path: PathBuf::from(r"C:\Fixture"),
                enhanced_name: false
            })
        );
        for malformed in [
            br#"["C:\\Fixture",false,"gge.fixture","legacy","fixture_app","GTA5.exe"]"#.as_slice(),
            br#"{"InstallLocation":"C:\\Fixture","InstallLocation":"D:\\Other","bIsIncompleteInstall":false,"CatalogNamespace":"gge.fixture","CatalogItemId":"legacy","AppName":"fixture_app","LaunchExecutable":"GTA5.exe"}"#,
            br#"{"InstallLocation":"C:\\Fixture","bIsIncompleteInstall":true,"CatalogNamespace":"gge.fixture","CatalogItemId":"legacy","AppName":"fixture_app","LaunchExecutable":"GTA5.exe"}"#,
            br#"{"InstallLocation":"\\\\server\\Fixture","bIsIncompleteInstall":false,"CatalogNamespace":"gge.fixture","CatalogItemId":"legacy","AppName":"fixture_app","LaunchExecutable":"GTA5.exe"}"#,
        ] {assert!(epic_path(malformed,None).is_err());}
    }
}

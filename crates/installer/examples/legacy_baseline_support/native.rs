//! An explicit local observation only. The accepted preflight owns the name
//! catalogue; this utility neither discovers arbitrary names nor executes a
//! file. All held native identities stay private to this process.
use super::policy::*;
use gge_installer::{
    discovery::{Candidate, CandidateSource, manual_candidate},
    inspect::{EditionHint, Inspection, ObservedState, preflight_selected},
    native::{FileIdentity, NativeError, NativeRoot, PinnedFile, ProcessState},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;

const USAGE: &str = "legacy_baseline --root <exact absolute local folder> --snapshot|--compare";
#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Snapshot,
    Compare,
}

fn options(args: impl Iterator<Item = OsString>) -> Result<(PathBuf, Mode), &'static str> {
    let (mut root, mut mode) = (None, None);
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--root") if root.is_none() => {
                root = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            Some("--snapshot") if mode.is_none() => mode = Some(Mode::Snapshot),
            Some("--compare") if mode.is_none() => mode = Some(Mode::Compare),
            _ => return Err(USAGE),
        }
    }
    let root = root.ok_or(USAGE)?;
    if !root.is_absolute() {
        return Err(USAGE);
    }
    Ok((root, mode.ok_or(USAGE)?))
}

fn hint(state: ObservedState) -> Hint {
    match state {
        ObservedState::Present => Hint::Present,
        ObservedState::Missing => Hint::Missing,
        ObservedState::Locked => Hint::Locked,
        ObservedState::LinkOrAlias => Hint::LinkOrAlias,
        ObservedState::NonRegular => Hint::NonRegular,
        ObservedState::Invalid => Hint::Invalid,
        ObservedState::Unavailable => Hint::Unavailable,
    }
}
fn reason(state: Hint) -> Reason {
    match state {
        Hint::Locked => Reason::Locked,
        Hint::LinkOrAlias => Reason::LinkOrAlias,
        Hint::NonRegular => Reason::NonRegular,
        Hint::Invalid => Reason::Invalid,
        Hint::Unavailable => Reason::Unavailable,
        Hint::Present | Hint::Missing => Reason::ChangedDuringObservation,
    }
}
fn native_reason(error: NativeError) -> Reason {
    match error {
        NativeError::Locked => Reason::Locked,
        NativeError::LinkOrAlias | NativeError::InvalidPath | NativeError::NotLocal => {
            Reason::LinkOrAlias
        }
        NativeError::NonRegular => Reason::NonRegular,
        NativeError::MalformedPe => Reason::Invalid,
        NativeError::Unusable | NativeError::Limit | NativeError::Unavailable => {
            Reason::Unavailable
        }
    }
}
fn shape(report: &Inspection) -> EditionShape {
    match report.edition_hint {
        EditionHint::LegacyExecutableShape => EditionShape::LegacyExecutableShape,
        EditionHint::EnhancedSourceOrFile => EditionShape::EnhancedRefused,
        EditionHint::Unidentified => EditionShape::Unidentified,
    }
}
fn process(report: &Inspection) -> Process {
    match report.process {
        ProcessState::ClearSnapshot => Process::ClearNameSnapshot,
        ProcessState::Running => Process::Running,
        ProcessState::Unknown => Process::Unknown,
    }
}
fn unknown(reason: Reason) -> Data {
    Data::Unknown { reason }
}

#[derive(Clone, Copy)]
struct Entry {
    name: &'static str,
    role: Role,
    observed: Hint,
}

/// Use the accepted P03.1 preflight's exact original and marker rows. It is
/// deliberately capped at the existing four file rows + eleven marker rows
/// + the gge namespace. A future catalogue change requires explicit review.
fn catalogue(report: &Inspection) -> Vec<Entry> {
    if report.files.len() != 4 || report.mod_markers.len() != 11 {
        return Vec::new();
    }
    let mut rows = Vec::with_capacity(MAX_ROWS);
    rows.extend(report.files.iter().map(|f| Entry {
        name: f.fixed_name,
        role: if f.fixed_name == "GTA5_Enhanced.exe" {
            Role::EnhancedName
        } else {
            Role::ExpectedOriginal
        },
        observed: hint(f.state),
    }));
    rows.extend(report.mod_markers.iter().map(|f| Entry {
        name: f.fixed_name,
        role: Role::ForeignMarker,
        observed: hint(f.state),
    }));
    rows.push(Entry {
        name: "gge",
        role: Role::GgeNamespace,
        observed: hint(report.namespace_state),
    });
    if rows
        .iter()
        .enumerate()
        .any(|(i, r)| rows[..i].iter().any(|old| old.name == r.name))
        || rows
            .iter()
            .filter(|row| row.role == Role::EnhancedName)
            .count()
            != 1
    {
        return Vec::new();
    }
    rows
}

/// Read only the already pinned exact ordinary default stream. Charge the
/// whole admitted length before the first read; failed reads cannot reset the
/// aggregate budget. No hashing of a file exceeding either limit.
pub(crate) fn hash_held(file: &mut PinnedFile<'_>, charged: &mut u64) -> Data {
    if file.verify_no_named_streams().is_err() {
        return unknown(Reason::NamedStreamOrUnverified);
    }
    let bytes = file.len();
    if bytes == 0 {
        return unknown(Reason::Invalid);
    }
    if bytes > MAX_FILE_BYTES {
        return Data::Limit {
            bytes,
            reason: Limit::PerFile,
        };
    }
    let Some(next) = charged.checked_add(bytes).filter(|&n| n <= MAX_TOTAL_BYTES) else {
        return Data::Limit {
            bytes,
            reason: Limit::Aggregate,
        };
    };
    *charged = next;
    let mut hasher = Sha256::new();
    let mut seen = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return unknown(Reason::Unavailable),
        };
        let Some(next) = seen.checked_add(n as u64).filter(|&n| n <= bytes) else {
            return unknown(Reason::ChangedDuringObservation);
        };
        seen = next;
        hasher.update(&buffer[..n]);
    }
    if seen != bytes || file.verify_no_named_streams().is_err() {
        return unknown(Reason::ChangedDuringObservation);
    }
    let digest: [u8; 32] = hasher.finalize().into();
    let mut sha256 = String::with_capacity(64);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        sha256.push(char::from(HEX[usize::from(byte >> 4)]));
        sha256.push(char::from(HEX[usize::from(byte & 15)]));
    }
    Data::Hashed { bytes, sha256 }
}

enum Held<'a> {
    File(PinnedFile<'a>),
    Dir(NativeRoot),
}
impl Held<'_> {
    fn stable(&self) -> bool {
        match self {
            Self::File(file) => file.verify_stable().is_ok(),
            // The held directory's native ancestor and exact-name pins must
            // still be valid. This does not read or prove directory contents.
            Self::Dir(dir) => dir.free_space().is_ok(),
        }
    }
}

fn directory<'a>(
    root: &'a NativeRoot,
    name: &'static str,
) -> (Data, Option<FileIdentity>, Option<Held<'a>>) {
    match root.open_subdir(name) {
        Ok(Some(dir)) => (
            Data::DirectoryPresenceOnly,
            Some(dir.identity()),
            Some(Held::Dir(dir)),
        ),
        Ok(None) => (unknown(Reason::ChangedDuringObservation), None, None),
        Err(error) => (unknown(native_reason(error)), None, None),
    }
}

fn observe<'a>(
    root: &'a NativeRoot,
    entry: Entry,
    charged: &mut u64,
    may_hash: Result<(), Reason>,
) -> (Record<FileIdentity>, Option<Held<'a>>) {
    let (data, identity, held) = match entry.observed {
        Hint::Missing => (Data::Absent, None, None),
        Hint::Present => match may_hash {
            Err(why) => (unknown(why), None, None),
            Ok(()) if entry.role == Role::GgeNamespace => directory(root, entry.name),
            Ok(()) => match root.open_file(entry.name) {
                Ok(Some(mut file)) => {
                    let identifier = file.identity();
                    let data = hash_held(&mut file, charged);
                    (data, Some(identifier), Some(Held::File(file)))
                }
                // The initial and final accepted P03.1 inspections separately
                // verify the expected marker kind. No guessing a directory from
                // an arbitrary file error or enumerating its contents.
                Err(NativeError::NonRegular) if entry.role == Role::ForeignMarker => {
                    directory(root, entry.name)
                }
                Ok(None) => (unknown(Reason::ChangedDuringObservation), None, None),
                Err(error) => (unknown(native_reason(error)), None, None),
            },
        },
        other => (unknown(reason(other)), None, None),
    };
    (
        Record {
            row: Row {
                name: entry.name,
                role: entry.role,
                observed: entry.observed,
                data,
            },
            identity,
        },
        held,
    )
}

fn same_observation(a: &Inspection, b: &Inspection) -> bool {
    a.edition_hint == b.edition_hint
        && a.build == b.build
        && a.files == b.files
        && a.mod_markers == b.mod_markers
        && a.namespace_state == b.namespace_state
        && a.process == b.process
        && a.source_hints == b.source_hints
        && a.source_hints == [CandidateSource::Manual]
}

/// The one root pin stays in the caller across before/after. Within each phase
/// we retain all successfully opened file handles until after the final exact
/// shape recheck. Absent names have no native handle; this is not an atomic
/// directory snapshot or a defense against concurrent intentional changes.
pub(crate) fn capture(root: &NativeRoot, candidate: &Candidate) -> Snapshot<FileIdentity> {
    let initial = preflight_selected(candidate, None);
    let edition = shape(&initial);
    let process_state = process(&initial);
    let build = initial.build.map(|b| b.0);
    let entries = catalogue(&initial);
    let may_hash = if edition != EditionShape::LegacyExecutableShape
        || build.is_none()
        || initial.source_hints != [CandidateSource::Manual]
        || entries.len() != MAX_ROWS
    {
        Err(Reason::LegacyShapeUnverified)
    } else if process_state != Process::ClearNameSnapshot {
        Err(Reason::ProcessNotClear)
    } else {
        Ok(())
    };
    let mut held = Vec::with_capacity(MAX_ROWS);
    let mut records = Vec::with_capacity(entries.len());
    let mut charged = 0u64;
    for entry in entries {
        let (record, pin) = observe(root, entry, &mut charged, may_hash);
        records.push(record);
        held.extend(pin);
    }
    let final_observation = preflight_selected(candidate, None);
    let stable = records.len() == MAX_ROWS
        && root.free_space().is_ok()
        && same_observation(&initial, &final_observation)
        && held.iter().all(Held::stable);
    if !stable {
        // Keep the original marker observation labels, but do not publish
        // hashes/identities from an unstable overall observation as evidence.
        for record in &mut records {
            record.row.data = unknown(Reason::ChangedDuringObservation);
            record.identity = None;
        }
    } else {
        // The extra stream check is tied to the exact held file even after the
        // complete shape recheck. A changed ADS probe is never accepted.
        for pin in &held {
            if let Held::File(file) = pin
                && file.verify_no_named_streams().is_err()
            {
                for record in &mut records {
                    if record.identity == Some(file.identity()) {
                        record.row.data = unknown(Reason::NamedStreamOrUnverified);
                        record.identity = None;
                    }
                }
            }
        }
    }
    Snapshot {
        root: root.identity(),
        shape: edition,
        build,
        process: process_state,
        shape_and_pins_stable: stable,
        records,
        charged_bytes: charged,
    }
}

fn emit(output: &mut impl Write, report: &impl Serialize) -> Result<(), &'static str> {
    serde_json::to_writer(&mut *output, report).map_err(|_| "receipt output failed")?;
    output
        .write_all(b"\n")
        .and_then(|_| output.flush())
        .map_err(|_| "receipt output failed")
}

fn compare_token(input: &mut impl BufRead) -> Result<bool, &'static str> {
    let mut token = Vec::with_capacity(16);
    // No unbounded input allocation or arbitrary command execution.
    input
        .take(16)
        .read_until(b'\n', &mut token)
        .map_err(|_| "operator input unavailable")?;
    Ok(token == b"compare\n" || token == b"compare\r\n")
}

pub(crate) fn run(
    args: impl Iterator<Item = OsString>,
    input: &mut impl BufRead,
    output: &mut impl Write,
    notices: &mut impl Write,
) -> Result<bool, &'static str> {
    let (path, mode) = options(args)?;
    let candidate = manual_candidate(&path).map_err(|_| "exact selected root unavailable")?;
    let root =
        NativeRoot::open(candidate.local_path()).map_err(|_| "exact selected root unavailable")?;
    let first = capture(&root, &candidate);
    let phase = if mode == Mode::Compare {
        "before"
    } else {
        "snapshot"
    };
    emit(output, &first.report(phase))?;
    if mode == Mode::Snapshot {
        return Ok(first.complete());
    }
    writeln!(
        notices,
        "No game is launched or changed by this tool. Only after separately approved activity has finished and the game is closed, type compare and press Enter. EOF or any other input cancels comparison."
    )
    .and_then(|_| notices.flush())
    .map_err(|_| "operator notice unavailable")?;
    if !compare_token(input)? {
        return Err("comparison cancelled; before observation retained");
    }
    // No per-file handles remain from the first phase. The exact selected
    // NativeRoot and candidate identity remain pinned in this process only.
    let second = capture(&root, &candidate);
    let result = compare(&first, &second);
    emit(output, &result)?;
    Ok(result.outcome == Outcome::SameLimitedSet)
}

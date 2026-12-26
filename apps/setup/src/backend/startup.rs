//! Closed read-only startup diagnostics. Only fixed stage/error tokens are
//! suitable for diagnostic output; no file/registry path, SID, user identifier,
//! raw native error, payload content or new mutation authority.
use super::Error;
pub(super) type StartupResult<T> = std::result::Result<T, StartupFailure>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupStage {
    SelfSource,
    LocalKnownFolder,
    LocalRoot,
    ProgramsKnownFolder,
    ProgramsRoot,
    FolderScope,
    LegacyFilesystem,
    RegistryAncestor,
    RegistryParent,
    LegacyRegistration,
    InstallRoot,
    ShortcutCollision,
    RegistryObservation,
    OwnedJournal,
    OwnedObservation,
    Status,
}
impl StartupStage {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SelfSource => "self_source",
            Self::LocalKnownFolder => "local_known_folder",
            Self::LocalRoot => "local_root",
            Self::ProgramsKnownFolder => "programs_known_folder",
            Self::ProgramsRoot => "programs_root",
            Self::FolderScope => "folder_scope",
            Self::LegacyFilesystem => "legacy_filesystem",
            Self::RegistryAncestor => "registry_ancestor",
            Self::RegistryParent => "registry_parent",
            Self::LegacyRegistration => "legacy_registration",
            Self::InstallRoot => "install_root",
            Self::ShortcutCollision => "shortcut_collision",
            Self::RegistryObservation => "registry_observation",
            Self::OwnedJournal => "owned_journal",
            Self::OwnedObservation => "owned_observation",
            Self::Status => "status",
        }
    }
    pub(super) fn check<T>(self, result: std::result::Result<T, Error>) -> StartupResult<T> {
        result.map_err(|error| StartupFailure { stage: self, error })
    }
    pub(super) const fn failure(self, error: Error) -> StartupFailure {
        StartupFailure { stage: self, error }
    }
}

/// The exact closed existing backend error at the read-only startup operation
/// which refused. A logged stage does not infer a deeper native cause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StartupFailure {
    stage: StartupStage,
    error: Error,
}
impl StartupFailure {
    pub const fn stage(self) -> StartupStage {
        self.stage
    }
    pub const fn error(self) -> Error {
        self.error
    }
    pub const fn code(self) -> &'static str {
        self.error.diagnostic_code()
    }
}

impl Error {
    /// A fixed diagnostic token for the exact observed error, without a path,
    /// payload, native error text or new authority.
    pub const fn diagnostic_code(self) -> &'static str {
        match self {
            Error::InvalidPath => "invalid_path",
            Error::NotLocal => "not_local",
            Error::LinkOrAlias => "link_or_alias",
            Error::NonRegular => "non_regular",
            Error::Locked => "locked",
            Error::Conflict => "conflict",
            Error::Unavailable => "unavailable",
            Error::Limit => "limit",
            Error::Integrity => "integrity",
            Error::Source => "source",
            Error::Interrupted => "interrupted",
            Error::Legacy => "legacy",
            Error::Modified => "modified",
            Error::Incomplete => "incomplete",
            Error::Bundle => "bundle",
            Error::WrongAction => "wrong_action",
            Error::Launch => "launch",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_diagnostic_tokens_are_closed_and_preserve_backend_error() {
        use StartupStage::*;
        let stages = [
            SelfSource,
            LocalKnownFolder,
            LocalRoot,
            ProgramsKnownFolder,
            ProgramsRoot,
            FolderScope,
            LegacyFilesystem,
            RegistryAncestor,
            RegistryParent,
            LegacyRegistration,
            InstallRoot,
            ShortcutCollision,
            RegistryObservation,
            OwnedJournal,
            OwnedObservation,
            Status,
        ];
        let errors = [
            Error::InvalidPath,
            Error::NotLocal,
            Error::LinkOrAlias,
            Error::NonRegular,
            Error::Locked,
            Error::Conflict,
            Error::Unavailable,
            Error::Limit,
            Error::Integrity,
            Error::Source,
            Error::Interrupted,
            Error::Legacy,
            Error::Modified,
            Error::Incomplete,
            Error::Bundle,
            Error::WrongAction,
            Error::Launch,
        ];
        let mut stage_codes = std::collections::BTreeSet::new();
        for stage in stages {
            assert!(stage_codes.insert(stage.code()));
        }
        let mut error_codes = std::collections::BTreeSet::new();
        for error in errors {
            let failure = RegistryParent.check::<()>(Err(error)).unwrap_err();
            assert_eq!(failure.stage(), RegistryParent);
            assert_eq!(failure.error(), error);
            assert!(error_codes.insert(failure.code()));
        }
        for token in stage_codes.into_iter().chain(error_codes) {
            assert!(
                !token.is_empty()
                    && token.len() <= 32
                    && token.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            );
        }
        assert_eq!(RegistryParent.check(Ok(7)), Ok(7));
    }
    #[test]
    fn completed_inspection_does_not_invent_install_readiness() {
        use crate::backend::{Status, Token};
        let mut status = Status {
            token: Token {
                local: [1; 16],
                programs: [2; 16],
                root: None,
                owner: None,
                revision: None,
                digest: None,
            },
            install_path: std::path::PathBuf::new(),
            maintenance_path: std::path::PathBuf::new(),
            package_version: None,
            package_sha256: None,
            installed_version: None,
            installed_sha256: None,
            revision: None,
            maintenance_retained: false,
            repair_needed: false,
            can_install: false,
            can_repair: false,
            can_update: false,
            can_uninstall: false,
            can_launch: false,
        };
        assert_eq!(status.startup_code(), "no_bundle");
        status.package_version = Some("0.1.0".into());
        assert_eq!(status.startup_code(), "inactive");
        status.can_install = true;
        assert_eq!(status.startup_code(), "ready");
        status.can_install = false;
        status.installed_version = Some("0.1.0".into());
        assert_eq!(status.startup_code(), "installed");
        status.repair_needed = true;
        assert_eq!(status.startup_code(), "repair_needed");
        status.package_version = None;
        assert_eq!(status.startup_code(), "no_bundle");
    }
}

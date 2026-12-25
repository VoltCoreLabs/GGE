//! Native read-only discovery UI state and bounded presentation of the existing
//! installer inspection results. Selection is explicit; nothing grants authority.
use gge_installer::discovery::{Candidate, CandidateSource, ScanIssue, ScanReport};
use gge_installer::inspect::{Blocker, EditionHint, Inspection, ObservedState, PackageStatus};
use gge_installer::native::{NativeError, ProcessState};
use std::sync::Arc;
#[derive(Default)]
pub(crate) struct Diagnostics {
    candidates: Vec<Arc<Candidate>>,
    issues: Vec<(CandidateSource, ScanIssue)>,
    selected: Option<usize>,
    inspection: Option<Inspection>,
    busy: bool,
    sequence: u64,
    scanned: bool,
    failed: bool,
}
impl Diagnostics {
    pub(crate) fn start(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.sequence = self.sequence.saturating_add(1);
        self.busy = true;
        self.failed = false;
        true
    }
    pub(crate) fn cancel(&mut self) {
        self.busy = false;
    }
    pub(crate) fn accept_scan(&mut self, report: ScanReport) {
        self.issues = report.issues().to_vec();
        self.candidates = report.into_candidates().into_iter().map(Arc::new).collect();
        self.selected = None;
        self.inspection = None;
        self.busy = false;
        self.scanned = true;
    }
    pub(crate) fn accept_manual(&mut self, result: Result<Candidate, NativeError>) {
        self.busy = false;
        self.selected = None;
        self.inspection = None;
        match result {
            Ok(candidate) => {
                // Explicit manual candidate replaces an earlier manual list only if
                // capacity would otherwise be exceeded; automatic candidates remain
                // evidence hints, not selected roots.
                if self.candidates.len() >= 32 {
                    self.candidates.clear();
                }
                self.candidates.push(Arc::new(candidate));
                self.scanned = true;
            }
            Err(_) => self.failed = true,
        }
    }
    pub(crate) fn accept_inspection(&mut self, index: usize, inspection: Inspection) {
        self.busy = false;
        self.selected = Some(index);
        self.inspection = Some(inspection);
    }
    pub(crate) fn candidate(&self, index: usize) -> Option<Arc<Candidate>> {
        self.candidates.get(index).cloned()
    }
    pub(crate) fn selected(&self) -> Option<usize> {
        self.selected
    }
    pub(crate) fn candidates(&self) -> &[Arc<Candidate>] {
        &self.candidates
    }
    pub(crate) fn inspection(&self) -> Option<&Inspection> {
        self.inspection.as_ref()
    }
    pub(crate) fn binding(&self) -> (u64, bool, Option<usize>) {
        (self.sequence, self.busy, self.selected)
    }
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }
    pub(crate) fn status(&self, en: bool) -> String {
        if self.busy {
            return l(
                en,
                "Проверяем локальные источники…",
                "Inspecting local sources…",
            )
            .into();
        }
        if self.failed {
            return l(
                en,
                "Папка недоступна или не прошла проверку пути.",
                "Folder unavailable or path verification refused.",
            )
            .into();
        }
        if !self.scanned {
            return l(en, "Копия игры не проверена.", "Game copy not checked.").into();
        }
        format!(
            "{}: {} · {}: {}",
            l(en, "Кандидаты (подсказки)", "Candidate hints"),
            self.candidates.len(),
            l(en, "Проблемы источников", "Source issues"),
            self.issues.len()
        )
    }
}
fn l(en: bool, ru: &'static str, english: &'static str) -> &'static str {
    if en { english } else { ru }
}
pub(crate) fn source(source: CandidateSource, en: bool) -> &'static str {
    match source {
        CandidateSource::SteamLegacyAppIdHint => {
            l(en, "Steam Legacy (подсказка)", "Steam Legacy hint")
        }
        CandidateSource::SteamEnhancedAppIdHint => {
            l(en, "Steam Enhanced (подсказка)", "Steam Enhanced hint")
        }
        CandidateSource::EpicMetadataHint => l(en, "Epic (метаданные)", "Epic metadata hint"),
        CandidateSource::EpicEnhancedExecutableNameHint => l(
            en,
            "Epic Enhanced (имя файла)",
            "Epic Enhanced executable hint",
        ),
        CandidateSource::RockstarLocationHint => {
            l(en, "Rockstar (местоположение)", "Rockstar location hint")
        }
        CandidateSource::Manual => l(en, "Выбрано вручную", "Manually selected"),
    }
}
fn observed(value: ObservedState, en: bool) -> &'static str {
    match value {
        ObservedState::Present => l(en, "Присутствует", "Present"),
        ObservedState::Missing => l(en, "Отсутствует", "Missing"),
        ObservedState::Locked => l(en, "Заблокирован", "Locked"),
        ObservedState::LinkOrAlias => l(en, "Ссылка или псевдоним", "Link or alias"),
        ObservedState::NonRegular => l(en, "Необычный тип", "Nonregular"),
        ObservedState::Invalid => l(en, "Недопустимый", "Invalid"),
        ObservedState::Unavailable => l(en, "Недоступно", "Unavailable"),
    }
}
fn blocker(value: Blocker, en: bool) -> &'static str {
    match value {
        Blocker::RootUnavailable => l(en, "Корневая папка недоступна", "Root unavailable"),
        Blocker::EnhancedUnsupported => l(en, "Enhanced не поддерживается", "Enhanced unsupported"),
        Blocker::EditionUnverified => l(en, "Редакция не подтверждена", "Edition unverified"),
        Blocker::BuildUnverified => l(en, "Сборка не подтверждена", "Build unverified"),
        Blocker::StorefrontUnverified => l(en, "Магазин не подтверждён", "Storefront unverified"),
        Blocker::NoReviewedAdapter => l(en, "Нет проверенного адаптера", "No reviewed adapter"),
        Blocker::ExpectedFileMissing => {
            l(en, "Отсутствует ожидаемый файл", "Expected file missing")
        }
        Blocker::InvalidFile => l(en, "Недопустимый файл", "Invalid file"),
        Blocker::InvalidExecutable => l(en, "Недопустимый исполняемый файл", "Invalid executable"),
        Blocker::UnsafePath => l(en, "Небезопасный путь", "Unsafe path"),
        Blocker::Locked => l(en, "Файл заблокирован", "File locked"),
        Blocker::SourceUnreadable => l(en, "Источник нечитаем", "Source unreadable"),
        Blocker::ForeignGraphicsMarker => l(
            en,
            "Признак стороннего графического мода",
            "Foreign graphics mod marker",
        ),
        Blocker::RunningGame => l(
            en,
            "Замечен запущенный процесс игры",
            "Recognized game process observed",
        ),
        Blocker::ProcessStateUnknown => l(
            en,
            "Состояние процессов неизвестно",
            "Process state unknown",
        ),
        Blocker::FreeSpaceUnknown => l(en, "Свободное место неизвестно", "Free space unknown"),
        Blocker::InsufficientSpace => l(en, "Недостаточно места", "Insufficient space"),
        Blocker::PackageUnavailable => l(en, "Пакет недоступен", "Package unavailable"),
        Blocker::PackageUnverified => l(en, "Пакет не подтверждён", "Package unverified"),
        Blocker::PackageOverlapsGame => l(
            en,
            "Пакет пересекается с каталогом игры",
            "Package overlaps game",
        ),
        Blocker::TargetCollision => l(en, "Конфликт целевых файлов", "Target collision"),
        Blocker::TargetUnavailable => l(en, "Целевые файлы недоступны", "Target unavailable"),
        Blocker::OwnershipUnavailable => {
            l(en, "Владение файлами не доказано", "Ownership unavailable")
        }
    }
}
pub(crate) fn report_lines(report: &Inspection, en: bool) -> Vec<String> {
    let unknown = l(en, "Недоступно", "Unavailable");
    let edition = match report.edition_hint {
        EditionHint::Unidentified => l(en, "Не определена", "Unidentified"),
        EditionHint::EnhancedSourceOrFile => l(
            en,
            "Признак Enhanced, не поддерживается",
            "Enhanced hint, unsupported",
        ),
        EditionHint::LegacyExecutableShape => l(
            en,
            "Признак Legacy, не подтверждён",
            "Legacy shape, unverified",
        ),
    };
    let version = report
        .build
        .map(|b| format!("{}.{}.{}.{}", b.0[0], b.0[1], b.0[2], b.0[3]))
        .unwrap_or(unknown.into());
    let process = match report.process {
        ProcessState::ClearSnapshot => l(
            en,
            "В снимке нет известных имён; это не гарантия остановки",
            "No recognized name in snapshot; not proof game stopped",
        ),
        ProcessState::Running => l(
            en,
            "Замечен известный процесс",
            "Recognized process observed",
        ),
        ProcessState::Unknown => unknown,
    };
    let package = match report.package {
        PackageStatus::NotSelected => l(en, "Не выбран", "Not selected"),
        PackageStatus::Unavailable => unknown,
        PackageStatus::Refused(_) => l(en, "Проверка отклонена", "Verification refused"),
        PackageStatus::Verified => l(
            en,
            "Подписанные байты проверены; не разрешение установки",
            "Signed bytes verified; not install authorization",
        ),
    };
    let mut rows = vec![
        format!("{}: {edition}", l(en, "Редакция", "Edition hint")),
        format!(
            "{}: {version}",
            l(
                en,
                "Наблюдаемая версия (не подтверждение совместимости)",
                "Observed version (not compatibility proof)"
            )
        ),
        format!(
            "{}: {}",
            l(en, "Свободное место, байт", "Observed free bytes"),
            report
                .free_bytes
                .map(|n| n.to_string())
                .unwrap_or(unknown.into())
        ),
        format!(
            "{}: {process}",
            l(en, "Снимок процессов", "Process snapshot")
        ),
        format!("{}: {package}", l(en, "Пакет", "Package")),
        format!(
            "{}: {}",
            l(en, "Пространство gge", "gge namespace"),
            observed(report.namespace_state, en)
        ),
    ];
    rows.extend(
        report
            .files
            .iter()
            .chain(&report.mod_markers)
            .map(|f| format!("{} · {}", f.fixed_name, observed(f.state, en))),
    );
    rows.extend(
        report
            .blockers
            .iter()
            .map(|b| format!("{}: {}", l(en, "Ограничение", "Blocker"), blocker(*b, en))),
    );
    rows.push(
        l(
            en,
            "Игровая установка недоступна. Никакие файлы игры не изменены.",
            "Game installation unavailable. No game files changed.",
        )
        .into(),
    );
    rows
}

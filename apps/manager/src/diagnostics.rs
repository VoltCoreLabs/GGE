//! Native read-only discovery UI state and bounded presentation of the existing
//! installer inspection results. Selection is explicit; nothing grants authority.
use gge_installer::discovery::{Candidate, CandidateSource, ScanIssue, ScanReport};
use gge_installer::inspect::{
    Blocker, ConflictCategory, ConflictCounts, ConflictGroup, ConflictRow, ConflictState,
    EditionHint, GraphicsConflicts, Inspection, ObservedState, PackageStatus,
};
use gge_installer::native::{NativeError, ProcessState};
use std::sync::Arc;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiagnosticTicket(u64);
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
    pub(crate) fn start(&mut self) -> Option<DiagnosticTicket> {
        if self.busy {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.busy = true;
        self.failed = false;
        // Never keep previous inspection rows actionable or visible during
        // a recheck, discovery, or explicit folder chooser (even if canceled).
        self.inspection = None;
        Some(DiagnosticTicket(self.sequence))
    }
    fn current(&self, ticket: DiagnosticTicket) -> bool {
        self.busy && self.sequence == ticket.0
    }
    pub(crate) fn cancel(&mut self, ticket: DiagnosticTicket) {
        if self.current(ticket) {
            self.busy = false;
        }
    }
    pub(crate) fn accept_scan(&mut self, ticket: DiagnosticTicket, report: ScanReport) {
        if !self.current(ticket) {
            return;
        }
        self.issues = report.issues().to_vec();
        self.candidates = report.into_candidates().into_iter().map(Arc::new).collect();
        self.selected = None;
        self.inspection = None;
        self.busy = false;
        self.scanned = true;
    }
    pub(crate) fn accept_manual(
        &mut self,
        ticket: DiagnosticTicket,
        result: Result<Candidate, NativeError>,
    ) {
        if !self.current(ticket) {
            return;
        }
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
    pub(crate) fn accept_inspection(
        &mut self,
        ticket: DiagnosticTicket,
        index: usize,
        expected: &Arc<Candidate>,
        inspection: Inspection,
    ) {
        if !self.current(ticket) {
            return;
        }
        self.busy = false;
        if !self
            .candidates
            .get(index)
            .is_some_and(|candidate| Arc::ptr_eq(candidate, expected))
        {
            self.selected = None;
            self.inspection = None;
            self.failed = true;
            return;
        }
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
    /// Completed selected-root snapshot only. The exact candidate pointer and
    /// sequence were checked by accept_inspection; start retires the report.
    pub(crate) fn support_inspection(&self) -> Option<&Inspection> {
        if self.busy || self.failed {
            return None;
        }
        self.candidates.get(self.selected?)?;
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
pub(crate) fn conflict_state(report: &GraphicsConflicts, en: bool) -> &'static str {
    match report.state {
        ConflictState::NoKnownMarkersObserved => l(
            en,
            "Известные имена не обнаружены. Это не проверка совместимости и не полный список модов.",
            "No known marker names observed. This is not compatibility clearance or a complete mod inventory.",
        ),
        ConflictState::MarkersObserved => l(
            en,
            "Известные имена обнаружены: возможный конфликт. Не подтверждает мод или его загрузку.",
            "Known marker names observed: possible conflict. No vendor or loaded-mod proof.",
        ),
        ConflictState::Unknown => l(
            en,
            "Неизвестно: неполная или неоднозначная проверка, либо владение gge не доказано. Установка недоступна.",
            "Unknown: incomplete or ambiguous check, or gge ownership unproven. Installation unavailable.",
        ),
    }
}
fn conflict_category(category: ConflictCategory, en: bool) -> &'static str {
    match category {
        ConflictCategory::GraphicsProxy => l(
            en,
            "Имена графических прокси (не определяют мод)",
            "Graphics proxy names (not mod identity)",
        ),
        ConflictCategory::ReShadeNameHint => l(
            en,
            "Имена, характерные для ReShade (подсказки)",
            "ReShade-related names (hints)",
        ),
        ConflictCategory::EnbNameHint => l(
            en,
            "Имена, характерные для ENB (подсказки)",
            "ENB-related names (hints)",
        ),
        ConflictCategory::OtherLoaderNameHint => l(
            en,
            "Другие имена загрузчиков (подсказки)",
            "Other loader names (hints)",
        ),
    }
}
pub(crate) fn conflict_counts(counts: ConflictCounts, en: bool) -> String {
    format!(
        "{}: {} · {}: {} · {}: {}",
        l(en, "Обнаружено", "Observed"),
        counts.present,
        l(en, "Отсутствует", "Absent"),
        counts.missing,
        l(en, "Неизвестно", "Unknown"),
        counts.unknown
    )
}
pub(crate) fn conflict_group(group: ConflictGroup, en: bool) -> String {
    format!(
        "{} · {}",
        conflict_category(group.category, en),
        conflict_counts(group.counts, en)
    )
}
pub(crate) fn conflict_row(row: ConflictRow, en: bool) -> String {
    format!("{} · {}", row.fixed_name, observed(row.state, en))
}
pub(crate) fn conflict_namespace(report: &GraphicsConflicts, en: bool) -> String {
    format!(
        "gge · {} · {}",
        observed(report.gge_namespace, en),
        l(
            en,
            "Наличие не подтверждает владение GGE; ничего не удаляется.",
            "Presence does not prove GGE ownership; nothing is removed."
        )
    )
}
pub(crate) fn conflict_scope(report: &GraphicsConflicts, en: bool) -> &'static str {
    if report.legacy_shape_complete {
        l(
            en,
            "Наблюдаемая форма Legacy; сборка и совместимость не подтверждены.",
            "Observed Legacy-shaped root; build and compatibility unverified.",
        )
    } else {
        l(
            en,
            "Выбранная папка не прошла полную проверку формы Legacy.",
            "Selected root has not passed the complete Legacy-shape check.",
        )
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

//! A local read-only explanation of the actual currently observed maintenance
//! status. It never opens a journal, returns a mutation token, or authorizes
//! recovery from incomplete/foreign state. Repair remains the existing action.
use crate::backend::{Action, Error, StartupFailure, Status};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Failure {
    Inspection(StartupFailure),
    Confirmation,
    Action(Action, Error),
    RecoveryReview(Error),
    RecoveryFinalization(Error),
    RecoveryResumeReview(Error),
    RecoveryResume(Error),
    RecoveryBackupsReview(Error),
    RecoveryBackupsFinalization(Error),
    Launch(Error),
    RevealManager(Error),
}
impl Failure {
    pub(super) const fn error(self) -> Error {
        match self {
            Self::Inspection(failure) => failure.error(),
            Self::Confirmation => Error::Conflict,
            Self::Action(_, error)
            | Self::RecoveryReview(error)
            | Self::RecoveryFinalization(error)
            | Self::RecoveryResumeReview(error)
            | Self::RecoveryResume(error)
            | Self::RecoveryBackupsReview(error)
            | Self::RecoveryBackupsFinalization(error)
            | Self::Launch(error)
            | Self::RevealManager(error) => error,
        }
    }
    pub(super) const fn stage(self) -> &'static str {
        match self {
            Self::Inspection(failure) => failure.stage().code(),
            Self::Confirmation => "confirmation",
            Self::Action(Action::Install, _) => "apply_install",
            Self::Action(Action::Repair, _) => "apply_repair",
            Self::Action(Action::Update, _) => "apply_update",
            Self::Action(Action::Uninstall, _) => "apply_uninstall",
            Self::RecoveryReview(_) => "review_update_finalization",
            Self::RecoveryFinalization(_) => "finalize_update_receipt",
            Self::RecoveryResumeReview(_) => "review_backup_cut",
            Self::RecoveryResume(_) => "resume_backup_cut",
            Self::RecoveryBackupsReview(_) => "review_applied_backups",
            Self::RecoveryBackupsFinalization(_) => "finalize_applied_backups",
            Self::Launch(_) => "launch_manager",
            Self::RevealManager(_) => "reveal_manager_in_explorer",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MaintenanceGuidance {
    Interrupted,
    Incomplete,
    Unverified,
    Locked,
    Legacy,
    Refresh,
    Source,
    Limit,
    RepairAvailable,
    RepairUnavailable,
    NoBundle,
    InactiveUnavailable,
}
fn l(en: bool, ru: &'static str, english: &'static str) -> &'static str {
    if en { english } else { ru }
}
impl MaintenanceGuidance {
    pub(super) fn current(failure: Option<Failure>, status: Option<&Status>) -> Option<Self> {
        if let Some(failure) = failure {
            return Some(Self::from_error(failure.error()));
        }
        let status = status?;
        if status.repair_needed {
            // Neither absent bytes alone nor a matching filename authorizes
            // Repair. The existing validated receipt and its exact backend
            // eligibility are the sole authority, including capacity/source.
            return Some(if status.installed_version.is_some() && status.can_repair {
                Self::RepairAvailable
            } else {
                Self::RepairUnavailable
            });
        }
        if status.package_version.is_none() {
            return Some(Self::NoBundle);
        }
        if status.installed_version.is_none() && !status.can_install {
            return Some(Self::InactiveUnavailable);
        }
        None
    }
    const fn from_error(error: Error) -> Self {
        match error {
            Error::Interrupted => Self::Interrupted,
            Error::Incomplete => Self::Incomplete,
            Error::Locked => Self::Locked,
            Error::Legacy => Self::Legacy,
            Error::Conflict | Error::WrongAction | Error::Launch => Self::Refresh,
            Error::Bundle | Error::Source => Self::Source,
            Error::Limit => Self::Limit,
            Error::Integrity
            | Error::Modified
            | Error::LinkOrAlias
            | Error::NonRegular
            | Error::InvalidPath
            | Error::NotLocal
            | Error::Unavailable => Self::Unverified,
        }
    }
    pub(super) fn title(self, en: bool) -> &'static str {
        match self {
            Self::Interrupted => l(
                en,
                "Операция прервана; возможны частичные изменения",
                "Interrupted operation; partial changes possible",
            ),
            Self::Incomplete => l(
                en,
                "Незавершённое либо неподтверждённое состояние",
                "Incomplete or unverified state",
            ),
            Self::Unverified => l(
                en,
                "Безопасное состояние не подтверждено",
                "Safe maintenance state not verified",
            ),
            Self::Locked => l(
                en,
                "Локальная проверка заблокирована",
                "Local inspection blocked by a lock",
            ),
            Self::Legacy => l(
                en,
                "Обнаружен известный признак прежней установки",
                "Known legacy installation hint observed",
            ),
            Self::Refresh => l(
                en,
                "Требуется новая проверка состояния",
                "A fresh inspection is required",
            ),
            Self::Source => l(
                en,
                "Источник Setup или пакет не подтверждён",
                "Setup source or bundle not verified",
            ),
            Self::Limit => l(
                en,
                "Достигнут предел проверки или операции",
                "Inspection or operation limit reached",
            ),
            Self::RepairAvailable => l(
                en,
                "Отсутствуют ожидаемые собственные файлы или запись; доступно проверенное восстановление",
                "Expected owned artifacts are missing; verified Repair is available",
            ),
            Self::RepairUnavailable => l(
                en,
                "Отсутствуют ожидаемые артефакты; восстановление этим Setup недоступно",
                "Expected artifacts are missing; Repair is unavailable with this Setup",
            ),
            Self::NoBundle => l(
                en,
                "Нет проверенного встроенного пакета",
                "No verified embedded bundle",
            ),
            Self::InactiveUnavailable => l(
                en,
                "Нет активной установки; новая установка не разрешена",
                "No active installation; a new install is not authorized",
            ),
        }
    }
    pub(super) fn next(self, en: bool) -> &'static str {
        match self {
            Self::Interrupted | Self::Incomplete | Self::Unverified => l(
                en,
                "Не повторяйте установку, не удаляйте и не заменяйте файлы, журнал или оставшиеся копии. Сохраните текущее состояние и сообщите код поддержки. «Проверить состояние» только заново читает данные; автоматическое восстановление и откат недоступны.",
                "Do not repeat installation or delete or replace files, the journal, or retained copies. Preserve the current state and share the support code. Refresh status only re-inspects; automatic recovery and rollback are unavailable.",
            ),
            Self::Locked => l(
                en,
                "Закройте известный работающий Manager или другой экземпляр Setup, не завершайте чужие процессы. Затем выберите «Проверить состояние». Не удаляйте файлы блокировки.",
                "Close the known running Manager or another Setup instance, not unrelated processes. Then choose Refresh status. Do not remove lock files.",
            ),
            Self::Legacy => l(
                en,
                "Не принимайте существующие файлы за собственность GGE. Проверьте прежнюю установку и её штатный способ обслуживания отдельно; этот Setup её не изменяет. Затем проверьте состояние заново.",
                "Do not adopt existing files as GGE-owned. Review the previous installation and its own maintenance procedure separately; this Setup does not change it. Then refresh status.",
            ),
            Self::Refresh => l(
                en,
                "Выберите «Проверить состояние» и заново оцените доступные действия. Не повторяйте предыдущую операцию автоматически и не меняйте журнал вручную.",
                "Choose Refresh status and review the newly available actions. Do not retry the previous operation automatically or edit the journal manually.",
            ),
            Self::Source | Self::NoBundle => l(
                en,
                "Используйте только проверенный Setup с подходящим пакетом. Не заменяйте существующие установленные файлы или служебные копии вручную; затем проверьте состояние.",
                "Use only a verified Setup with the appropriate bundle. Do not manually replace existing installed files or maintenance copies; then refresh status.",
            ),
            Self::Limit | Self::InactiveUnavailable => l(
                en,
                "Не очищайте историю для обхода предела. Проверьте доступное место и текущий статус; если действие всё ещё недоступно, нужна поддержка. Не удаляйте служебные данные вручную.",
                "Do not clear history to bypass a limit. Check available space and refresh status; if the action remains unavailable, seek support. Do not manually delete maintenance data.",
            ),
            Self::RepairAvailable => l(
                en,
                "«Восстановить» требует отдельного подтверждения точной текущей ревизии и восстанавливает только отсутствующие подтверждённые артефакты. Это не откат прерванной операции.",
                "Repair requires separate confirmation of the exact current revision and restores only missing verified artifacts. It is not rollback of an interrupted operation.",
            ),
            Self::RepairUnavailable => l(
                en,
                "Проверьте точный пакет, источник Setup и предел истории; если подходящее восстановление недоступно, обратитесь в поддержку. Используйте только действия, разрешённые текущим состоянием. Не обходите журнал и не заменяйте файлы вручную.",
                "Review the exact bundle, Setup source and history limit; seek support if eligible Repair remains unavailable. Use only actions allowed by the current state. Do not bypass the journal or replace files manually.",
            ),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_maintenance_is_never_presented_as_eligible_repair() {
        let cases = [
            (Error::Interrupted, MaintenanceGuidance::Interrupted),
            (Error::Incomplete, MaintenanceGuidance::Incomplete),
            (Error::Integrity, MaintenanceGuidance::Unverified),
            (Error::Modified, MaintenanceGuidance::Unverified),
            (Error::Locked, MaintenanceGuidance::Locked),
            (Error::Conflict, MaintenanceGuidance::Refresh),
            (Error::Source, MaintenanceGuidance::Source),
        ];
        for (error, expected) in cases {
            let failure = Failure::Action(Action::Repair, error);
            let guidance = MaintenanceGuidance::current(Some(failure), None).unwrap();
            assert_eq!(guidance, expected);
            assert_eq!(failure.stage(), "apply_repair");
            assert!(!failure.error().diagnostic_code().is_empty());
            assert_ne!(guidance.title(false), guidance.title(true));
            assert_ne!(guidance.next(false), guidance.next(true));
        }
        assert_eq!(MaintenanceGuidance::current(None, None), None);
    }
}

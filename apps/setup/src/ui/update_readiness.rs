//! Local read-only Update presentation. Display only the verified inspection's
//! expected receipt and this running Setup's embedded package. This never
//! imports, downloads, executes, or authenticates an external release.
use crate::backend::{Status, UpdateReadiness as R};

fn l(en: bool, ru: &'static str, english: &'static str) -> &'static str {
    if en { english } else { ru }
}
pub(super) fn description(value: R, en: bool) -> &'static str {
    match value {
        R::NoBundle => l(
            en,
            "Обновление недоступно: нет проверенного встроенного пакета.",
            "Update unavailable: no verified embedded bundle.",
        ),
        R::NoActive => l(
            en,
            "Обновление недоступно: нет активной подтверждённой установки.",
            "Update unavailable: no active verified installation.",
        ),
        R::RepairRequired => l(
            en,
            "Обновление недоступно: сначала требуется проверенное восстановление отсутствующих собственных артефактов.",
            "Update unavailable: verified Repair of missing owned artifacts is required first.",
        ),
        R::HistoryReserve => l(
            en,
            "Обновление недоступно: достигнут резерв истории для удаления либо предел истории.",
            "Update unavailable: the uninstall history reserve or history limit has been reached.",
        ),
        R::SamePayload => l(
            en,
            "Обновление недоступно: этот же точный пакет Manager уже установлен.",
            "Update unavailable: this exact Manager payload is already installed.",
        ),
        R::OlderPackage => l(
            en,
            "Обновление недоступно: пакет старее подтверждённой установленной версии.",
            "Update unavailable: the package is older than the verified installed version.",
        ),
        R::EligibleNewer => l(
            en,
            "Этот Setup содержит более новую версию с отличающимися байтами Manager. Для локального обновления требуется отдельное подтверждение.",
            "This Setup contains a newer version with different Manager bytes. Local Update requires separate confirmation.",
        ),
        R::EligibleSameVersion => l(
            en,
            "Этот Setup содержит другой пакет той же версии, не более новую версию. Требуется отдельное подтверждение локального обновления.",
            "This Setup contains a different payload of the same version, not a newer version. Local Update requires separate confirmation.",
        ),
        R::Unavailable => l(
            en,
            "Обновление недоступно: проверка не подтвердила готовность. См. состояние и рекомендации по обслуживанию.",
            "Update unavailable: inspection did not establish readiness. See status and maintenance guidance.",
        ),
    }
}
pub(super) fn current(status: &Status, en: bool) -> String {
    match (&status.installed_version, &status.installed_sha256) {
        (Some(version), Some(hash)) => format!(
            "{}: {version} · {}: {hash}",
            l(
                en,
                "Подтверждённая активная ревизия Manager",
                "Verified active Manager receipt"
            ),
            l(en, "Ожидаемый SHA-256", "Expected SHA-256")
        ),
        (None, None) => l(
            en,
            "Нет активной ревизии Manager.",
            "No active Manager receipt.",
        )
        .into(),
        _ => l(
            en,
            "Текущая ревизия Manager недоступна.",
            "Current Manager receipt unavailable.",
        )
        .into(),
    }
}
pub(super) fn proposed(status: &Status, en: bool) -> String {
    match (&status.package_version, &status.package_sha256) {
        (Some(version), Some(hash)) => format!(
            "{}: {version} · SHA-256: {hash}",
            l(
                en,
                "Пакет Manager в этом Setup",
                "Manager payload in this Setup"
            )
        ),
        _ => l(
            en,
            "Пакет Manager в этом Setup недоступен.",
            "Manager payload in this Setup unavailable.",
        )
        .into(),
    }
}

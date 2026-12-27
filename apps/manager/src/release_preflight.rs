//! Explicit local, read-only qualification. The expected release receipt is an
//! independent user input, never derived from the selected executable.
use gge_installer::{
    native::{
        MAX_HASH_BYTES, NativeRoot,
        authenticode::{ArtifactRole, Disposition, Error, ExpectedArtifact, qualify_consumer},
    },
    preflight::Sha256,
};
use std::path::Path;

pub(crate) const MAX_RECEIPT_BYTES: usize = 98;

pub(crate) fn filename(role: ArtifactRole) -> &'static str {
    match role {
        ArtifactRole::Manager => "gge-manager.exe",
        ArtifactRole::Setup => "Setup.exe",
    }
}

fn decimal(text: &str) -> Option<u64> {
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

pub(crate) struct Receipt {
    role: ArtifactRole,
    expected: ExpectedArtifact,
}

pub(crate) fn expected(role: ArtifactRole, text: &str) -> Option<Receipt> {
    if text.len() > MAX_RECEIPT_BYTES || !text.is_ascii() {
        return None;
    }
    let mut fields = text.split(' ');
    let mut version_parts = fields.next()?.split('.');
    let mut version = [0; 4];
    for part in &mut version {
        *part = decimal(version_parts.next()?)?.try_into().ok()?;
    }
    if version_parts.next().is_some() {
        return None;
    }
    let bytes = decimal(fields.next()?)?;
    let hash = fields.next()?.as_bytes();
    if fields.next().is_some() || hash.len() != 64 || !(1..=MAX_HASH_BYTES).contains(&bytes) {
        return None;
    }
    let (pairs, remainder) = hash.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut digest = [0; 32];
    for (out, pair) in digest.iter_mut().zip(pairs) {
        *out = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    let expected = ExpectedArtifact::new(role, version, bytes, Sha256(digest)).ok()?;
    Some(Receipt { role, expected })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Cancelled,
    WrongFile,
    Missing,
    Refused,
    Mismatch,
    ManifestRejected,
    ProviderUnavailable,
    SourceChanged,
    Observed {
        role: ArtifactRole,
        version: [u16; 4],
        size: u64,
        embedded_certificate_table: bool,
        disposition: Disposition,
    },
}

fn parent_for(path: &Path, role: ArtifactRole) -> Option<&Path> {
    if !path.is_absolute() || path.file_name()?.to_str()? != filename(role) {
        return None;
    }
    path.parent()
}

pub(crate) fn inspect(path: &Path, receipt: Receipt) -> Outcome {
    let Receipt { role, expected } = receipt;
    let Some(parent) = parent_for(path, role) else {
        return Outcome::WrongFile;
    };
    let Ok(root) = NativeRoot::open(parent) else {
        return Outcome::Refused;
    };
    if root.path().join(filename(role)).as_os_str() != path.as_os_str() {
        return Outcome::WrongFile;
    }
    match qualify_consumer(&root, expected) {
        Ok(report) if report.artifact.role == role => Outcome::Observed {
            role,
            version: report.artifact.version.0,
            size: report.artifact.bytes,
            embedded_certificate_table: report.embedded_certificate_table_present,
            disposition: report.artifact.disposition,
        },
        Ok(_) | Err(Error::ArtifactMismatch) => Outcome::Mismatch,
        Err(Error::Missing) => Outcome::Missing,
        Err(Error::Manifest(_)) => Outcome::ManifestRejected,
        Err(Error::ProviderUnavailable) => Outcome::ProviderUnavailable,
        Err(Error::SourceChanged(_)) => Outcome::SourceChanged,
        Err(Error::Native(_) | Error::InvalidExpected) => Outcome::Refused,
    }
}

impl Outcome {
    pub(crate) fn status(self, english: bool) -> String {
        let label = |ru: &'static str, en: &'static str| if english { en } else { ru };
        let constant = match self {
            Self::Cancelled => label("Выбор отменён.", "Selection cancelled."),
            Self::WrongFile => label(
                "Нужно выбрать точное имя файла для этой роли.",
                "Select the exact filename for this role.",
            ),
            Self::Missing => label("Выбранный файл не найден.", "Selected file was not found."),
            Self::Refused => label(
                "Не удалось безопасно прочитать выбранный файл.",
                "The selected file could not be read safely.",
            ),
            Self::Mismatch => label(
                "Файл не совпадает с указанной квитанцией.",
                "The file does not match the supplied receipt.",
            ),
            Self::ManifestRejected => label(
                "Манифест выпуска не подтверждён.",
                "The release manifest could not be qualified.",
            ),
            Self::ProviderUnavailable => label(
                "Офлайн-проверка подписи недоступна.",
                "Offline signature verification is unavailable.",
            ),
            Self::SourceChanged => label(
                "Файл изменился или его неизменность не подтверждена.",
                "The file changed or its stability could not be proved.",
            ),
            Self::Observed {
                role,
                version: [major, minor, patch, build],
                size,
                embedded_certificate_table,
                disposition,
            } => {
                let signature = match disposition {
                    Disposition::NoSignatureObserved => {
                        label("Подпись не обнаружена.", "No signature observed.")
                    }
                    Disposition::OfflineChainOrRevocationUnavailable => label(
                        "Цепочка подписи или отзыв не проверены офлайн.",
                        "The signature chain or revocation could not be checked offline.",
                    ),
                    Disposition::OsTrustRefused => {
                        label("Windows отклонила доверие.", "Windows refused trust.")
                    }
                    Disposition::ProviderStateUncertain => label(
                        "Результат проверки Windows не подтверждён.",
                        "The Windows trust result is unqualified.",
                    ),
                    Disposition::SignerIdentityUnavailable => label(
                        "Не удалось подтвердить подписанта.",
                        "The signer identity could not be qualified.",
                    ),
                    Disposition::MultipleSignaturesUnqualified => label(
                        "Несколько подписей: результат не подтверждён.",
                        "Multiple signatures: result unqualified.",
                    ),
                    Disposition::PublisherNotApproved => {
                        label("Издатель не одобрен.", "Publisher not approved.")
                    }
                    Disposition::ApprovedPublisherObservedOffline => label(
                        "Одобренный издатель обнаружен офлайн.",
                        "Approved publisher observed offline.",
                    ),
                };
                let certificate_table = if embedded_certificate_table {
                    label("Таблица сертификатов есть.", "Certificate table present.")
                } else {
                    label("Таблицы сертификатов нет.", "No certificate table.")
                };
                let matched = label(
                    "Версия, размер и SHA-256 совпали.",
                    "Version, size and SHA-256 matched.",
                );
                return format!(
                    "{} {major}.{minor}.{patch}.{build} · {size} B. {matched} \
                     asInvoker, uiAccess=false. {certificate_table} {signature}",
                    filename(role)
                );
            }
        };
        constant.to_owned()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket {
    role: ArtifactRole,
    generation: u64,
    editor: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Binding {
    role: ArtifactRole,
    generation: u64,
    editor: u64,
    pending: Option<Ticket>,
}

pub(crate) struct Panel {
    role: ArtifactRole,
    generation: u64,
    pending: Option<Ticket>,
    outcome: Option<(Ticket, Outcome)>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            role: ArtifactRole::Manager,
            generation: 0,
            pending: None,
            outcome: None,
        }
    }
}

impl Panel {
    pub(crate) fn role(&self) -> ArtifactRole {
        self.role
    }

    pub(crate) fn binding(&self, editor: u64) -> Binding {
        Binding {
            role: self.role,
            generation: self.generation,
            editor,
            pending: self.pending,
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn can_start(&self) -> bool {
        !self.busy() && self.generation < u64::MAX - 1
    }

    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.outcome = None;
    }

    pub(crate) fn select_role(&mut self, role: ArtifactRole) {
        if self.role != role {
            self.role = role;
            self.invalidate();
        }
    }

    pub(crate) fn retire_edit(&mut self, editor: u64) {
        if self
            .outcome
            .is_some_and(|(ticket, _)| ticket.editor != editor)
        {
            self.outcome = None;
        }
    }

    pub(crate) fn begin(&mut self, editor: u64) -> Option<Ticket> {
        if !self.can_start() {
            return None;
        }
        self.invalidate();
        let ticket = Ticket {
            role: self.role,
            generation: self.generation,
            editor,
        };
        self.pending = Some(ticket);
        Some(ticket)
    }

    fn current(&self, ticket: Ticket, editor: u64) -> bool {
        ticket.role == self.role && ticket.generation == self.generation && ticket.editor == editor
    }

    pub(crate) fn may_read(&self, ticket: Ticket, editor: u64) -> bool {
        self.pending == Some(ticket) && self.current(ticket, editor)
    }

    pub(crate) fn finish(&mut self, ticket: Ticket, editor: u64, outcome: Outcome) {
        if self.pending != Some(ticket) {
            return;
        }
        self.pending = None;
        if self.current(ticket, editor) {
            self.outcome = Some((ticket, outcome));
        }
    }

    pub(crate) fn outcome(&self, editor: u64) -> Option<Outcome> {
        let (ticket, outcome) = self.outcome?;
        self.current(ticket, editor).then_some(outcome)
    }
}

#[cfg(test)]
pub(crate) fn assert_policy_fixture() {
    let manager = ArtifactRole::Manager;
    let digest = "ab".repeat(32);
    assert!(expected(manager, &format!("1.2.3.4 536870912 {digest}")).is_some());
    for invalid in [
        format!("1.02.3.4 1 {digest}"),
        format!("1.2.3.4 536870913 {digest}"),
        format!("1.2.3.4 0 {digest}"),
        format!("1.2.3.4 1 {}", digest.to_ascii_uppercase()),
    ] {
        assert!(expected(manager, &invalid).is_none());
    }
    assert!(parent_for(Path::new(r"C:\fixture\Setup.exe"), manager).is_none());
    let mut panel = Panel::default();
    let stale = panel.begin(7).unwrap();
    panel.select_role(ArtifactRole::Setup);
    panel.select_role(manager);
    assert!(!panel.may_read(stale, 7) && panel.begin(7).is_none());
    panel.finish(stale, 7, Outcome::Mismatch);
    let current = panel.begin(7).unwrap();
    panel.finish(stale, 7, Outcome::Refused);
    assert!(panel.may_read(current, 7) && panel.outcome(7).is_none());
    panel.finish(current, 7, Outcome::Cancelled);
    assert_eq!(panel.outcome(7), Some(Outcome::Cancelled));
    panel.retire_edit(8);
    assert!(panel.outcome(7).is_none());
}

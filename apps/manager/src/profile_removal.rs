//! Explicit review/confirmation of a single inactive local custom profile.
//! The private native proof is retained only while this exact review is ready.
use crate::preset_store::{LocalError, RemovalPreview};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Binding {
    pub(crate) catalogue: crate::preset_files::CatalogBinding,
    pub(crate) profile: String,
    pub(crate) name: String,
    pub(crate) editor_generations: [u64; 5],
    pub(crate) draft_generation: u64,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Status {
    #[default]
    Idle,
    Reading,
    Ready,
    Canceled,
    Stale,
    Refused,
    RemovalRequested,
}
impl Status {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Idle => ("Удаление не запрошено.", "No removal requested."),
            Self::Reading => (
                "Проверяем профиль и хранилище без записи…",
                "Reviewing profile and store without writing…",
            ),
            Self::Ready => (
                "Неактивный профиль и хранилище проверены.",
                "Inactive profile and store verified.",
            ),
            Self::Canceled => (
                "Удаление отменено. Ничего не записано.",
                "Removal canceled. Nothing written.",
            ),
            Self::Stale => (
                "Выбор или хранилище изменились. Запросите проверку заново.",
                "Selection or store changed. Request review again.",
            ),
            Self::Refused => (
                "Проверка отклонена. Ничего не удалено или записано.",
                "Review refused. Nothing removed or written.",
            ),
            Self::RemovalRequested => (
                "Удаление запрошено. См. статус локального пресета.",
                "Removal requested. See local preset status.",
            ),
        };
        if en { english } else { ru }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket(u64);
#[derive(Default)]
pub(crate) struct Panel {
    sequence: u64,
    status: Status,
    bound: Option<Binding>,
    receipt: Option<RemovalPreview>,
}
impl Panel {
    pub(crate) fn binding(&self) -> (u64, Status, Option<Binding>) {
        (self.sequence, self.status, self.bound.clone())
    }
    pub(crate) fn bound(&self) -> Option<&Binding> {
        self.bound.as_ref()
    }
    pub(crate) fn status(&self) -> Status {
        self.status
    }
    pub(crate) fn pending(&self) -> bool {
        matches!(self.status, Status::Reading | Status::Ready)
    }
    fn current(&self, current: Option<&Binding>) -> bool {
        self.bound.is_some() && self.bound.as_ref() == current
    }
    pub(crate) fn ready(&self, current: Option<&Binding>) -> bool {
        self.status == Status::Ready && self.receipt.is_some() && self.current(current)
    }
    pub(crate) fn begin(&mut self, binding: Binding) -> Option<Ticket> {
        if self.pending() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.status = Status::Reading;
        self.bound = Some(binding);
        self.receipt = None;
        Some(Ticket(self.sequence))
    }
    pub(crate) fn finish(
        &mut self,
        ticket: Ticket,
        current: Option<&Binding>,
        outcome: Result<RemovalPreview, LocalError>,
    ) {
        if self.sequence != ticket.0 || self.status != Status::Reading {
            return;
        }
        self.status = if !self.current(current) {
            Status::Stale
        } else {
            match outcome {
                Ok(receipt)
                    if self.bound.as_ref().is_some_and(|binding| {
                        receipt.store == binding.catalogue.store
                            && receipt.revision == binding.catalogue.revision
                            && receipt.active_profile == binding.catalogue.profile
                            && receipt.profile == binding.profile
                            && receipt.name == binding.name
                    }) =>
                {
                    self.receipt = Some(receipt);
                    Status::Ready
                }
                _ => Status::Refused,
            }
        };
        if self.status != Status::Ready {
            self.bound = None;
            self.receipt = None;
        }
    }
    pub(crate) fn retire_if_stale(&mut self, current: Option<&Binding>) -> bool {
        if self.status == Status::Ready && !self.current(current) {
            self.receipt = None;
            self.bound = None;
            self.status = Status::Stale;
            true
        } else {
            false
        }
    }
    pub(crate) fn cancel(&mut self, current: Option<&Binding>) -> bool {
        if !self.ready(current) {
            return false;
        }
        self.receipt = None;
        self.bound = None;
        self.status = Status::Canceled;
        true
    }
    pub(crate) fn refused_after_admission(&mut self) {
        if self.status == Status::RemovalRequested {
            self.status = Status::Refused;
        }
    }
    pub(crate) fn confirm(&mut self, current: Option<&Binding>) -> Option<RemovalPreview> {
        if !self.ready(current) {
            self.retire_if_stale(current);
            return None;
        }
        self.bound = None;
        self.status = Status::RemovalRequested;
        self.receipt.take()
    }
}

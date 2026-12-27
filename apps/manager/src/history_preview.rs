//! Bound read-only catalogue history preview. Only an explicit confirmation
//! consumes the private native receipt; cancellation or stale input cannot restore.
use crate::preset_store::{HistoryPreview, LocalError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Binding {
    pub(crate) store: String,
    pub(crate) current_revision: u16,
    pub(crate) revision: u16,
    pub(crate) active_profile: Option<String>,
    pub(crate) local_sequence: u64,
    pub(crate) editor_generations: [u64; 5],
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Status {
    #[default]
    Idle,
    Reading,
    Ready,
    Canceled,
    RestoreRequested,
    Stale,
    Refused,
}
impl Status {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Idle => (
                "Предпросмотр ещё не запрошен.",
                "No revision preview requested.",
            ),
            Self::Reading => (
                "Читаем выбранную версию без записи…",
                "Reading the selected revision without writing…",
            ),
            Self::Ready => (
                "Историческая версия проверена (только чтение).",
                "Historical revision verified (read only).",
            ),
            Self::Canceled => (
                "Восстановление отменено. Ничего не записано.",
                "Restore canceled. Nothing written.",
            ),
            Self::RestoreRequested => (
                "Восстановление запрошено. См. статус локального пресета.",
                "Restore requested. See local preset status.",
            ),
            Self::Stale => (
                "Выбор или текущая квитанция изменились. Запросите предпросмотр заново.",
                "Selection or current receipt changed. Request the preview again.",
            ),
            Self::Refused => (
                "Предпросмотр отклонён. Ничего не восстановлено и не записано.",
                "Preview refused. Nothing restored or written.",
            ),
        };
        if en { english } else { ru }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket(u64);
#[derive(Default)]
pub(crate) struct Preview {
    sequence: u64,
    status: Status,
    bound: Option<Binding>,
    receipt: Option<HistoryPreview>,
}
impl Preview {
    pub(crate) fn binding(&self) -> (u64, Status) {
        (self.sequence, self.status)
    }
    pub(crate) fn busy(&self) -> bool {
        self.status == Status::Reading
    }
    fn current(&self, current: Option<&Binding>) -> bool {
        self.bound.is_some() && self.bound.as_ref() == current
    }
    pub(crate) fn status(&self, current: Option<&Binding>) -> Status {
        if self.status == Status::Ready && !self.current(current) {
            Status::Stale
        } else {
            self.status
        }
    }
    pub(crate) fn receipt(&self, current: Option<&Binding>) -> Option<&HistoryPreview> {
        (self.status == Status::Ready && self.current(current))
            .then_some(self.receipt.as_ref())
            .flatten()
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
        if self.receipt(current).is_none() {
            return false;
        }
        self.receipt = None;
        self.bound = None;
        self.status = Status::Canceled;
        true
    }
    pub(crate) fn confirm(&mut self, current: Option<&Binding>) -> Option<HistoryPreview> {
        self.receipt(current)?;
        self.bound = None;
        self.status = Status::RestoreRequested;
        self.receipt.take()
    }
    pub(crate) fn begin(&mut self, binding: Binding) -> Option<Ticket> {
        if self.busy() {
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
        outcome: Result<HistoryPreview, LocalError>,
    ) {
        if self.sequence != ticket.0 || !self.busy() {
            return;
        }
        self.status = if !self.current(current) {
            Status::Stale
        } else {
            match outcome {
                Ok(receipt)
                    if self.bound.as_ref().is_some_and(|binding| {
                        receipt.store == binding.store
                            && receipt.current_revision == binding.current_revision
                            && receipt.historical.revision == binding.revision
                            && crate::state::valid_historical_preview(&receipt)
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
}

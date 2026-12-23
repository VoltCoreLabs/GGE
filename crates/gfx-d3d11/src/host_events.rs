//! H0: optional metadata notifications explicitly issued by an owned renderer.
//! No process discovery, graphics interfaces, plugin loading or interception.
use std::{
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// A declaration made by the host. This type cannot establish a game's mode or identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Subject {
    OwnedSyntheticHost,
    Unverified,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    pub width: u32,
    pub height: u32,
}
impl Extent {
    fn valid(self) -> bool {
        (1..=16384).contains(&self.width) && (1..=16384).contains(&self.height)
    }
}
/// A logical view of the observed chain, not a graphics handle or access to pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceTag {
    owner: u64,
    generation: u64,
    extent: Extent,
}
impl SurfaceTag {
    pub fn generation(self) -> u64 {
        self.generation
    }
    pub fn extent(self) -> Extent {
        self.extent
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// Before the native operation. This does not claim DXGI accepted or displayed a frame.
    BeforePresent { sequence: u64, surface: SurfaceTag },
    /// The caller reports a *completed* resize and the actual new buffer dimensions.
    BuffersResized {
        sequence: u64,
        previous: SurfaceTag,
        current: SurfaceTag,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resize {
    FailedOrNotCalled,
    Completed(Extent),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    UnverifiedSource,
    InvalidExtent,
    CounterExhausted,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    Delivered,
    NoResize,
    WrongSurface,
    UnverifiedSource,
    InvalidExtent,
    ObserverPanicked,
    CounterExhausted,
    Disabled,
}

/// This helper belongs to one opt-in render thread. A trusted local observer receives
/// *only* copyable metadata from this API; arbitrary Rust code is not sandboxed. The
/// renderer remains responsible for identification, dispatch and its actual DXGI result.
pub struct HostObserver<F> {
    surface: SurfaceTag,
    sequence: u64,
    live: bool,
    callback: F,
    _one_thread: PhantomData<Rc<()>>,
}
impl<F: FnMut(Event)> HostObserver<F> {
    pub fn new(subject: Subject, extent: Extent, callback: F) -> Result<Self, Refusal> {
        if subject != Subject::OwnedSyntheticHost {
            return Err(Refusal::UnverifiedSource);
        }
        if !extent.valid() {
            return Err(Refusal::InvalidExtent);
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |x| x.checked_add(1))
            .map_err(|_| Refusal::CounterExhausted)?;
        Ok(Self {
            surface: SurfaceTag {
                owner,
                generation: 1,
                extent,
            },
            sequence: 0,
            live: true,
            callback,
            _one_thread: PhantomData,
        })
    }
    pub fn current(&self) -> Option<SurfaceTag> {
        self.live.then_some(self.surface)
    }
    fn validate(&mut self, subject: Subject, tag: SurfaceTag) -> Result<(), Notice> {
        if !self.live {
            return Err(Notice::Disabled);
        }
        if subject != Subject::OwnedSyntheticHost {
            self.live = false;
            return Err(Notice::UnverifiedSource);
        }
        if self.surface != tag {
            return Err(Notice::WrongSurface);
        }
        Ok(())
    }
    fn next_sequence(&mut self) -> Result<u64, Notice> {
        if let Some(seq) = self.sequence.checked_add(1) {
            self.sequence = seq;
            Ok(seq)
        } else {
            self.live = false;
            Err(Notice::CounterExhausted)
        }
    }
    fn send(&mut self, event: Event) -> Notice {
        if catch_unwind(AssertUnwindSafe(|| (self.callback)(event))).is_err() {
            self.live = false;
            Notice::ObserverPanicked
        } else {
            Notice::Delivered
        }
    }
    /// The owner, not the observer, decides when to call native Present. Never suppress
    /// that native call just because this optional diagnostic refused an event.
    pub fn before_present(&mut self, subject: Subject, tag: SurfaceTag) -> Notice {
        if let Err(e) = self.validate(subject, tag) {
            return e;
        }
        let sequence = match self.next_sequence() {
            Ok(s) => s,
            Err(e) => return e,
        };
        self.send(Event::BeforePresent {
            sequence,
            surface: self.surface,
        })
    }
    /// A failed resize neither advances generation nor emits a callback. Even the same
    /// successful dimensions represent new buffers, so previously issued tags go stale.
    pub fn after_resize(
        &mut self,
        subject: Subject,
        previous: SurfaceTag,
        outcome: Resize,
    ) -> Notice {
        if let Err(e) = self.validate(subject, previous) {
            return e;
        }
        let Resize::Completed(extent) = outcome else {
            return Notice::NoResize;
        };
        if !extent.valid() {
            self.live = false;
            return Notice::InvalidExtent;
        }
        let Some(generation) = self.surface.generation.checked_add(1) else {
            self.live = false;
            return Notice::CounterExhausted;
        };
        let sequence = match self.next_sequence() {
            Ok(s) => s,
            Err(e) => return e,
        };
        self.surface = SurfaceTag {
            owner: previous.owner,
            generation,
            extent,
        };
        self.send(Event::BuffersResized {
            sequence,
            previous,
            current: self.surface,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    const OK: Subject = Subject::OwnedSyntheticHost;
    const S: Extent = Extent {
        width: 37,
        height: 19,
    };
    #[test]
    fn no_callback_without_qualification_and_loss_is_terminal() {
        let n = Cell::new(0);
        let create = |subject, s| HostObserver::new(subject, s, |_| n.set(n.get() + 1));
        assert!(matches!(
            create(Subject::Unverified, S),
            Err(Refusal::UnverifiedSource)
        ));
        assert!(matches!(
            create(OK, Extent { height: 0, ..S }),
            Err(Refusal::InvalidExtent)
        ));
        let mut a = create(OK, S).unwrap();
        let own = a.current().unwrap();
        let other = create(OK, S).unwrap().current().unwrap();
        assert_eq!(a.before_present(OK, other), Notice::WrongSurface);
        assert_eq!(
            a.before_present(Subject::Unverified, own),
            Notice::UnverifiedSource
        );
        assert_eq!(a.current(), None);
        assert_eq!(a.before_present(OK, own), Notice::Disabled);
        assert_eq!(n.get(), 0);
    }
    #[test]
    fn native_failure_does_not_advance_but_same_size_recreation_does() {
        let mut log = vec![];
        let mut a = HostObserver::new(OK, S, |e| log.push(e)).unwrap();
        let old = a.current().unwrap();
        assert_eq!(
            a.after_resize(OK, old, Resize::FailedOrNotCalled),
            Notice::NoResize
        );
        assert_eq!(a.current(), Some(old));
        assert_eq!(a.before_present(OK, old), Notice::Delivered);
        assert_eq!(
            a.after_resize(OK, old, Resize::Completed(S)),
            Notice::Delivered
        );
        let new = a.current().unwrap();
        assert_eq!(new.generation(), old.generation() + 1);
        assert_eq!(a.before_present(OK, old), Notice::WrongSurface);
        assert_eq!(a.before_present(OK, new), Notice::Delivered);
        assert_eq!(
            a.after_resize(OK, new, Resize::Completed(Extent { width: 0, ..S })),
            Notice::InvalidExtent
        );
        assert_eq!(a.current(), None);
        assert_eq!(
            log,
            [
                Event::BeforePresent {
                    sequence: 1,
                    surface: old
                },
                Event::BuffersResized {
                    sequence: 2,
                    previous: old,
                    current: new
                },
                Event::BeforePresent {
                    sequence: 3,
                    surface: new
                }
            ]
        );
    }
    #[test]
    fn diagnostic_panic_quarantined_with_unwind_and_wrap_refused() {
        let mut a = HostObserver::new(OK, S, |_| panic!("intentional diagnostic error")).unwrap();
        let old = a.current().unwrap();
        assert_eq!(a.before_present(OK, old), Notice::ObserverPanicked);
        assert_eq!(a.before_present(OK, old), Notice::Disabled);
        let mut b = HostObserver::new(OK, S, |_| panic!("unexpected callback")).unwrap();
        let old = b.current().unwrap();
        b.sequence = u64::MAX;
        assert_eq!(b.before_present(OK, old), Notice::CounterExhausted);
        assert_eq!(b.current(), None);
    }
}

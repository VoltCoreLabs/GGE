//! Owned local Win32 focus handoff. No window enumeration, global hooks, global mouse
//! capture, input injection, cross-process focus or foreground-stealing calls.
use gge_core::overlay::{CaptureAction, CaptureToken, HostEpoch};
use std::{marker::PhantomData, num::NonZeroU64, rc::Rc};
use windows::Win32::{
    Foundation::HWND,
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsChild, IsWindow,
        },
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusError {
    Unowned,
    InvalidSink,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusResult {
    Acquired(CaptureToken),
    Refused(CaptureToken),
    Released {
        token: CaptureToken,
        restored_focus: bool,
    },
    Stale,
}
struct Lease {
    token: CaptureToken,
    previous: HWND,
}

/// The host explicitly lends its own live top-level HWND and a dedicated owned child
/// focus sink. No window discovery. The caller must retire this object on HWND destruction/
/// recreation or device/host epoch change; an HWND value alone cannot prove identity over
/// OS handle reuse. Every action additionally checks actual current process/thread, ancestry,
/// foreground/focus and exact monotonic capture token before touching owned focus.
pub struct OwnedFocus {
    host: HWND,
    sink: HWND,
    epoch: HostEpoch,
    thread: u32,
    process: u32,
    last_serial: Option<NonZeroU64>,
    active: Option<Lease>,
    _thread: PhantomData<Rc<()>>,
}
impl OwnedFocus {
    /// # Safety
    /// Both HWNDs are explicitly created/controlled by the owning local host on this
    /// native thread, the focus sink is a dedicated child of the host, and no unrelated
    /// callback destroys/reuses these handles during the lease. The caller retires the
    /// previous epoch and its local input routes on native destruction/reset/focus loss.
    pub unsafe fn attach(host: HWND, sink: HWND, epoch: HostEpoch) -> Result<Self, FocusError> {
        let (thread, process) = unsafe { (GetCurrentThreadId(), GetCurrentProcessId()) };
        let this = Self {
            host,
            sink,
            epoch,
            thread,
            process,
            last_serial: None,
            active: None,
            _thread: PhantomData,
        };
        if !this.window(host) || unsafe { GetAncestor(host, GA_ROOT) } != host {
            return Err(FocusError::Unowned);
        }
        if sink == host || !this.owned_descendant(sink) {
            return Err(FocusError::InvalidSink);
        }
        Ok(this)
    }
    pub fn epoch(&self) -> HostEpoch {
        self.epoch
    }
    fn window(&self, window: HWND) -> bool {
        if window.0.is_null() {
            return false;
        }
        // SAFETY: verify actual native window in our process/thread, not use a foreign
        // handle for mutation; no enumeration or ownership inference from title/name.
        unsafe {
            let mut process = 0;
            IsWindow(Some(window)).as_bool()
                && GetCurrentThreadId() == self.thread
                && GetCurrentProcessId() == self.process
                && GetWindowThreadProcessId(window, Some(&mut process)) == self.thread
                && process == self.process
        }
    }
    fn owned_descendant(&self, window: HWND) -> bool {
        self.window(window)
            && self.window(self.host)
            && (window == self.host || unsafe { IsChild(self.host, window) }.as_bool())
    }
    pub fn foreground(&self) -> bool {
        self.window(self.host)
            && self.owned_descendant(self.sink)
            && self.sink != self.host
            && unsafe {
                GetAncestor(self.host, GA_ROOT) == self.host && GetForegroundWindow() == self.host
            }
    }
    fn owns_current_focus(&self) -> bool {
        self.foreground() && unsafe { GetFocus() == self.sink }
    }
    pub fn authorizes(&self, token: CaptureToken) -> bool {
        self.active
            .as_ref()
            .is_some_and(|lease| lease.token == token)
            && self.owns_current_focus()
    }
    /// Apply only actual lifecycle actions emitted for this owned host. The adapter
    /// never fabricates acquisition; host policy receives the observed FocusResult.
    pub fn apply(&mut self, action: CaptureAction) -> FocusResult {
        match action {
            CaptureAction::Acquire(token) => self.acquire(token),
            CaptureAction::Release {
                token,
                restore_focus,
            } => self.release(token, restore_focus),
        }
    }
    fn acquire(&mut self, token: CaptureToken) -> FocusResult {
        if token.host() != self.epoch || self.last_serial.is_some_and(|last| token.serial() <= last)
        {
            return FocusResult::Stale;
        }
        // Consume an increasing serial even on refusal. A delayed duplicate cannot
        // later acquire focus after a close or after the host regains foreground.
        self.last_serial = Some(token.serial());
        if self.active.is_some() || !self.foreground() {
            return FocusResult::Refused(token);
        }
        let previous = unsafe { GetFocus() };
        if previous == self.sink || !self.owned_descendant(previous) {
            return FocusResult::Refused(token);
        }
        // SAFETY: foreground top-level host and dedicated same-process/thread child;
        // SetFocus only within that host. Never call SetForegroundWindow or AttachThreadInput.
        let changed = unsafe { SetFocus(Some(self.sink)) };
        if changed.is_ok_and(|prior| prior == previous) && self.owns_current_focus() {
            self.active = Some(Lease { token, previous });
            FocusResult::Acquired(token)
        } else {
            // A reentrant owned focus event may supersede this attempt. Restore only
            // if our exact sink still owns the same foreground host, never steal focus.
            self.restore_previous(previous);
            FocusResult::Refused(token)
        }
    }
    fn restore_previous(&self, previous: HWND) -> bool {
        if !self.owns_current_focus() || previous == self.sink || !self.owned_descendant(previous) {
            return false;
        }
        // SAFETY: still our exact foreground host/current sink, prior focus verified
        // live in the same owned thread/ancestry. No switch of foreground window.
        let restored = unsafe { SetFocus(Some(previous)) };
        restored.is_ok() && self.foreground() && unsafe { GetFocus() == previous }
    }
    fn release(&mut self, token: CaptureToken, restore: bool) -> FocusResult {
        if self
            .active
            .as_ref()
            .is_none_or(|lease| lease.token != token)
        {
            return FocusResult::Stale;
        }
        let Some(lease) = self.active.take() else {
            return FocusResult::Stale;
        };
        let restored_focus = restore && self.restore_previous(lease.previous);
        FocusResult::Released {
            token,
            restored_focus,
        }
    }
    /// Report genuine native focus loss. No restore attempt: another focus now owns
    /// input. Caller forwards the exact token to `Overlay::capture_lost`, resets only
    /// its own local input routes, and preserves any different foreground window.
    pub fn reconcile(&mut self) -> Option<CaptureToken> {
        if self.active.is_some() && !self.owns_current_focus() {
            self.active.take().map(|lease| lease.token)
        } else {
            None
        }
    }
}
impl Drop for OwnedFocus {
    fn drop(&mut self) {
        if let Some(lease) = self.active.take() {
            let _ = self.restore_previous(lease.previous);
        }
    }
}

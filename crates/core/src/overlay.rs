//! Pure owned-host native overlay control policy, not an OS input hook, renderer,
//! game adapter, or effect-application proof. The future adapter must bind an
//! actual owned HWND/device generation and apply only its own capture requests.
use std::num::{NonZeroU8, NonZeroU16, NonZeroU32, NonZeroU64};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct HostEpoch(NonZeroU64);
impl HostEpoch {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyCode(NonZeroU8);
impl KeyCode {
    /// A finite, adapter-defined owned-host physical input code, not a global key.
    pub fn new(value: u8) -> Option<Self> {
        NonZeroU8::new(value).map(Self)
    }
    fn index(self) -> usize {
        usize::from(self.0.get())
    }
}

/// The host explicitly selects its binding; the policy invents no default hotkey.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    toggle: KeyCode,
    close: KeyCode,
    next: KeyCode,
    previous: KeyCode,
    activate: KeyCode,
}
impl Binding {
    pub fn new(
        toggle: KeyCode,
        close: KeyCode,
        next: KeyCode,
        previous: KeyCode,
        activate: KeyCode,
    ) -> Option<Self> {
        let keys = [toggle, close, next, previous, activate];
        if keys
            .iter()
            .enumerate()
            .any(|(i, key)| keys[..i].contains(key))
        {
            return None;
        }
        Some(Self {
            toggle,
            close,
            next,
            previous,
            activate,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub width: NonZeroU32,
    pub height: NonZeroU32,
    pub dpi: NonZeroU16,
}
impl Layout {
    pub fn new(width: u32, height: u32, dpi: u16) -> Option<Self> {
        Some(Self {
            width: NonZeroU32::new(width)?,
            height: NonZeroU32::new(height)?,
            dpi: NonZeroU16::new(dpi)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureToken {
    host: HostEpoch,
    serial: NonZeroU64,
}
impl CaptureToken {
    pub fn host(self) -> HostEpoch {
        self.host
    }
    /// A strictly increasing owner-local acquisition serial. The native adapter
    /// can refuse replayed Acquire actions without retaining an unbounded history.
    pub fn serial(self) -> NonZeroU64 {
        self.serial
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureAction {
    /// Request adapter-owned local input/focus handoff; not actual capture yet.
    Acquire(CaptureToken),
    /// Release only this exact lease. Restore prior focus only if the adapter
    /// independently verifies that the same owned host is still foreground.
    Release {
        token: CaptureToken,
        restore_focus: bool,
    },
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LifecycleActions {
    pub capture: Option<CaptureAction>,
    /// Lost/reset input can omit key-up. Clear only the adapter's own host input
    /// state, never synthesize global keyboard/mouse events or steal OS focus.
    pub reset_owned_input: Option<HostEpoch>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Host,
    Overlay,
    /// Not an event of the current focused owned host. Never consume it here.
    Unowned,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyEvent {
    Down { repeated: bool },
    Up,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Extra1,
    Extra2,
}
impl PointerButton {
    fn index(self) -> usize {
        match self {
            Self::Primary => 0,
            Self::Secondary => 1,
            Self::Middle => 2,
            Self::Extra1 => 3,
            Self::Extra2 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Focus {
    Master,
    Preset,
    Effects,
    Comparison,
    Close,
}
impl Focus {
    const ORDER: [Self; 5] = [
        Self::Master,
        Self::Preset,
        Self::Effects,
        Self::Comparison,
        Self::Close,
    ];
    fn step(self, forward: bool) -> Self {
        let index = match self {
            Self::Master => 0,
            Self::Preset => 1,
            Self::Effects => 2,
            Self::Comparison => 3,
            Self::Close => 4,
        };
        let next = if forward { index + 1 } else { index + 4 };
        Self::ORDER[next % Self::ORDER.len()]
    }
}

/// Immutable native control scope. Prototype keeps the original planning
/// surface; MasterOnly exposes a real Master intent and a local Close action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayControls {
    Prototype,
    MasterOnly,
}
impl OverlayControls {
    pub fn allows_focus(self, focus: Focus) -> bool {
        self == Self::Prototype || matches!(focus, Focus::Master | Focus::Close)
    }
    fn step(self, current: Focus, forward: bool) -> Focus {
        match self {
            Self::Prototype => current.step(forward),
            Self::MasterOnly => match current {
                Focus::Master => Focus::Close,
                _ => Focus::Master,
            },
        }
    }
}

/// An activation identifies a UI control, not a configuration result. A future
/// typed preset/runtime adapter must explicitly validate and submit the intent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputDecision {
    pub route: Route,
    pub actions: LifecycleActions,
    pub activation: Option<Activation>,
}
impl InputDecision {
    fn route(route: Route) -> Self {
        Self {
            route,
            actions: LifecycleActions::default(),
            activation: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeEpoch([u8; 16]);
impl RuntimeEpoch {
    pub fn new(value: [u8; 16]) -> Option<Self> {
        (value != [0; 16]).then_some(Self(value))
    }
    pub fn as_bytes(self) -> [u8; 16] {
        self.0
    }
}

/// Local adapter connection generation plus the authoritative runtime epoch.
/// Even reconnecting to the same runtime must allocate a fresh increasing link;
/// late connect/disconnect/snapshot events from an earlier link cannot retarget it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeLink {
    generation: NonZeroU64,
    epoch: RuntimeEpoch,
}
impl RuntimeLink {
    pub fn new(generation: u64, epoch: RuntimeEpoch) -> Option<Self> {
        Some(Self {
            generation: NonZeroU64::new(generation)?,
            epoch,
        })
    }
    pub fn epoch(self) -> RuntimeEpoch {
        self.epoch
    }
}

/// Authoritative owned runtime observation. `master_requested` is intent, NOT
/// proof that any effect has been applied. No live FPS or GPU metrics are invented.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeSnapshot {
    pub epoch: RuntimeEpoch,
    pub revision: u64,
    pub frame: Option<NonZeroU64>,
    pub master_requested: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservationTicket {
    capture: CaptureToken,
    link: RuntimeLink,
    serial: NonZeroU64,
}
impl ObservationTicket {
    pub fn link(self) -> RuntimeLink {
        self.link
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationError {
    Unowned,
    Closed,
    Unavailable,
    Busy,
    Exhausted,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationResult {
    Adopted,
    Reconcile,
    Stale,
}

/// Binding of an exact authoritative *displayed* view, not a way to query current
/// revision on click. Only a genuinely presented render plan may admit a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActionBinding {
    capture: CaptureToken,
    link: RuntimeLink,
    snapshot: RuntimeSnapshot,
    view: NonZeroU64,
    layout: Layout,
    focus: Focus,
}
impl ActionBinding {
    pub fn snapshot(self) -> RuntimeSnapshot {
        self.snapshot
    }
    pub fn focus(self) -> Focus {
        self.focus
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Activation {
    pub focus: Focus,
    pub binding: Option<ActionBinding>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeView {
    Unavailable,
    Observed(RuntimeSnapshot),
}

/// Checked process-local request sequence. The adapter supplies a fresh
/// randomized seed; this is not endpoint authentication or a collision proof.
/// A replay/collision must still be refused by the actual runtime.
pub struct RequestSequence(NonZeroU64);
impl RequestSequence {
    pub fn from_seed(seed: u64) -> Self {
        Self(NonZeroU64::new((seed & (u64::MAX >> 1)).max(1)).expect("nonzero masked seed"))
    }
    pub fn advance(&mut self) -> Option<NonZeroU64> {
        let next = NonZeroU64::new(self.0.get().checked_add(1)?)?;
        self.0 = next;
        Some(next)
    }
}

/// Bounded mutating intent categories only. Concrete preset/effect payloads are
/// validated by the typed runtime adapter, not this pure focus state machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IntentControl {
    Master,
    Preset,
    Effect,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestTicket {
    capture: CaptureToken,
    link: RuntimeLink,
    request_id: NonZeroU64,
    expected_revision: u64,
    previous_frame: Option<NonZeroU64>,
    control: IntentControl,
}
impl RequestTicket {
    pub fn epoch(self) -> RuntimeEpoch {
        self.link.epoch
    }
    pub fn link(self) -> RuntimeLink {
        self.link
    }
    pub fn request_id(self) -> NonZeroU64 {
        self.request_id
    }
    pub fn expected_revision(self) -> u64 {
        self.expected_revision
    }
    pub fn control(self) -> IntentControl {
        self.control
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ack {
    pub epoch: RuntimeEpoch,
    pub request_id: NonZeroU64,
    pub revision: u64,
    pub frame: NonZeroU64,
    pub control: IntentControl,
    pub master_requested: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement {
    Acknowledged(Ack),
    Conflict,
    Refused,
    Uncertain,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettlementResult {
    Adopted,
    Reconcile,
    Stale,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    Unowned,
    Closed,
    Busy,
    Unavailable,
    Replay,
    StaleView,
    ControlMismatch,
    Exhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameTicket {
    capture: CaptureToken,
    frame: NonZeroU64,
    layout: Layout,
}
impl FrameTicket {
    pub fn frame(self) -> NonZeroU64 {
        self.frame
    }
    pub fn capture(self) -> CaptureToken {
        self.capture
    }
}
/// An actual owned overlay CPU sample, not a GPU sample, frame-rate, or game FPS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CpuTiming {
    pub frame: NonZeroU64,
    pub duration_ns: NonZeroU64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameCompletion {
    /// Actual native adapter presentation of this exact issued view; CPU sample optional.
    Presented {
        cpu_duration_ns: Option<NonZeroU64>,
    },
    Skipped,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderPlan {
    pub ticket: FrameTicket,
    pub layout: Layout,
    pub controls: OverlayControls,
    pub focus: Focus,
    pub runtime: RuntimeView,
    pub reading: bool,
    pub pending: bool,
    pub last_ack: Option<Ack>,
    pub action_binding: Option<ActionBinding>,
    pub owned_overlay_cpu: Option<CpuTiming>,
}

/// A hit observed by the explicitly owned native adapter against the
/// actual presented panel, not standalone input or mutation authority.
/// The policy independently verifies its exact current presented ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerHit {
    ticket: FrameTicket,
    target: Focus,
}
impl PointerHit {
    pub fn owned_presented(ticket: FrameTicket, target: Focus) -> Self {
        Self { ticket, target }
    }
    pub fn target(self) -> Focus {
        self.target
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PointerView {
    serial: NonZeroU64,
    plan: RenderPlan,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PointerPress {
    serial: NonZeroU64,
    target: Focus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Capture {
    Closed,
    Opening(CaptureToken),
    Open(CaptureToken),
}
impl Capture {
    fn token(self) -> Option<CaptureToken> {
        match self {
            Self::Closed => None,
            Self::Opening(token) | Self::Open(token) => Some(token),
        }
    }
    fn open(self) -> Option<CaptureToken> {
        match self {
            Self::Open(token) => Some(token),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Held {
    Idle,
    Host,
    Overlay,
}
impl Held {
    fn route(self) -> Route {
        match self {
            Self::Idle | Self::Host => Route::Host,
            Self::Overlay => Route::Overlay,
        }
    }
}
#[derive(Clone, Copy)]
struct Host {
    epoch: HostEpoch,
    foreground: bool,
    layout: Layout,
}
#[derive(Clone, Copy)]
struct Pending {
    ticket: RequestTicket,
    eligible: bool,
}
#[derive(Clone, Copy)]
struct PendingObservation {
    ticket: ObservationTicket,
    eligible: bool,
}
const MAX_RUNTIME_EPOCHS: usize = 64;

fn frame_number(frame: Option<NonZeroU64>) -> u64 {
    frame.map_or(0, NonZeroU64::get)
}
fn plausible(snapshot: RuntimeSnapshot) -> bool {
    snapshot.revision <= frame_number(snapshot.frame)
}
fn monotonic(old: RuntimeSnapshot, new: RuntimeSnapshot) -> bool {
    if old.epoch != new.epoch
        || !plausible(new)
        || new.revision < old.revision
        || frame_number(new.frame) < frame_number(old.frame)
    {
        return false;
    }
    new.revision - old.revision <= frame_number(new.frame) - frame_number(old.frame)
        && (new.revision != old.revision || new.master_requested == old.master_requested)
}

/// Single-owner, bounded pure transition state. The owned host thread is the
/// authority for event provenance; this module neither reads OS input nor owns
/// an HWND, device, timer, IPC peer, or arbitrary runtime command endpoint.
pub struct Overlay {
    binding: Binding,
    controls: OverlayControls,
    host: Option<Host>,
    last_host: Option<HostEpoch>,
    serial: u64,
    capture: Capture,
    focus: Focus,
    keys: [Held; 256],
    buttons: [Held; 5],
    runtime: Option<RuntimeLink>,
    last_link: u64,
    last_runtime_epoch: Option<RuntimeEpoch>,
    runtime_epochs: [Option<RuntimeEpoch>; MAX_RUNTIME_EPOCHS],
    observation_serial: u64,
    observation: Option<PendingObservation>,
    view_serial: u64,
    snapshot: Option<RuntimeSnapshot>,
    watermark: Option<RuntimeSnapshot>,
    pending: Option<Pending>,
    last_request: u64,
    last_ack: Option<Ack>,
    last_frame: Option<NonZeroU64>,
    render_ticket: Option<FrameTicket>,
    render_binding: Option<ActionBinding>,
    presented_binding: Option<ActionBinding>,
    timing: Option<CpuTiming>,
    // Separate bounded pointer authority. Semantic serial never wraps;
    // keyboard handling and its existing presented binding stay unchanged.
    pointer_serial: Option<NonZeroU64>,
    pointer_issued: Option<PointerView>,
    pointer_presented: Option<PointerView>,
    pointer_press: Option<PointerPress>,
}
impl Overlay {
    pub fn new(binding: Binding) -> Self {
        Self::with_controls(binding, OverlayControls::Prototype)
    }

    pub fn new_master_only(binding: Binding) -> Self {
        Self::with_controls(binding, OverlayControls::MasterOnly)
    }

    fn with_controls(binding: Binding, controls: OverlayControls) -> Self {
        Self {
            binding,
            controls,
            host: None,
            last_host: None,
            serial: 0,
            capture: Capture::Closed,
            focus: Focus::Master,
            keys: [Held::Idle; 256],
            buttons: [Held::Idle; 5],
            runtime: None,
            last_link: 0,
            last_runtime_epoch: None,
            runtime_epochs: [None; MAX_RUNTIME_EPOCHS],
            observation_serial: 0,
            observation: None,
            view_serial: 0,
            snapshot: None,
            watermark: None,
            pending: None,
            last_request: 0,
            last_ack: None,
            last_frame: None,
            render_ticket: None,
            render_binding: None,
            presented_binding: None,
            timing: None,
            pointer_serial: NonZeroU64::new(1),
            pointer_issued: None,
            pointer_presented: None,
            pointer_press: None,
        }
    }

    fn owns(&self, host: HostEpoch) -> bool {
        self.host.is_some_and(|current| current.epoch == host)
    }
    fn foreground(&self, host: HostEpoch) -> bool {
        self.host
            .is_some_and(|current| current.epoch == host && current.foreground)
    }
    fn invalidate_pointer_view(&mut self) {
        self.pointer_press = None;
        self.pointer_issued = None;
        self.pointer_presented = None;
        self.pointer_serial = self
            .pointer_serial
            .and_then(|serial| serial.get().checked_add(1).and_then(NonZeroU64::new));
    }
    fn invalidate_render(&mut self) {
        self.invalidate_pointer_view();
        self.render_ticket = None;
        self.render_binding = None;
        self.presented_binding = None;
        self.timing = None;
    }
    fn retire_observation(&mut self) {
        if let Some(observation) = &mut self.observation {
            observation.eligible = false;
        }
    }
    fn invalidate_runtime(&mut self) {
        self.invalidate_pointer_view();
        self.snapshot = None;
        self.last_ack = None;
        self.presented_binding = None;
        self.retire_observation();
        if let Some(pending) = &mut self.pending {
            pending.eligible = false;
        }
    }
    fn close_capture(&mut self, restore_focus: bool) -> LifecycleActions {
        let token = self.capture.token();
        self.capture = Capture::Closed;
        self.focus = Focus::Master;
        self.invalidate_render();
        // A reopened overlay needs a new authoritative read. Do not unlock a
        // still-running request merely because UI closed.
        self.invalidate_runtime();
        LifecycleActions {
            capture: token.map(|token| CaptureAction::Release {
                token,
                restore_focus,
            }),
            reset_owned_input: None,
        }
    }
    fn reset_routes(&mut self) {
        self.pointer_press = None;
        self.keys.fill(Held::Idle);
        self.buttons.fill(Held::Idle);
    }

    /// Explicit new owned host/device generation, strictly increasing. Old
    /// capture cleanup identifies the *old* lease and never restores old focus.
    /// No implicit reopening; a lost pending worker remains busy until settlement.
    pub fn bind_host(
        &mut self,
        epoch: HostEpoch,
        layout: Layout,
        foreground: bool,
    ) -> Option<LifecycleActions> {
        if self.last_host.is_some_and(|old| epoch <= old) {
            return None;
        }
        let old_host = self.host.map(|host| host.epoch);
        let mut actions = self.close_capture(false);
        actions.reset_owned_input = old_host;
        self.reset_routes();
        self.runtime = None;
        self.invalidate_runtime();
        self.last_frame = None;
        self.last_host = Some(epoch);
        self.host = Some(Host {
            epoch,
            foreground,
            layout,
        });
        Some(actions)
    }

    /// Device reset/destruction retires the whole generation. The adapter may
    /// bind a fresh epoch only after it has a new verified owned context.
    pub fn remove_host(&mut self, epoch: HostEpoch) -> Option<LifecycleActions> {
        if !self.owns(epoch) {
            return None;
        }
        let mut actions = self.close_capture(false);
        actions.reset_owned_input = Some(epoch);
        self.reset_routes();
        self.runtime = None;
        self.invalidate_runtime();
        self.host = None;
        self.last_frame = None;
        Some(actions)
    }

    pub fn focus_changed(
        &mut self,
        epoch: HostEpoch,
        foreground: bool,
    ) -> Option<LifecycleActions> {
        let host = self.host.as_mut().filter(|host| host.epoch == epoch)?;
        if host.foreground == foreground {
            return Some(LifecycleActions::default());
        }
        host.foreground = foreground;
        if foreground {
            return Some(LifecycleActions::default());
        }
        let mut actions = self.close_capture(false);
        self.reset_routes();
        actions.reset_owned_input = Some(epoch);
        Some(actions)
    }

    /// Native resize/DPI observation only: the next render plan uses this exact
    /// layout, and any old frame completion/timing becomes stale.
    pub fn layout_changed(&mut self, epoch: HostEpoch, layout: Layout) -> bool {
        let Some(host) = self.host.as_mut().filter(|host| host.epoch == epoch) else {
            return false;
        };
        if host.layout != layout {
            host.layout = layout;
            self.invalidate_render();
        }
        true
    }

    fn toggle(&mut self, epoch: HostEpoch) -> LifecycleActions {
        if self.capture.token().is_some() {
            return self.close_capture(true);
        }
        let Some(serial) = self.serial.checked_add(1).and_then(NonZeroU64::new) else {
            // Never wrap a capture token; leave overlay closed.
            return LifecycleActions::default();
        };
        self.serial = serial.get();
        let token = CaptureToken {
            host: epoch,
            serial,
        };
        self.invalidate_pointer_view();
        self.capture = Capture::Opening(token);
        LifecycleActions {
            capture: Some(CaptureAction::Acquire(token)),
            reset_owned_input: None,
        }
    }

    /// A real adapter reports its own capture success/failure. A late successful
    /// acquisition is released by exact token without restoring any newer focus.
    pub fn capture_confirmed(&mut self, token: CaptureToken, acquired: bool) -> LifecycleActions {
        if self.capture == Capture::Open(token) {
            return LifecycleActions::default();
        }
        if self.capture != Capture::Opening(token) || !self.foreground(token.host) {
            return LifecycleActions {
                capture: acquired.then_some(CaptureAction::Release {
                    token,
                    restore_focus: false,
                }),
                reset_owned_input: None,
            };
        }
        if acquired {
            self.invalidate_pointer_view();
            self.capture = Capture::Open(token);
            self.focus = Focus::Master;
            LifecycleActions::default()
        } else {
            // Release any partially acquired adapter-owned capture, no global focus.
            self.close_capture(true)
        }
    }

    pub fn close(&mut self, token: CaptureToken) -> Option<LifecycleActions> {
        (self.capture.token() == Some(token))
            .then(|| self.close_capture(self.foreground(token.host)))
    }

    /// Native capture invalidation may omit remaining key-up events. Restore
    /// only known owned host logical input state; OS focus cannot be forced.
    pub fn capture_lost(&mut self, token: CaptureToken) -> Option<LifecycleActions> {
        if self.capture.token() != Some(token) {
            return None;
        }
        let mut actions = self.close_capture(false);
        self.reset_routes();
        actions.reset_owned_input = Some(token.host);
        Some(actions)
    }

    /// A real local cancellation (e.g. lost mouse release) retires the
    /// MasterOnly capture and its held routes. Restore only via the owning
    /// native focus adapter, which independently checks exact current focus.
    /// Genuine native focus loss must instead use capture_lost.
    pub fn cancel_master_input(&mut self, token: CaptureToken) -> Option<LifecycleActions> {
        if self.controls != OverlayControls::MasterOnly || self.capture.open() != Some(token) {
            return None;
        }
        let mut actions = self.close_capture(self.foreground(token.host));
        self.reset_routes();
        actions.reset_owned_input = Some(token.host);
        Some(actions)
    }

    /// Latch each initial route. A host-down release is never swallowed by an
    /// overlay opened mid-hold, and an overlay-down release never leaks after close.
    /// Unknown repeated down is not a new toggle/activation edge.
    pub fn key(&mut self, epoch: HostEpoch, key: KeyCode, event: KeyEvent) -> InputDecision {
        if !self.foreground(epoch) {
            return InputDecision::route(Route::Unowned);
        }
        // A keyboard chord/edge interrupts a pressed pointer intent;
        // it does not change the existing initial-route latch.
        self.pointer_press = None;
        let index = key.index();
        if event == KeyEvent::Up {
            let route = self.keys[index].route();
            self.keys[index] = Held::Idle;
            return InputDecision::route(route);
        }
        if self.keys[index] != Held::Idle {
            return InputDecision::route(self.keys[index].route());
        }
        if event == (KeyEvent::Down { repeated: true }) {
            self.keys[index] = Held::Host;
            return InputDecision::route(Route::Host);
        }
        let open = self.capture.open().is_some();
        if key != self.binding.toggle && !open {
            self.keys[index] = Held::Host;
            return InputDecision::route(Route::Host);
        }
        self.keys[index] = Held::Overlay;
        let mut decision = InputDecision::route(Route::Overlay);
        if key == self.binding.toggle {
            decision.actions = self.toggle(epoch);
        } else if key == self.binding.close {
            decision.actions = self.close_capture(true);
        } else if key == self.binding.next {
            self.invalidate_pointer_view();
            self.focus = self.controls.step(self.focus, true);
        } else if key == self.binding.previous {
            self.invalidate_pointer_view();
            self.focus = self.controls.step(self.focus, false);
        } else if key == self.binding.activate {
            self.invalidate_pointer_view();
            if self.focus == Focus::Close {
                decision.actions = self.close_capture(true);
            } else {
                decision.activation = Some(Activation {
                    focus: self.focus,
                    binding: self
                        .presented_binding
                        .filter(|binding| binding.focus == self.focus),
                });
            }
        }
        decision
    }

    /// Existing coordinate-free route: never a pointer activation. Mixing
    /// it with an owned coordinate-aware press permanently retires the press.
    pub fn pointer_button(
        &mut self,
        epoch: HostEpoch,
        button: PointerButton,
        event: KeyEvent,
    ) -> Route {
        if self.owns(epoch) {
            self.pointer_press = None;
        }
        self.route_pointer_button(epoch, button, event)
    }

    fn route_pointer_button(
        &mut self,
        epoch: HostEpoch,
        button: PointerButton,
        event: KeyEvent,
    ) -> Route {
        if !self.foreground(epoch) {
            return Route::Unowned;
        }
        let held = &mut self.buttons[button.index()];
        if event == KeyEvent::Up {
            let route = held.route();
            *held = Held::Idle;
            return route;
        }
        if *held == Held::Idle {
            *held =
                if self.capture.open().is_some() && event == (KeyEvent::Down { repeated: false }) {
                    Held::Overlay
                } else {
                    Held::Host
                };
        }
        held.route()
    }

    /// Continue an existing host drag to its original owner. After close, an
    /// overlay-started drag remains consumed until its matching release.
    pub fn pointer_motion(&self, epoch: HostEpoch) -> Route {
        if !self.foreground(epoch) {
            return Route::Unowned;
        }
        if self.buttons.contains(&Held::Host) {
            Route::Host
        } else if self.capture.open().is_some() || self.buttons.contains(&Held::Overlay) {
            Route::Overlay
        } else {
            Route::Host
        }
    }

    /// True only for the exact latest successful Presented pointer view,
    /// not a submitted or merely issued frame. Timing measured by that
    /// completion is not pointer intent. A still outstanding new frame,
    /// observation or request does not confer any hit/activation authority.
    pub fn is_current_presented_pointer_plan(&self, plan: &RenderPlan) -> bool {
        self.pointer_presented
            .is_some_and(|view| Some(view.serial) == self.pointer_serial && view.plan == *plan)
            && self.render_ticket.is_none()
            && self.observation.is_none()
            && self.pending.is_none()
            && !plan.pending
            && !plan.reading
            && plan.controls == self.controls
            && self.capture.open() == Some(plan.ticket.capture)
            && self.foreground(plan.ticket.capture.host)
            && self
                .host
                .is_some_and(|host| host.layout == plan.ticket.layout && host.layout == plan.layout)
            && self.focus == plan.focus
            && plan.runtime
                == self
                    .snapshot
                    .map_or(RuntimeView::Unavailable, RuntimeView::Observed)
            && plan.last_ack == self.last_ack
            && plan.action_binding == self.presented_binding
            && plan.action_binding == self.current_binding()
    }

    fn pointer_target(&self, epoch: HostEpoch, hit: Option<PointerHit>) -> Option<PointerPress> {
        let view = self.pointer_presented?;
        let hit = hit?;
        if hit.ticket != view.plan.ticket
            || !self.controls.allows_focus(hit.target)
            || hit.ticket.capture.host != epoch
            || !self.is_current_presented_pointer_plan(&view.plan)
        {
            return None;
        }
        Some(PointerPress {
            serial: view.serial,
            target: hit.target,
        })
    }

    fn pointer_chord(&self) -> bool {
        self.keys.iter().any(|held| *held != Held::Idle)
            || self.buttons[1..].iter().any(|held| *held != Held::Idle)
            || self.buttons[0] == Held::Host
    }

    /// Explicit owned-primary event using a fresh renderer hit (or None on
    /// outside/gap/unqualified state). Initial route and paired release
    /// are unchanged. Only a complete same-row, same semantic Presented
    /// press/release can choose focus or activate an already focused control.
    pub fn pointer_primary(
        &mut self,
        epoch: HostEpoch,
        event: KeyEvent,
        hit: Option<PointerHit>,
    ) -> InputDecision {
        if !self.owns(epoch) {
            return InputDecision::route(Route::Unowned);
        }
        let held = self.buttons[PointerButton::Primary.index()];
        let initial = held == Held::Idle && event == (KeyEvent::Down { repeated: false });
        // Consume before any action; repeated down/unknown up never rearm.
        let pressed = self.pointer_press.take();
        let route = self.route_pointer_button(epoch, PointerButton::Primary, event);
        let mut decision = InputDecision::route(route);
        if route != Route::Overlay || self.pointer_chord() {
            return decision;
        }
        let Some(target) = self.pointer_target(epoch, hit) else {
            return decision;
        };
        if initial {
            self.pointer_press = Some(target);
        } else if event == KeyEvent::Up && held == Held::Overlay && pressed == Some(target) {
            if self.focus != target.target {
                self.focus = target.target;
                self.invalidate_pointer_view();
                // New focus is not yet a displayed action binding.
            } else if self.focus == Focus::Close {
                decision.actions = self.close_capture(true);
            } else if self.focus == Focus::Master
                && let Some(binding) = self.presented_binding
            {
                // Inert/unavailable rows do not gain mutation permission.
                decision.activation = Some(Activation {
                    focus: Focus::Master,
                    binding: Some(binding),
                });
                // Preserve the existing exact ActionBinding for the
                // typed adapter's begin_request; pointer must present anew.
                self.invalidate_pointer_view();
            }
        }
        decision
    }

    /// No hover action. Even a single observed miss/other-row/foreign
    /// current view during a held primary press retires it; coming back
    /// before the paired release cannot resurrect it.
    pub fn pointer_motion_at(&mut self, epoch: HostEpoch, hit: Option<PointerHit>) -> Route {
        let route = self.pointer_motion(epoch);
        if self.owns(epoch)
            && (route != Route::Overlay
                || self.pointer_chord()
                || self.pointer_press != self.pointer_target(epoch, hit))
        {
            self.pointer_press = None;
        }
        route
    }

    /// Exact owned local leave/cancel/ambiguous route notification. Never
    /// synthesizes an up event or changes the existing latched release route.
    pub fn pointer_cancel(&mut self, epoch: HostEpoch) {
        if self.owns(epoch) {
            self.pointer_press = None;
        }
    }

    /// Only the trusted owned host adapter binds its authoritative runtime epoch
    /// under a strictly increasing local connection generation. A fresh link
    /// invalidates prior UI adoption even if the opaque runtime epoch is unchanged.
    pub fn runtime_connected(
        &mut self,
        host: HostEpoch,
        link: RuntimeLink,
    ) -> Option<LifecycleActions> {
        if !self.owns(host) {
            return None;
        }
        if self.runtime == Some(link) {
            return Some(LifecycleActions::default());
        }
        if link.generation.get() <= self.last_link {
            return None;
        }
        if self.last_runtime_epoch != Some(link.epoch) {
            // Fail closed on a previously retired opaque epoch or exhausted
            // bounded proof history. Same-epoch reconnect uses the high-water mark.
            if self.runtime_epochs.contains(&Some(link.epoch)) {
                return None;
            }
            let slot = self.runtime_epochs.iter_mut().find(|slot| slot.is_none())?;
            *slot = Some(link.epoch);
            self.last_runtime_epoch = Some(link.epoch);
        }
        let mut actions = LifecycleActions::default();
        if self.runtime.is_some() {
            actions = self.close_capture(self.foreground(host));
        }
        self.last_link = link.generation.get();
        self.runtime = Some(link);
        if self.watermark.is_some_and(|last| last.epoch != link.epoch) {
            self.watermark = None;
        }
        self.invalidate_runtime();
        Some(actions)
    }
    pub fn runtime_disconnected(
        &mut self,
        host: HostEpoch,
        link: RuntimeLink,
    ) -> Option<LifecycleActions> {
        if !self.owns(host) || self.runtime != Some(link) {
            return None;
        }
        self.runtime = None;
        self.invalidate_runtime();
        Some(self.close_capture(self.foreground(host)))
    }
    /// One actual adapter read at a time. Close/reconcile retires its adoption
    /// eligibility but does not permit unbounded outstanding native readers.
    pub fn begin_observation(
        &mut self,
        token: CaptureToken,
    ) -> Result<ObservationTicket, ObservationError> {
        if !self.foreground(token.host) {
            return Err(ObservationError::Unowned);
        }
        if self.capture.open() != Some(token) {
            return Err(ObservationError::Closed);
        }
        if self.observation.is_some()
            || (self.controls == OverlayControls::MasterOnly && self.pending.is_some())
        {
            return Err(ObservationError::Busy);
        }
        let link = self.runtime.ok_or(ObservationError::Unavailable)?;
        let serial = self
            .observation_serial
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or(ObservationError::Exhausted)?;
        self.invalidate_pointer_view();
        if self.controls == OverlayControls::MasterOnly {
            // A real explicit read retires the old displayed authority but
            // keeps the link and monotonic watermark for the new observation.
            self.snapshot = None;
            self.last_ack = None;
            self.invalidate_render();
        }
        self.observation_serial = serial.get();
        let ticket = ObservationTicket {
            capture: token,
            link,
            serial,
        };
        self.observation = Some(PendingObservation {
            ticket,
            eligible: true,
        });
        Ok(ticket)
    }
    fn accept_view(&mut self, snapshot: RuntimeSnapshot) -> bool {
        let Some(serial) = self.view_serial.checked_add(1).and_then(NonZeroU64::new) else {
            self.invalidate_runtime();
            return false;
        };
        self.view_serial = serial.get();
        self.watermark = Some(snapshot);
        self.snapshot = Some(snapshot);
        true
    }
    /// Only actual completion of the exact issued read may adopt a snapshot.
    /// `None` represents actual failed/uncertain observation, not a UI timeout.
    pub fn settle_observation(
        &mut self,
        ticket: ObservationTicket,
        result: Option<RuntimeSnapshot>,
    ) -> ObservationResult {
        let Some(pending) = self.observation.filter(|pending| pending.ticket == ticket) else {
            return ObservationResult::Stale;
        };
        self.invalidate_pointer_view();
        self.observation = None;
        if !pending.eligible
            || self.capture.open() != Some(ticket.capture)
            || self.runtime != Some(ticket.link)
            || !self.foreground(ticket.capture.host)
        {
            return ObservationResult::Stale;
        }
        let Some(snapshot) = result else {
            self.invalidate_runtime();
            return ObservationResult::Reconcile;
        };
        if snapshot.epoch != ticket.link.epoch
            || !plausible(snapshot)
            || self
                .watermark
                .is_some_and(|last| !monotonic(last, snapshot))
        {
            self.invalidate_runtime();
            return ObservationResult::Reconcile;
        }
        if self
            .last_ack
            .is_some_and(|ack| snapshot.revision > ack.revision)
        {
            self.last_ack = None;
        }
        if self.accept_view(snapshot) {
            ObservationResult::Adopted
        } else {
            ObservationResult::Reconcile
        }
    }

    fn current_binding(&self) -> Option<ActionBinding> {
        if self.controls == OverlayControls::MasterOnly
            && (self.focus != Focus::Master || self.observation.is_some())
        {
            return None;
        }
        let capture = self.capture.open()?;
        let host = self.host?;
        if !host.foreground || host.epoch != capture.host {
            return None;
        }
        let link = self.runtime?;
        let snapshot = self.snapshot?;
        Some(ActionBinding {
            capture,
            link,
            snapshot,
            view: NonZeroU64::new(self.view_serial)?,
            layout: host.layout,
            focus: self.focus,
        })
    }

    pub fn begin_request(
        &mut self,
        binding: ActionBinding,
        request_id: NonZeroU64,
        control: IntentControl,
    ) -> Result<RequestTicket, RequestError> {
        let token = binding.capture;
        if !self.foreground(token.host) {
            return Err(RequestError::Unowned);
        }
        // Even a refused attempted mutation on this exact owned host
        // invalidates a held pointer gesture; keyboard behavior stays intact.
        self.invalidate_pointer_view();
        if self.capture.open() != Some(token) {
            return Err(RequestError::Closed);
        }
        if self.pending.is_some()
            || (self.controls == OverlayControls::MasterOnly && self.observation.is_some())
        {
            return Err(RequestError::Busy);
        }
        if self.controls == OverlayControls::MasterOnly && control != IntentControl::Master {
            return Err(RequestError::ControlMismatch);
        }
        let snapshot = self.snapshot.ok_or(RequestError::Unavailable)?;
        if self.presented_binding != Some(binding) || self.current_binding() != Some(binding) {
            return Err(RequestError::StaleView);
        }
        if !matches!(
            (binding.focus, control),
            (Focus::Master, IntentControl::Master)
                | (Focus::Preset, IntentControl::Preset)
                | (Focus::Effects, IntentControl::Effect)
        ) {
            return Err(RequestError::ControlMismatch);
        }
        let link = self
            .runtime
            .filter(|link| link.epoch == snapshot.epoch)
            .ok_or(RequestError::Unavailable)?;
        if request_id.get() <= self.last_request {
            return Err(RequestError::Replay);
        }
        snapshot
            .revision
            .checked_add(1)
            .ok_or(RequestError::Exhausted)?;
        let ticket = RequestTicket {
            capture: token,
            link,
            request_id,
            expected_revision: snapshot.revision,
            previous_frame: snapshot.frame,
            control,
        };
        self.last_request = request_id.get();
        self.last_ack = None;
        self.pending = Some(Pending {
            ticket,
            eligible: true,
        });
        Ok(ticket)
    }

    /// Call only after the actual native request has settled. A UI timeout is
    /// not a settlement by itself. Close/reopen/disconnect cannot retarget it.
    pub fn settle_request(
        &mut self,
        ticket: RequestTicket,
        result: Settlement,
    ) -> SettlementResult {
        let Some(pending) = self.pending.filter(|pending| pending.ticket == ticket) else {
            return SettlementResult::Stale;
        };
        self.invalidate_pointer_view();
        self.pending = None;
        if !pending.eligible
            || self.capture.open() != Some(ticket.capture)
            || self.runtime != Some(ticket.link)
            || !self.foreground(ticket.capture.host)
        {
            // A late worker may have changed the same runtime after a reopen.
            // Retire any still-running read even with no visible snapshot: it
            // could have read the old revision before this mutation settled.
            // An observation no newer than its expected revision must be refreshed.
            if self
                .runtime
                .is_some_and(|link| link.epoch == ticket.link.epoch)
                && self
                    .snapshot
                    .is_none_or(|snapshot| snapshot.revision <= ticket.expected_revision)
            {
                self.invalidate_runtime();
            }
            return SettlementResult::Stale;
        }
        if let Settlement::Acknowledged(ack) = result
            && ack.epoch == ticket.link.epoch
            && ack.request_id == ticket.request_id
            && ack.control == ticket.control
            && ticket.expected_revision.checked_add(1) == Some(ack.revision)
            && ack.revision <= ack.frame.get()
            && ticket.previous_frame.is_none_or(|frame| ack.frame > frame)
        {
            let snapshot = RuntimeSnapshot {
                epoch: ack.epoch,
                revision: ack.revision,
                frame: Some(ack.frame),
                master_requested: ack.master_requested,
            };
            if self
                .snapshot
                .is_some_and(|current| monotonic(current, snapshot))
                && self.watermark.is_none_or(|last| monotonic(last, snapshot))
                && self.accept_view(snapshot)
            {
                self.retire_observation();
                self.last_ack = Some(ack);
                return SettlementResult::Adopted;
            }
        }
        // Failed/uncertain/mismatched ACK needs a fresh actual snapshot; no
        // blind optimistic toggle, retry, or stale authoritative display.
        self.invalidate_runtime();
        SettlementResult::Reconcile
    }

    /// The closed/unconfirmed overlay yields no draw plan. The native renderer
    /// must honor the separately verified owned D3D11 state guard before drawing.
    pub fn plan_frame(&mut self, epoch: HostEpoch, frame: NonZeroU64) -> Option<RenderPlan> {
        if !self.foreground(epoch) || self.last_frame.is_some_and(|last| frame <= last) {
            return None;
        }
        let capture = self.capture.open()?;
        let layout = self.host?.layout;
        // A missing preceding completion is unavailable, not zero-duration timing.
        if self.render_ticket.is_some() {
            self.invalidate_pointer_view();
            self.timing = None;
        }
        let ticket = FrameTicket {
            capture,
            frame,
            layout,
        };
        self.last_frame = Some(frame);
        self.render_ticket = Some(ticket);
        let action_binding = self.current_binding();
        self.render_binding = action_binding;
        let plan = RenderPlan {
            ticket,
            layout,
            controls: self.controls,
            focus: self.focus,
            runtime: self
                .snapshot
                .map_or(RuntimeView::Unavailable, RuntimeView::Observed),
            reading: self.controls == OverlayControls::MasterOnly && self.observation.is_some(),
            pending: self.pending.is_some(),
            last_ack: self.last_ack,
            action_binding,
            owned_overlay_cpu: self.timing,
        };
        self.pointer_issued = self
            .pointer_serial
            .map(|serial| PointerView { serial, plan });
        Some(plan)
    }

    /// Before any native upload or draw, verify the entire plan against this
    /// controller's exact outstanding frame and current view. An earlier frame,
    /// stale focus/runtime/action binding, or edited public field must not render.
    /// This read-only check neither grants a resource lease nor finishes a frame.
    pub fn is_current_render_plan(&self, plan: &RenderPlan) -> bool {
        self.render_ticket == Some(plan.ticket)
            && self.capture.open() == Some(plan.ticket.capture)
            && self.foreground(plan.ticket.capture.host)
            && self
                .host
                .is_some_and(|host| host.layout == plan.ticket.layout && host.layout == plan.layout)
            && self.focus == plan.focus
            && plan.runtime
                == self
                    .snapshot
                    .map_or(RuntimeView::Unavailable, RuntimeView::Observed)
            && plan.controls == self.controls
            && plan.reading
                == (self.controls == OverlayControls::MasterOnly && self.observation.is_some())
            && plan.pending == self.pending.is_some()
            && plan.last_ack == self.last_ack
            && plan.action_binding == self.render_binding
            && plan.action_binding == self.current_binding()
            && plan.owned_overlay_cpu == self.timing
    }

    /// Only a completion of the exact issued frame/capture/layout may contribute
    /// an actual CPU overlay sample. No sample means unavailable, never FPS/GPU.
    pub fn finish_frame(&mut self, ticket: FrameTicket, completion: FrameCompletion) -> bool {
        if self.render_ticket != Some(ticket)
            || self.capture.open() != Some(ticket.capture)
            || !self.foreground(ticket.capture.host)
            || self.host.is_none_or(|host| host.layout != ticket.layout)
        {
            return false;
        }
        self.render_ticket = None;
        let binding = self.render_binding.take();
        let pointer_view = self.pointer_issued.take();
        match completion {
            FrameCompletion::Presented { cpu_duration_ns } => {
                self.presented_binding = binding;
                self.pointer_presented = pointer_view.filter(|view| {
                    view.plan.ticket == ticket && Some(view.serial) == self.pointer_serial
                });
                if self.pointer_presented.is_none() {
                    self.pointer_press = None;
                }
                self.timing = cpu_duration_ns.map(|duration_ns| CpuTiming {
                    frame: ticket.frame,
                    duration_ns,
                });
            }
            FrameCompletion::Skipped => {
                self.invalidate_pointer_view();
                self.presented_binding = None;
                self.timing = None;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;

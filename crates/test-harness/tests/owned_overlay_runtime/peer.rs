//! Fixture-only bounded cross-thread owner. Only this worker creates/uses its
//! actual WARP device or RuntimeOwner; no peer native access from the UI thread.
use crate::native::{Lab, Observation, Oracle, Route, Setup, State, SubmitMode};
use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
use gge_ipc::{
    protocol::{Request, Response, SessionId},
    runtime::RuntimeOwner,
    transport::{self, OwnedServer, TransportError},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    core::Interface,
};

const LIMIT: Duration = Duration::from_secs(8);
const MAX_PUMP: usize = 256;

fn step(
    runtime: &mut RuntimeOwner,
    lab: &mut Lab<'_>,
    oracle: &mut Oracle,
    old: &State,
) -> Observation {
    let next = runtime.submitted_frames() + 1;
    let frame = lab
        .step(runtime, SubmitMode::Normal)
        .expect("actual owned G01 consumer");
    assert_eq!(
        (frame.frame, frame.revision, frame.session),
        (next, runtime.revision(), runtime.session())
    );
    old.exact(&lab.state());
    oracle.verify(lab, frame);
    frame
}

pub(super) struct Peer {
    tx: Option<SyncSender<()>>,
    rx: Receiver<Observation>,
    worker: Option<JoinHandle<()>>,
    pub session: SessionId,
    pub last: Observation,
}
impl Peer {
    pub(super) fn start() -> Self {
        let (tx, ticks) = mpsc::sync_channel::<()>(1);
        let (frames, rx) = mpsc::sync_channel::<Observation>(1);
        let worker = thread::spawn(move || {
            let mut device = DeviceSession::<()>::new().unwrap();
            let ticket = device
                .start_with(Driver::Warp, |_, _| Ok::<(), ()>(()))
                .unwrap();
            let (mut runtime, handle) = RuntimeOwner::new().unwrap();
            device
                .with_current(ticket, |_, d, c| {
                    let a: IDXGIAdapter1 = unsafe { d.cast::<IDXGIDevice>().unwrap().GetAdapter() }
                        .unwrap()
                        .cast()
                        .unwrap();
                    assert_ne!(
                        unsafe { a.GetDesc1().unwrap() }.Flags
                            & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
                        0
                    );
                    let setup = Setup::new(d, c, 1, ticket.generation());
                    let old = setup.initial_sentinel(d, c);
                    let mut lab = setup.attach(d, c);
                    let mut oracle = Oracle::new(&lab);
                    let first = step(&mut runtime, &mut lab, &mut oracle, &old);
                    assert_eq!(
                        (first.frame, first.revision, first.route),
                        (1, 0, Route::Off)
                    );
                    let server = OwnedServer::start(handle)
                        .expect("exclusive fixed current-user endpoint for actual fixture");
                    assert!(server.is_running());
                    if frames.send(first).is_ok() {
                        while ticks.recv().is_ok() {
                            if frames
                                .send(step(&mut runtime, &mut lab, &mut oracle, &old))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    server.stop().expect("actual peer stop");
                })
                .unwrap();
            device.suspend(ticket).unwrap();
        });
        let last = rx
            .recv_timeout(LIMIT)
            .expect("actual owned peer first frame and server startup");
        Self {
            tx: Some(tx),
            rx,
            worker: Some(worker),
            session: last.session,
            last,
        }
    }
    fn tick(&mut self) -> Observation {
        self.tx
            .as_ref()
            .unwrap()
            .try_send(())
            .expect("one outstanding owner tick maximum");
        let result = self
            .rx
            .recv_timeout(LIMIT)
            .expect("actual owned frame completed");
        assert_eq!(result.frame, self.last.frame + 1);
        assert_eq!(result.session, self.session);
        assert_eq!(result.epoch, self.last.epoch);
        self.last = result;
        result
    }
    /// Real native transport only; client worker never owns the native graph
    /// or overlay policy. Pump a bounded number of actual owner submissions,
    /// retaining exact receipts to corroborate a returned wire ACK.
    pub(super) fn exchange(&mut self, req: Request) -> (Response, Vec<Observation>) {
        let initialized = self.last.frame;
        let client = thread::spawn(move || transport::request(&req));
        let deadline = Instant::now() + LIMIT;
        let mut frames = Vec::new();
        while !client.is_finished() && Instant::now() < deadline && frames.len() < MAX_PUMP {
            frames.push(self.tick());
            thread::sleep(Duration::from_millis(2));
        }
        let response = client
            .join()
            .expect("actual IPC worker joined")
            .expect("valid real response");
        assert!(
            Instant::now() < deadline,
            "cooperative IPC fixture deadline"
        );
        assert!(!frames.is_empty());
        assert_eq!(frames[0].frame, initialized + 1);
        (response, frames)
    }
    /// Native worker stays live but no owner ticks are issued. The real pipe
    /// and runtime deadline decide the result, not a fabricated timer response.
    pub(super) fn paused(&self, req: Request) -> Result<Response, TransportError> {
        let start = Instant::now();
        let result = thread::spawn(move || transport::request(&req))
            .join()
            .expect("actual paused IPC worker joined");
        assert!(start.elapsed() < LIMIT);
        result
    }
    pub(super) fn stop(mut self) {
        self.tx.take();
        self.worker
            .take()
            .unwrap()
            .join()
            .expect("actual peer shutdown");
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

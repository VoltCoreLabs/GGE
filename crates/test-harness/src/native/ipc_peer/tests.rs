//! Actual two-process Windows WARP owned-frame IPC fixture. No synthetic frame timer or game.
use super::*;
use gge_ipc::protocol::{
    Command, ConfigDocument, ErrorCode, Reply, Request, RuntimeScope, SessionId,
};
use gge_ipc::transport;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[test]
fn owned_peer_child() {
    let Some(ready) = std::env::var_os("GGE_IPC_TEST_READY") else {
        return;
    };
    let stop_path = PathBuf::from(std::env::var_os("GGE_IPC_TEST_STOP").unwrap());
    let stopped = Arc::new(AtomicBool::new(false));
    let watch = Arc::clone(&stopped);
    // Test-only fixture marker watcher off the owner thread. Production has only Ctrl+C.
    let watcher = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !watch.load(Ordering::Acquire) && !stop_path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        watch.store(true, Ordering::Release);
    });
    let result = run_owned(
        Options {
            warp: true,
            ipc_owned: true,
            ..Default::default()
        },
        || stopped.load(Ordering::Acquire),
        || {
            // Setup-only marker after first actual frame and unique fixed pipe creation.
            std::fs::write(&ready, b"owned WARP ready").map_err(|e| e.to_string())
        },
    );
    stopped.store(true, Ordering::Release);
    watcher.join().unwrap();
    result.unwrap();
}
struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl ChildGuard {
    fn ready(&mut self, path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(25);
        while !path.exists() {
            assert!(
                self.0.as_mut().unwrap().try_wait().unwrap().is_none(),
                "owned peer refused/failed startup"
            );
            assert!(Instant::now() < deadline, "owned WARP peer not ready");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn stop(mut self, path: &Path) {
        std::fs::write(path, b"stop fixture").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.0.as_mut().unwrap().try_wait().unwrap() {
                assert!(status.success(), "owned peer failed teardown");
                self.0.take();
                return;
            }
            assert!(Instant::now() < deadline, "owned peer did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
fn spawn(ready: &Path, stop: &Path) -> ChildGuard {
    ChildGuard(Some(
        Process::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native::ipc_peer::tests::owned_peer_child",
                "--nocapture",
            ])
            .env("GGE_IPC_TEST_READY", ready)
            .env("GGE_IPC_TEST_STOP", stop)
            .spawn()
            .unwrap(),
    ))
}
fn call(id: u64, session: Option<SessionId>, command: Command) -> gge_ipc::protocol::Response {
    transport::request(&Request::new(id, session, command).unwrap()).unwrap()
}
#[test]
fn two_process_warp_frame_ack_capture_conflict_replay_and_restart() {
    // No arbitrary endpoint or namespace override in production. FIRST_PIPE_INSTANCE rejects
    // an existing real peer; do not send anything until this specific child signalled readiness.
    let t = tempfile::tempdir().unwrap();
    let ready = t.path().join("ready1");
    let stop = t.path().join("stop1");
    let mut child = spawn(&ready, &stop);
    child.ready(&ready);
    let status = call(1, None, Command::GetStatus);
    assert!(
        matches!(status.reply(),Reply::Status{scope:RuntimeScope::OwnedHarness,frame_id:Some(frame),applied:false,..} if *frame>0)
    );
    let epoch = status.session();
    assert_eq!(status.runtime_revision(), 0);
    let current = call(2, Some(epoch), Command::GetConfig);
    let config = match current.reply() {
        Reply::Config { config } => ConfigDocument::from_preset(
            &config.preset().with_name("IPC WARP exact intent").unwrap(),
        )
        .unwrap(),
        _ => panic!("config"),
    };
    let apply = Command::ApplyConfig {
        expected_revision: 0,
        config: config.clone(),
    };
    let response = call(3, Some(epoch), apply.clone());
    let applied_frame = match response.reply() {
        Reply::AppliedConfig {
            frame_id,
            config: c,
        } if c == &config => *frame_id,
        _ => panic!("actual frame ACK"),
    };
    assert_eq!(response.runtime_revision(), 1);
    assert!(matches!(
        call(3, Some(epoch), apply.clone()).reply(),
        Reply::Error {
            code: ErrorCode::Replay
        }
    ));
    assert!(matches!(
        call(4, Some(epoch), apply).reply(),
        Reply::Error {
            code: ErrorCode::Conflict
        }
    ));
    let snapshot = call(
        5,
        Some(epoch),
        Command::SavePreset {
            expected_revision: 1,
        },
    );
    assert_eq!(snapshot.runtime_revision(), 1);
    assert!(
        matches!(snapshot.reply(),Reply::PresetSnapshot{frame_id,config:c} if *frame_id>=applied_frame && c==&config)
    );
    assert!(
        matches!(call(6,Some(epoch),Command::GetMetrics).reply(),Reply::Metrics{frame_id:Some(f),submitted_frames,cpu_submit_ns:Some(_)} if *submitted_frames==*f && *f>=applied_frame)
    );
    match call(7, Some(epoch), Command::GetCapabilities).reply() {
        Reply::Capabilities { effects } => {
            assert_eq!(effects.len(), 11);
            assert!(effects.iter().all(|effect| !effect.applied));
        }
        _ => panic!("capabilities"),
    }
    child.stop(&stop);
    let unavailable = transport::request(&Request::new(8, None, Command::GetStatus).unwrap());
    assert!(matches!(
        unavailable,
        Err(transport::TransportError::Unavailable)
    ));
    let ready = t.path().join("ready2");
    let stop = t.path().join("stop2");
    let mut child = spawn(&ready, &stop);
    child.ready(&ready);
    let fresh = call(9, None, Command::GetStatus);
    assert_ne!(fresh.session(), epoch);
    assert_eq!(fresh.runtime_revision(), 0);
    let stale = call(
        10,
        Some(epoch),
        Command::SavePreset {
            expected_revision: 1,
        },
    );
    assert!(matches!(
        stale.reply(),
        Reply::Error {
            code: ErrorCode::SessionMismatch
        }
    ));
    child.stop(&stop);
    // Same fixed endpoint; run the new real owned exposure qualification only
    // after the existing baseline/restart children have stopped.
    super::super::ipc_exposure::exercise();
    // Same fixed endpoint, after the exposure server has also stopped.
    super::super::ipc_ao::exercise();
    // Same fixed endpoint, only after the actual AO peer has stopped.
    super::super::swapchain::exercise_ldr_present_peer();
    // Same fixed endpoint, only after the actual LDR peer has stopped.
    fog::exercise();
    // Same fixed endpoint, only after the actual G07 peer has stopped.
    ambient::exercise();
}

mod ambient;
mod fog;

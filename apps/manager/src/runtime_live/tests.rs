//! Actual owned WARP/Win32 pipe Manager adapter fixtures. No game, synthetic applied
//! effect, arbitrary endpoint or timer pretending submission. Local persistence uses only
//! temporary existing managed preset stores, separately from the runtime capture ACK.
use super::*;
use crate::preset_store::{self, EditRequest, LocalError};
use gge_ipc::protocol::{Command, Reply};
use gge_ipc::runtime::RuntimeOwner;
use gge_ipc::transport::OwnedServer;
use gge_presets::{EffectId, Preset};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
        Direct3D11::*,
        Dxgi::{
            Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
            IDXGIAdapter,
        },
    },
};

static FIXTURE_LOCK: Mutex<()> = Mutex::new(());

struct OwnedWarp {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    target: ID3D11RenderTargetView,
    _texture: ID3D11Texture2D,
}
impl OwnedWarp {
    fn new() -> Result<Self, String> {
        let (mut device, mut context, mut level) = (None, None, D3D_FEATURE_LEVEL_11_0);
        // SAFETY: explicitly owned WARP software device, no foreign game/window/device.
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                Some(&mut context),
            )
        }
        .map_err(|e| format!("WARP device: {e}"))?;
        let (device, context) = (
            device.ok_or("missing owned device")?,
            context.ok_or("missing owned context")?,
        );
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: valid single-pixel private texture and owned COM output slot.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
            .map_err(|e| format!("WARP target: {e}"))?;
        let texture = texture.ok_or("missing owned texture")?;
        let mut target = None;
        // SAFETY: same owned D3D11 device; RTV of private compatible RGBA8 texture.
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut target)) }
            .map_err(|e| format!("WARP view: {e}"))?;
        Ok(Self {
            device,
            context,
            target: target.ok_or("missing owned RTV")?,
            _texture: texture,
        })
    }
    fn submit(&self) -> Result<(), String> {
        // SAFETY: one owner thread, owned 1x1 RTV; submit real baseline clear commands.
        // Flush submits; not GPU-completion evidence, no GPU/FPS/VRAM claim.
        unsafe {
            self.context
                .ClearRenderTargetView(&self.target, &[0.25, 0.5, 0.75, 1.0]);
            self.context.Flush();
            self.device.GetDeviceRemovedReason()
        }
        .map_err(|e| format!("owned WARP submit: {e}"))
    }
}
struct Lab {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), String>>>,
}
impl Lab {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let (ready, receive) = mpsc::sync_channel(1);
        let thread = thread::spawn(move || {
            let warp = OwnedWarp::new()?;
            // Non-Send runtime owner is created and used on this exact WARP owner thread.
            let (mut owner, handle) = RuntimeOwner::new().map_err(|e| format!("owner: {e}"))?;
            owner
                .submit_frame(|_| warp.submit())
                .map_err(|e| format!("first owned submission: {e:?}"))?;
            // Fixed endpoint and FIRST_PIPE_INSTANCE refuse a preexisting server. No test
            // override, no connection to an unrelated peer before this start succeeds.
            let server =
                OwnedServer::start(handle).map_err(|e| format!("owned peer start: {e}"))?;
            ready
                .send(())
                .map_err(|_| "fixture readiness receiver dropped".to_owned())?;
            let result = loop {
                if stopping.load(Ordering::Acquire) {
                    break Ok(());
                }
                if !server.is_running() {
                    break Err("owned peer worker stopped".into());
                }
                if let Err(e) = owner.submit_frame(|_| warp.submit()) {
                    break Err(format!("owned WARP frame: {e:?}"));
                }
                thread::sleep(Duration::from_millis(8));
            };
            let stopped = server.stop().map_err(|e| format!("owned peer stop: {e}"));
            result?;
            stopped
        });
        let lab = Self {
            stop,
            thread: Some(thread),
        };
        if receive.recv_timeout(Duration::from_secs(15)).is_err() {
            lab.stop.store(true, Ordering::Release);
            panic!("actual WARP peer not ready (device/endpoint refused startup)");
        }
        lab
    }
    fn shutdown(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .map_err(|_| "owned WARP worker panicked".to_owned())?,
            None => Ok(()),
        }
    }
    fn stop(mut self) {
        self.shutdown().unwrap();
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn target(session: &str, revision: &str) -> Value {
    json!({"sessionId":session,"expectedRevision":revision})
}
fn local_target(local: &Value, profile: &str) -> Value {
    json!({"schemaVersion":1,"storeId":local["storeId"],"expectedRevision":local["revision"],"profileId":profile})
}
fn apply_req(session: &str, revision: &str, preset_json: &str) -> ApplyRequest {
    serde_json::from_value(json!({"target":target(session,revision),"json":preset_json})).unwrap()
}
fn reset_req(session: &str, revision: &str) -> ResetRequest {
    serde_json::from_value(json!({"target":target(session,revision),"effect":"G01"})).unwrap()
}
fn save_req(session: &str, revision: &str, local: Value) -> SaveRequest {
    serde_json::from_value(json!({"target":target(session,revision),"local":local})).unwrap()
}
fn local_open(path: &Path) -> Value {
    serde_json::to_value(preset_store::open_local(path).unwrap()).unwrap()
}
fn local_edit(path: &Path, now: &Value, operation: Value) -> Value {
    let request:EditRequest=serde_json::from_value(json!({"schemaVersion":1,"storeId":now["storeId"],"expectedRevision":now["revision"],"operation":operation})).unwrap();
    serde_json::to_value(preset_store::edit_local(path, request).unwrap()).unwrap()
}
fn active_custom(path: &Path, name: &str) -> (String, Value) {
    let snapshot = local_open(path);
    let created = local_edit(path, &snapshot, json!({"op":"create","name":name}));
    let id = created["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name && p["builtin"] == false)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let selected = local_edit(path, &created, json!({"op":"select","profile":id}));
    assert_eq!(selected["activeProfile"], id);
    (id, selected)
}
fn preset_text(value: &Value) -> Preset {
    Preset::from_json(value["currentJson"].as_str().unwrap().as_bytes()).unwrap()
}
fn enabled_config(original: &str) -> String {
    let mut json: Value = serde_json::from_str(original).unwrap();
    json["master_enabled"] = true.into();
    json["effects"]["post"]["enabled"] = true.into();
    serde_json::to_string(&json).unwrap()
}
fn assert_owned_snapshot(snapshot: &RuntimeSnapshot) {
    assert_eq!(snapshot.protocol_version, 1);
    assert_eq!(snapshot.scope, "owned_harness");
    assert!(!snapshot.applied);
    assert!(
        snapshot
            .status_frame_id
            .as_deref()
            .is_some_and(|s| decimal(s).unwrap() > 0)
    );
    assert!(
        snapshot
            .metrics_frame_id
            .as_deref()
            .is_some_and(|s| decimal(s).unwrap() > 0)
    );
    assert!(decimal(&snapshot.submitted_frames).unwrap() > 0);
    assert!(
        snapshot
            .cpu_submit_ns
            .as_deref()
            .is_some_and(|s| decimal(s).is_ok())
    );
    assert_eq!(snapshot.effects.len(), 11);
    assert!(
        snapshot
            .effects
            .iter()
            .all(|e| e.availability == "unavailable" && !e.applied)
    );
    assert!(Preset::from_json(snapshot.config_json.as_bytes()).is_ok());
}
fn assert_ack(ack: &RuntimeAck, session: &str, expected: &str, revision: &str) {
    assert_eq!(ack.protocol_version, 1);
    assert_eq!(ack.scope, "owned_harness");
    assert_eq!(ack.session_id, session);
    assert_eq!(ack.expected_revision, expected);
    assert_eq!(ack.runtime_revision, revision);
    assert!(decimal(&ack.request_id).unwrap() > 0);
    assert!(decimal(&ack.frame_id).unwrap() > 0);
    assert!(!ack.applied);
    assert!(Preset::from_json(ack.config_json.as_bytes()).is_ok());
}

#[test]
fn actual_manager_owned_warp_pipe_ack_capture_and_separate_durable_cas() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let lab = Lab::start();
    // connect/refresh perform the four separate native status/config/capability/metrics calls.
    let initial = connect().unwrap();
    assert_owned_snapshot(&initial);
    assert_eq!(initial.runtime_revision, "0");
    assert!(!initial.master_requested);
    let epoch = initial.session_id.clone();
    let again = refresh(&epoch).unwrap();
    assert_owned_snapshot(&again);
    assert_eq!(again.session_id, epoch);
    assert_eq!(again.runtime_revision, "0");
    assert!(
        decimal(&again.submitted_frames).unwrap() >= decimal(&initial.submitted_frames).unwrap()
    );

    let desired = enabled_config(&initial.config_json);
    let applied = apply(apply_req(&epoch, "0", &desired)).unwrap();
    assert_ack(&applied, &epoch, "0", "1");
    assert_eq!(applied.operation, "apply_config");
    assert_eq!(applied.effect, None);
    let typed = Preset::from_json(applied.config_json.as_bytes()).unwrap();
    assert!(typed.master_requested() && typed.effect_intent(EffectId::G01));
    let current = refresh(&epoch).unwrap();
    assert_owned_snapshot(&current);
    assert_eq!(current.runtime_revision, "1");
    assert!(current.master_requested);
    let g01 = current.effects.iter().find(|e| e.id == "G01").unwrap();
    assert!(g01.requested && g01.effective && !g01.applied);
    let target = crate::state::Target {
        session: epoch.clone(),
        revision: "1".into(),
    };
    let diagnostic = collect_diagnostics(target.clone()).unwrap();
    assert_eq!(diagnostic.target, target);
    assert!(diagnostic.master_requested);
    assert!(diagnostic.status_frame.is_some() && diagnostic.metrics_frame.is_some());
    assert!(diagnostic.submitted_frames > 0 && diagnostic.cpu_submit_ns.is_some());
    assert_eq!(diagnostic.effects.len(), 11);
    assert!(
        diagnostic
            .effects
            .iter()
            .any(|e| e.id == "G01" && e.requested && e.effective)
    );
    let export = diagnostic.export();
    assert!(!export.text().contains(&epoch));
    assert!(matches!(
        collect_diagnostics(crate::state::Target {
            session: epoch.clone(),
            revision: "0".into()
        }),
        Err(BridgeError::Conflict)
    ));

    assert!(matches!(
        apply(apply_req(&epoch, "0", &desired)),
        Err(BridgeError::Conflict)
    ));
    assert_eq!(refresh(&epoch).unwrap().runtime_revision, "1");
    let reset = reset(reset_req(&epoch, "1")).unwrap();
    assert_ack(&reset, &epoch, "1", "2");
    assert_eq!(reset.operation, "reset_effect");
    assert_eq!(reset.effect, Some("G01"));
    let reset_preset = Preset::from_json(reset.config_json.as_bytes()).unwrap();
    assert!(reset_preset.master_requested() && !reset_preset.effect_intent(EffectId::G01));

    let local = tempfile::tempdir().unwrap();
    let root = local.path();
    let (profile, selected) = active_custom(root, "Keep local label");
    let previous_revision = selected["revision"].as_u64().unwrap();
    let receipt = save(
        root,
        save_req(&epoch, "2", local_target(&selected, &profile)),
    )
    .unwrap();
    assert_ack(&receipt.ack, &epoch, "2", "2");
    assert_eq!(receipt.ack.operation, "save_preset");
    let LocalPersist::Receipt { snapshot } = receipt.local else {
        panic!("capture did not durably persist")
    };
    let saved = serde_json::to_value(snapshot).unwrap();
    assert_eq!(saved["revision"].as_u64(), Some(previous_revision + 1));
    assert_eq!(saved["persistence"], "saved");
    assert_eq!(saved["durability"], "file_synced_and_visible");
    assert_eq!(saved["activeProfile"], profile);
    assert_eq!(preset_text(&saved).name(), "Keep local label");
    let exact = Preset::from_json(receipt.ack.config_json.as_bytes())
        .unwrap()
        .with_name("Keep local label")
        .unwrap();
    assert!(preset_text(&saved) == exact);
    let reopened = local_open(root);
    assert_eq!(reopened["revision"], saved["revision"]);
    assert_eq!(reopened["currentJson"], saved["currentJson"]);
    assert_eq!(refresh(&epoch).unwrap().runtime_revision, "2");
    assert!(matches!(
        save(
            root,
            save_req(&epoch, "2", local_target(&selected, &profile))
        ),
        Err(BridgeError::LocalConflict)
    ));
    assert!(matches!(
        save(root, save_req(&epoch, "1", local_target(&saved, &profile))),
        Err(BridgeError::Conflict)
    ));
    assert_eq!(local_open(root)["revision"], saved["revision"]);

    // Real capture receipt, then an independent durable local CAS before the adapter commits.
    // The local conflict is separate from the valid runtime receipt; never save stale bytes.
    let local_target: RuntimeSaveTarget =
        serde_json::from_value(local_target(&saved, &profile)).unwrap();
    let capture = issue(
        Some(session(&epoch).unwrap()),
        Command::SavePreset {
            expected_revision: 2,
        },
        false,
    )
    .unwrap();
    assert!(matches!(capture.reply(), Reply::PresetSnapshot { .. }));
    let changed = local_edit(
        root,
        &saved,
        json!({"op":"rename","profile":profile,"name":"Independent edit"}),
    );
    let outcome =
        finish_capture(root, &local_target, session(&epoch).unwrap(), 2, &capture).unwrap();
    assert_ack(&outcome.ack, &epoch, "2", "2");
    assert_eq!(outcome.ack.operation, "save_preset");
    assert!(matches!(
        outcome.local,
        LocalPersist::Failed {
            code: LocalError::Conflict
        }
    ));
    let after = local_open(root);
    assert_eq!(after["revision"], changed["revision"]);
    assert_eq!(after["currentJson"], changed["currentJson"]);
    assert_eq!(preset_text(&after).name(), "Independent edit");
    assert_eq!(refresh(&epoch).unwrap().runtime_revision, "2");

    // Wrong peer epoch never authorizes another mutation/capture; then stop and restart real WARP.
    let mut wrong = session(&epoch).unwrap().as_bytes();
    wrong[0] ^= 0x80;
    if wrong == [0; 16] {
        wrong[1] = 1;
    }
    let wrong = SessionId::from_bytes(wrong).unwrap().as_token();
    assert!(matches!(refresh(&wrong), Err(BridgeError::SessionMismatch)));
    assert!(matches!(
        apply(apply_req(&wrong, "2", &desired)),
        Err(BridgeError::SessionMismatch)
    ));
    assert_eq!(refresh(&epoch).unwrap().runtime_revision, "2");
    lab.stop();
    assert!(matches!(connect(), Err(BridgeError::Disconnected)));
    let restarted = Lab::start();
    let fresh = connect().unwrap();
    assert_owned_snapshot(&fresh);
    assert_ne!(fresh.session_id, epoch);
    assert_eq!(fresh.runtime_revision, "0");
    assert!(matches!(refresh(&epoch), Err(BridgeError::SessionMismatch)));
    restarted.stop();
}

#[test]
fn local_builtin_and_v1_persist_refuse_without_recreate_or_implicit_migration() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let lab = Lab::start();
    let runtime = connect().unwrap();
    let epoch = runtime.session_id;
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let initial = local_open(root);
    let builtin = initial["activeProfile"].as_str().unwrap();
    assert!(builtin.starts_with("builtin:"));
    assert!(matches!(
        save(root, save_req(&epoch, "0", local_target(&initial, builtin))),
        Err(BridgeError::LocalImmutable)
    ));
    assert_eq!(local_open(root)["revision"], initial["revision"]);
    let old = r#"{"schema_version":1,"preset_name":"Legacy custom","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;
    let imported = local_edit(root, &initial, json!({"op":"import","json":old}));
    let id = imported["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Legacy custom")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let selected = local_edit(root, &imported, json!({"op":"select","profile":id}));
    assert_eq!(preset_text(&selected).schema_version(), 1);
    assert!(matches!(
        save(root, save_req(&epoch, "0", local_target(&selected, &id))),
        Err(BridgeError::LocalInvalid)
    ));
    let after = local_open(root);
    assert_eq!(after["revision"], selected["revision"]);
    assert_eq!(after["currentJson"], selected["currentJson"]);
    // A stale local target on a missing store cannot create a new app-data child/receipt.
    let missing = tempfile::tempdir().unwrap();
    assert!(matches!(
        save(
            missing.path(),
            save_req(&epoch, "0", local_target(&selected, &id))
        ),
        Err(BridgeError::LocalUnavailable)
    ));
    assert_eq!(std::fs::read_dir(missing.path()).unwrap().count(), 0);
    assert_eq!(refresh(&epoch).unwrap().runtime_revision, "0");
    lab.stop();
}

#[test]
fn command_wrappers_reject_positional_duplicate_unknown_and_scalar_aliases() {
    let id = "11111111111111111111111111111111";
    let apply_good =
        format!(r#"{{"target":{{"sessionId":"{id}","expectedRevision":"0"}},"json":"{{}}"}}"#);
    let reset_good =
        format!(r#"{{"target":{{"sessionId":"{id}","expectedRevision":"0"}},"effect":"G01"}}"#);
    let save_good = format!(
        r#"{{"target":{{"sessionId":"{id}","expectedRevision":"0"}},"local":{{"schemaVersion":1,"storeId":"{id}","expectedRevision":1,"profileId":"custom:11111111111141118111111111111111"}}}}"#
    );
    assert!(serde_json::from_str::<ApplyRequest>(&apply_good).is_ok());
    assert!(serde_json::from_str::<ResetRequest>(&reset_good).is_ok());
    assert!(serde_json::from_str::<SaveRequest>(&save_good).is_ok());
    for invalid in [
        "[]".to_owned(),
        apply_good.replace("\"json\":", "\"json\":\"x\",\"json\":"),
        apply_good.replace("\"target\":", "\"unknown\":0,\"target\":"),
        apply_good.replace("\"expectedRevision\":\"0\"", "\"expectedRevision\":0"),
        apply_good.replace("\"sessionId\":", "\"unknown\":1,\"sessionId\":"),
        format!(r#"{{"target":["{id}","0"],"json":"{{}}"}}"#),
    ] {
        assert!(serde_json::from_str::<ApplyRequest>(&invalid).is_err());
    }
    for invalid in [
        "[]".to_owned(),
        reset_good.replace("\"effect\":", "\"effect\":\"G01\",\"effect\":"),
        reset_good.replace("\"effect\":", "\"extra\":true,\"effect\":"),
        format!(r#"{{"target":["{id}","0"],"effect":"G01"}}"#),
    ] {
        assert!(serde_json::from_str::<ResetRequest>(&invalid).is_err());
    }
    for invalid in [
        "[]".to_owned(),
        save_good.replace("\"storeId\":", "\"storeId\":\"duplicate\",\"storeId\":"),
        save_good.replace("\"profileId\":", "\"unknown\":0,\"profileId\":"),
        save_good.replace("\"expectedRevision\":1", "\"expectedRevision\":\"1\""),
        format!(
            r#"{{"target":{{"sessionId":"{id}","expectedRevision":"0"}},"local":[1,"{id}",1,"custom:11111111111141118111111111111111"]}}"#
        ),
    ] {
        assert!(serde_json::from_str::<SaveRequest>(&invalid).is_err());
    }
    assert_eq!(decimal("0").unwrap(), 0);
    assert_eq!(decimal(&u64::MAX.to_string()).unwrap(), u64::MAX);
    for invalid in ["", "01", "+1", "-1", " 1", "1.0", "18446744073709551616"] {
        assert!(decimal(invalid).is_err());
    }
    for invalid in [
        "",
        "00000000000000000000000000000000",
        "ABCDEF11111111111111111111111111",
    ] {
        assert!(session(invalid).is_err());
    }
}

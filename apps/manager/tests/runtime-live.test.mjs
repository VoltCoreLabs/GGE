import { describe, expect, test, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { EFFECTS, callLocal, parseLocalSnapshot } from "../src/preset-local.ts";
import { RuntimePanel } from "../src/RuntimePanel.tsx";
import {
  parseRuntimeSnapshot, parseRuntimeAck, parseSaveOutcome, localTarget, matchesAck,
  matchesLocalReceipt, runtimeTarget, blankLiveState, acceptSnapshot, acceptAck,
  loadDraft, canApplyDraft, disconnectState, LiveRequests, LocalLease, InvocationTracker, callRuntime,
  readRuntime, sendRuntimeApply, sendRuntimeReset, sendRuntimeSave,
} from "../src/runtime-live.ts";

// A checked v2 document, not a game setting or claim of a live graphical effect.
const intent = {
  schema_version: 2, preset_name: "Natural", look: "natural", master_enabled: false,
  quality: {tier: "balanced", mode: "adaptive", target_extra_gpu_ms: 1.5, max_vram_mib: 400},
  effects: {
    post: {enabled: false, tone_mapping: "auto"}, ao: {enabled: false, intensity: 0.0},
    ssgi: {enabled: false, quality: "low"}, skylight: {enabled: false},
    reflections: {enabled: false, quality: "low"}, contact_shadows: {enabled: false},
    fog: {enabled: false}, clouds: {enabled: false, coverage: 0.0},
    water_wetness: {enabled: false}, materials: {enabled: false},
    weather: {enabled: false, phase: "day", weather: "clear"},
  },
};
const configJson = JSON.stringify(intent);
const editedJson = JSON.stringify({...intent, master_enabled: true, effects: {...intent.effects, ao: {enabled: true, intensity: 0.5}}});
const epoch = "1234567890ab4def81234567890abcde";
const otherEpoch = "1234567890ab4def81234567890abcdf";
const storeId = "1234567890abcdef1234567890abcdef";
const custom = "custom:1234567890ab4def81234567890abcde";
const otherCustom = "custom:1234567890ab4def81234567890abcdf";
const wide = "9007199254740993"; // greater than Number.MAX_SAFE_INTEGER; never coerce to Number
const effects = EFFECTS.map(id => ({id, requested:false, effective:false, availability:"unavailable", applied:false}));
const good = {protocolVersion:1,scope:"owned_harness",sessionId:epoch,runtimeRevision:wide,statusFrameId:"10",masterRequested:false,applied:false,metricsFrameId:"12",submittedFrames:"12",cpuSubmitNs:"830",configJson,effects};
const ack = {protocolVersion:1,scope:"owned_harness",sessionId:epoch,requestId:"9007199254740995",expectedRevision:wide,runtimeRevision:"9007199254740994",frameId:"13",operation:"apply_config",effect:null,configJson:editedJson,applied:false};
const resetAck = {...ack,operation:"reset_effect",effect:"G02",configJson};
const saveAck = {...ack,operation:"save_preset",runtimeRevision:wide,configJson};
const profiles = ["natural","cinematic","performance"].map(name => ({id:`builtin:${name}`,name,schemaVersion:2,builtin:true})).concat([{id:custom,name:"My profile",schemaVersion:2,builtin:false},{id:otherCustom,name:"Other profile",schemaVersion:2,builtin:false}]);
const localJson = JSON.stringify({...intent,preset_name:"My profile"});
const local = {schemaVersion:1,storeId,revision:7,mode:"catalog",persistence:"loaded",durability:null,runtimeLink:"not_connected",applied:false,activeProfile:custom,profiles,currentJson:localJson,originalJson:localJson,gates:EFFECTS.map(id=>({id,requested:false,effective:false,availability:"unavailable",disposition:"off",evidence:"no_verified_build",applied:false}))};
const localReceipt = {...local,revision:8,persistence:"saved",durability:"file_synced_and_visible"};
const capture = {ack:saveAck,local:{kind:"receipt",snapshot:localReceipt}};

describe("owned-harness runtime receipts, not live GTA effects", () => {
  test("strict authoritative snapshot keeps native u64 precision and refuses malformed scope/metrics/effects", () => {
    expect(parseRuntimeSnapshot(good)).toEqual(good);
    expect(parseRuntimeSnapshot({...good,runtimeRevision:"18446744073709551615"})?.runtimeRevision).toBe("18446744073709551615");
    // The wire contract permits real gaps in frame IDs, never a count greater than the frame.
    expect(parseRuntimeSnapshot({...good,metricsFrameId:"14",submittedFrames:"12"})).not.toBeNull();
    expect(parseRuntimeSnapshot({...good,statusFrameId:null,metricsFrameId:null,submittedFrames:"0",cpuSubmitNs:null})).not.toBeNull();
    for (const bad of [
      null, [], {...good,protocolVersion:2}, {...good,scope:"game"}, {...good,extra:true},
      {...good,sessionId:"0".repeat(32)}, {...good,sessionId:epoch.toUpperCase()},
      {...good,runtimeRevision:Number(wide)}, {...good,runtimeRevision:"01"},
      {...good,runtimeRevision:"18446744073709551616"}, {...good,runtimeRevision:"-1"},
      {...good,applied:true}, {...good,masterRequested:true}, {...good,configJson:"{}"},
      {...good,metricsFrameId:"0"}, {...good,metricsFrameId:"11",submittedFrames:"12"},
      {...good,statusFrameId:"13",metricsFrameId:"12"}, {...good,metricsFrameId:null,submittedFrames:"12"},
      {...good,statusFrameId:"10",metricsFrameId:null,submittedFrames:"0",cpuSubmitNs:null},
      {...good,statusFrameId:null,metricsFrameId:null,submittedFrames:"0",cpuSubmitNs:"1"},
      {...good,cpuSubmitNs:"-1"}, {...good,cpuSubmitNs:123}, {...good,effects:effects.slice(1)},
      {...good,effects:[effects[1],effects[0],...effects.slice(2)]},
      {...good,effects:[{...effects[0],availability:"verified"},...effects.slice(1)]},
      {...good,effects:[{...effects[0],applied:true},...effects.slice(1)]},
      {...good,effects:[{...effects[0],effective:true},...effects.slice(1)]},
    ]) expect(parseRuntimeSnapshot(bad),JSON.stringify(bad)?.slice(0,200)).toBeNull();
  });

  test("ACK operation, exact revision relation and explicit unavailable application state are strict", () => {
    expect(parseRuntimeAck(ack)).toEqual(ack);
    expect(parseRuntimeAck(resetAck)).toEqual(resetAck);
    expect(parseRuntimeAck(saveAck)).toEqual(saveAck);
    for (const bad of [
      null, [], {...ack,protocolVersion:2}, {...ack,scope:"game"}, {...ack,extra:true},
      {...ack,applied:true}, {...ack,requestId:"0"}, {...ack,requestId:1},
      {...ack,frameId:"0"}, {...ack,frameId:"01"}, {...ack,expectedRevision:"01"},
      {...ack,runtimeRevision:wide}, {...ack,runtimeRevision:"9007199254740995"},
      {...ack,operation:"save_preset"}, {...ack,effect:"G02"},
      {...resetAck,effect:null}, {...resetAck,effect:"G12"}, {...saveAck,effect:"G01"},
      {...ack,configJson:"{}"},
    ]) expect(parseRuntimeAck(bad),JSON.stringify(bad)?.slice(0,200)).toBeNull();
  });

  test("save distinguishes a real local receipt from a partial failure after runtime capture", () => {
    expect(parseSaveOutcome(capture)).toEqual(capture);
    const failed = {ack:saveAck,local:{kind:"failed",code:"conflict"}};
    expect(parseSaveOutcome(failed)).toEqual(failed);
    for (const bad of [null, {ack:saveAck}, {...capture,ack}, {...capture,extra:true},
      {...capture,local:{kind:"receipt",snapshot:{...localReceipt,applied:true}}},
      {...capture,local:{kind:"failed",code:"invented"}},
      {...capture,local:{kind:"failed",code:"conflict",snapshot:localReceipt}},
    ]) expect(parseSaveOutcome(bad)).toBeNull();
  });
});

describe("actual Manager frontend native invocation helpers", () => {
  test("browser preview is silent, native connect/refresh use fixed commands and epoch", async () => {
    const invoke = vi.fn(async () => good);
    expect(await readRuntime(false,invoke)).toEqual({kind:"preview"});
    expect(invoke).not.toHaveBeenCalled();
    expect(await readRuntime(true,invoke)).toEqual({kind:"ok",value:good});
    expect(await readRuntime(true,invoke,epoch)).toEqual({kind:"ok",value:good});
    expect(invoke.mock.calls.map(([command])=>command)).toEqual(["runtime_lab_connect","runtime_lab_refresh"]);
    expect(invoke.mock.calls[0][1] ?? undefined).toBeUndefined();
    expect(invoke.mock.calls[1][1]).toEqual({sessionId:epoch});
  });

  test("apply, reset and capture correlate exact target and issue only specified native commands", async () => {
    const target = runtimeTarget(good);
    expect(target).toEqual({sessionId:epoch,expectedRevision:wide});
    const destination = localTarget(local);
    expect(destination).toEqual({schemaVersion:1,storeId,expectedRevision:7,profileId:custom});
    expect(localTarget({...local,activeProfile:"builtin:natural"})).toBeNull();
    expect(localTarget({...local,profiles:profiles.map(p=>p.id === custom ? {...p,schemaVersion:1} : p)})).toBeNull();
    const invoke = vi.fn(async (command)=> ({runtime_lab_apply:ack,runtime_lab_reset:resetAck,runtime_lab_save:capture})[command]);
    expect(await sendRuntimeApply(true,invoke,target,editedJson)).toEqual({kind:"ok",value:ack});
    expect(await sendRuntimeReset(true,invoke,target,"G02")).toEqual({kind:"ok",value:resetAck});
    expect(await sendRuntimeSave(true,invoke,target,destination)).toEqual({kind:"ok",value:capture});
    expect(invoke.mock.calls).toEqual([
      ["runtime_lab_apply",{request:{target,json:editedJson}}],
      ["runtime_lab_reset",{request:{target,effect:"G02"}}],
      ["runtime_lab_save",{request:{target,local:destination}}],
    ]);
    invoke.mockClear();
    expect(await sendRuntimeApply(false,invoke,target,editedJson)).toEqual({kind:"preview"});
    expect(await sendRuntimeReset(false,invoke,target,"G02")).toEqual({kind:"preview"});
    expect(await sendRuntimeSave(false,invoke,target,destination)).toEqual({kind:"preview"});
    expect(invoke).not.toHaveBeenCalled();
  });

  test("timeout, native conflict and malformed receipts never retry or claim a mutation was applied", async () => {
    const read = vi.fn(async()=>good);
    expect(await callRuntime(false,read,parseRuntimeSnapshot,false)).toEqual({kind:"preview"});
    expect(read).not.toHaveBeenCalled();
    const conflict = vi.fn(async()=>{throw "conflict";});
    expect(await callRuntime(true,conflict,parseRuntimeAck,true)).toEqual({kind:"error",code:"conflict"});
    expect(conflict).toHaveBeenCalledTimes(1);
    const malformed = vi.fn(async()=>({...ack,applied:true}));
    expect(await callRuntime(true,malformed,parseRuntimeAck,true)).toEqual({kind:"error",code:"uncertain"});
    expect(malformed).toHaveBeenCalledTimes(1);
    let late;
    const pending = vi.fn(()=>new Promise(resolve=>{late=resolve;}));
    expect(await callRuntime(true,pending,parseRuntimeAck,true,5)).toEqual({kind:"error",code:"uncertain"});
    late(ack);
    await Promise.resolve();
    expect(pending).toHaveBeenCalledTimes(1);
    const disconnected = vi.fn(async()=>{throw "disconnected";});
    expect((await callRuntime(true,disconnected,parseRuntimeSnapshot,false)).kind).toBe("error");
    expect(disconnected).toHaveBeenCalledTimes(1);
  });
});

describe("runtime/local revision provenance and response invalidation", () => {
  test("correlation rejects wrong session/revision/operation/effect and unrelated local receipts", () => {
    const target = runtimeTarget(good);
    expect(matchesAck(ack,target,"apply_config")).toBe(true);
    expect(matchesAck(resetAck,target,"reset_effect","G02")).toBe(true);
    expect(matchesAck(saveAck,target,"save_preset")).toBe(true);
    expect(matchesAck({...ack,sessionId:otherEpoch},target,"apply_config")).toBe(false);
    expect(matchesAck({...ack,expectedRevision:"1",runtimeRevision:"2"},target,"apply_config")).toBe(false);
    expect(matchesAck(resetAck,target,"apply_config")).toBe(false);
    expect(matchesAck(resetAck,target,"reset_effect","G01")).toBe(false);
    const destination = localTarget(local);
    expect(matchesLocalReceipt(capture,destination)).toBe(true); // local label is retained
    expect(matchesLocalReceipt({...capture,local:{kind:"receipt",snapshot:{...local,revision:7,persistence:"unchanged"}}},destination)).toBe(true);
    for (const snapshot of [
      {...localReceipt,storeId:"0".repeat(32)}, {...localReceipt,revision:9},
      {...localReceipt,activeProfile:otherCustom},
      {...localReceipt,currentJson:JSON.stringify({...intent,preset_name:"My profile",look:"cinematic"})},
    ]) expect(matchesLocalReceipt({...capture,local:{kind:"receipt",snapshot}},destination)).toBe(false);
    expect(matchesLocalReceipt({ack:saveAck,local:{kind:"failed",code:"conflict"}},destination)).toBe(false);
  });

  test("dirty draft cannot retarget across revision, disconnect or new epoch; ACK doesn't retain stale metrics", () => {
    let state = acceptSnapshot(blankLiveState(),good);
    expect(canApplyDraft(state)).toBe(true);
    state = {...state,draft:loadDraft(state.current,editedJson,true)};
    expect(canApplyDraft(state)).toBe(true);
    const newer = acceptSnapshot(state,{...good,runtimeRevision:"9007199254740994"});
    expect(newer.draft.text).toBe(editedJson);
    expect(canApplyDraft(newer)).toBe(false);
    const disconnected = disconnectState(newer);
    expect(disconnected.current).toBeNull();
    expect(disconnected.snapshot).toBeNull();
    expect(disconnected.lastAck).toBeNull();
    expect(disconnected.draft.text).toBe(editedJson);
    expect(canApplyDraft(disconnected)).toBe(false);
    const reconnected = acceptSnapshot(disconnected,{...good,sessionId:otherEpoch});
    expect(reconnected.draft.text).toBe(editedJson);
    expect(canApplyDraft(reconnected)).toBe(false);
    expect(canApplyDraft({...reconnected,draft:loadDraft(reconnected.current)})).toBe(true);
    const appliedIntent = acceptAck(state,ack);
    expect(appliedIntent.snapshot).toBeNull(); // old frame metrics no longer authoritative
    expect(appliedIntent.current).toEqual({sessionId:epoch,runtimeRevision:ack.runtimeRevision,configJson:editedJson});
    expect(appliedIntent.lastAck.applied).toBe(false);
    expect(appliedIntent.draft.dirty).toBe(false);
    expect(canApplyDraft(appliedIntent)).toBe(true);
    const captured = acceptAck(state,saveAck);
    expect(captured.draft.text).toBe(editedJson); // capture is authoritative runtime JSON, not draft apply
    expect(captured.draft.dirty).toBe(true);
    expect(captured.snapshot).toBeNull();
  });

  test("late-generation gate protects pending operation and local lease excludes same-window overlap", () => {
    const requests = new LiveRequests();
    const first = requests.start("connect");
    expect(first).not.toBeNull();
    expect(requests.current(first)).toBe(true);
    expect(requests.pending()).toBe("connect");
    expect(requests.start("apply_config")).toBeNull();
    requests.invalidate();
    expect(requests.current(first)).toBe(false);
    expect(requests.pending()).toBe("connect"); // no overlapping operation merely because UI disconnected
    expect(requests.start("connect")).toBeNull();
    expect(requests.finish({...first})).toBe(false);
    expect(requests.finish(first)).toBe(true);
    expect(requests.pending()).toBeNull();
    const second = requests.start("refresh");
    expect(requests.current(first)).toBe(false);
    expect(requests.current(second)).toBe(true);
    expect(second.generation).not.toBe(first.generation);
    expect(requests.finish(first)).toBe(false);
    expect(requests.finish(second)).toBe(true);
    const lease = new LocalLease();
    expect(lease.acquire()).toBe(true);
    expect(lease.acquire()).toBe(false);
    lease.release();
    expect(lease.acquire()).toBe(true);
    lease.release();
  });

  test("JS timeouts retain the actual invocation ticket and shared lease until settlement", async () => {
    const deferred = () => {
      let resolve, reject;
      const promise = new Promise((ok,err)=>{resolve=ok;reject=err;});
      return {promise,resolve,reject};
    };
    const requests = new LiveRequests();
    const lease = new LocalLease();
    const ticket = requests.start("save_preset");
    expect(lease.acquire()).toBe(true);
    const native = deferred(), displayed = deferred();
    const tracker = new InvocationTracker();
    const invoke = vi.fn(()=>native.promise);
    let adopted = null, completed = false;
    // Same sequence as the actual RuntimePanel: publish timeout immediately, retain lease and
    // action ticket until the potentially mutating Tauri invocation actually settles.
    const action = (async()=>{
      try {
        const result = await callRuntime(true,()=>tracker.run(invoke),parseSaveOutcome,true,5);
        if(requests.current(ticket)&&result.kind==="ok")adopted=result.value;
        displayed.resolve(result);
      } finally {
        await tracker.settle();
        lease.release();
        requests.finish(ticket);
        completed=true;
      }
    })();
    expect(await displayed.promise).toEqual({kind:"error",code:"uncertain"});
    expect(completed).toBe(false);
    expect(requests.pending()).toBe("save_preset");
    expect(lease.acquire()).toBe(false);
    expect(requests.start("apply_config")).toBeNull();
    requests.invalidate(); // explicit disconnect doesn't release a still-running request
    expect(requests.current(ticket)).toBe(false);
    expect(requests.start("connect")).toBeNull();
    expect(lease.acquire()).toBe(false);
    native.resolve(capture); // genuine late receipt cannot silently retarget or mark success
    await action;
    expect(adopted).toBeNull();
    expect(completed).toBe(true);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(requests.pending()).toBeNull();
    expect(lease.acquire()).toBe(true);
    const next=requests.start("connect");
    expect(requests.current(next)).toBe(true);
    expect(requests.current(ticket)).toBe(false);
    requests.finish(next);lease.release();

    // The local preset panel uses the same lease and tracks rejection as settlement too.
    // A native CAS failure after the JS deadline must not leave the UI busy forever or retry.
    const localNative=deferred(), localDisplayed=deferred(), localTracker=new InvocationTracker();
    expect(lease.acquire()).toBe(true);
    const localInvoke=vi.fn(()=>localNative.promise);
    let localAdopted=null,localCompleted=false;
    const localAction=(async()=>{
      try {
        const result=await callLocal(true,()=>localTracker.run(localInvoke),parseLocalSnapshot,5);
        if(result.kind==="ok")localAdopted=result.value;
        localDisplayed.resolve(result);
      } finally {
        await localTracker.settle();
        lease.release();localCompleted=true;
      }
    })();
    expect(await localDisplayed.promise).toEqual({kind:"error",code:"uncertain"});
    expect(localCompleted).toBe(false);
    expect(lease.acquire()).toBe(false);
    localNative.reject("conflict");
    await localAction;
    expect(localAdopted).toBeNull();
    expect(localCompleted).toBe(true);
    expect(localInvoke).toHaveBeenCalledTimes(1);
    expect(lease.acquire()).toBe(true);lease.release();
  });

  test("Russian and English owned-lab panel renders explicit disconnected native controls and inert preview", () => {
    const render = (language,native) => renderToStaticMarkup(createElement(RuntimePanel,{
      language,native,localSnapshot:null,localBusy:false,acquireLocal:()=>true,
      releaseLocal:()=>undefined,onLocalResult:()=>undefined,
    }));
    const english = render("en",true);
    const russian = render("ru",true);
    const preview = render("en",false);
    expect(english).toContain("GGE native lab");
    expect(english).toContain("Connect to lab");
    expect(english).toContain("No lab connection");
    expect(russian).toContain("Нативный стенд GGE");
    expect(english).toMatch(/<button[^>]*>Connect to lab<\/button>/);
    expect(preview).toMatch(/<button[^>]*disabled[^>]*>Connect to lab<\/button>/);
  });
});

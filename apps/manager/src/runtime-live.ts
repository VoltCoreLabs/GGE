/** Native owned-lab UI contract. Never a game/runtime attach, FPS, or effect application claim. */
import { EFFECTS, MAX_PRESET_BYTES, parseLocalSnapshot, utf8Length, type EffectId, type ErrorCode as LocalError, type LocalSnapshot } from "./preset-local";
const VERSION = 1 as const;
const SCOPE = "owned_harness" as const;
const MAX_U64 = (1n << 64n) - 1n;
const effectKeys = ["post", "ao", "ssgi", "skylight", "reflections", "contact_shadows", "fog", "clouds", "water_wetness", "materials", "weather"] as const;
export type RuntimeError = "invalid" | "disconnected" | "peer_mismatch" | "timeout" | "version_mismatch" | "session_mismatch" | "conflict" | "unavailable" | "busy" | "capacity" | "replay" | "uncertain" | "local_invalid" | "local_unavailable" | "local_conflict" | "local_immutable" | "local_capacity" | "local_uncertain" | "local_superseded";
export type RuntimeResult<T> = {kind:"ok";value:T}|{kind:"error";code:RuntimeError}|{kind:"preview"};
export type RuntimeEffect = {id:EffectId;requested:boolean;effective:boolean;availability:"unavailable";applied:false};
export type RuntimeSnapshot = {
  protocolVersion:1;scope:"owned_harness";sessionId:string;runtimeRevision:string;
  statusFrameId:string|null;masterRequested:boolean;applied:false;metricsFrameId:string|null;
  submittedFrames:string;cpuSubmitNs:string|null;configJson:string;effects:RuntimeEffect[];
};
export type RuntimeOperation = "apply_config"|"reset_effect"|"save_preset";
export type RuntimeAck = {
  protocolVersion:1;scope:"owned_harness";sessionId:string;requestId:string;expectedRevision:string;runtimeRevision:string;
  frameId:string;operation:RuntimeOperation;effect:EffectId|null;configJson:string;applied:false;
};
export type LocalTarget = {schemaVersion:1;storeId:string;expectedRevision:number;profileId:string};
export type LocalSaveReceipt = {kind:"receipt";snapshot:LocalSnapshot}|{kind:"failed";code:LocalError};
export type SaveOutcome = {ack:RuntimeAck;local:LocalSaveReceipt};
export type RuntimeTarget = {sessionId:string;expectedRevision:string};
export type RuntimeCurrent = {sessionId:string;runtimeRevision:string;configJson:string};
export type RuntimeDraft = {text:string;origin:RuntimeTarget|null;dirty:boolean};
export type LiveState = {current:RuntimeCurrent|null;snapshot:RuntimeSnapshot|null;draft:RuntimeDraft;lastAck:RuntimeAck|null};
export type LocalEvent = {serial:number;snapshot:LocalSnapshot|null;code:LocalError|null};

function record(value:unknown):value is Record<string,unknown> {return typeof value==="object"&&value!==null&&!Array.isArray(value);}
function exact(value:Record<string,unknown>,fields:readonly string[]):boolean {return Object.keys(value).length===fields.length&&fields.every(f=>Object.hasOwn(value,f));}
function u64(value:unknown,positive=false):value is string {
  if(typeof value!=="string"||!/^(0|[1-9][0-9]{0,19})$/.test(value))return false;
  const n=BigInt(value);return n<=MAX_U64&&(!positive||n>0n);
}
function optionalU64(value:unknown,positive=false):value is string|null {return value===null||u64(value,positive);}
function session(value:unknown):value is string {return typeof value==="string"&&/^[0-9a-f]{32}$/.test(value)&&value!=="0".repeat(32);}
function isEffect(value:unknown):value is EffectId {return EFFECTS.some(e=>e===value);}
function presetRecord(value:unknown):Record<string,unknown>|null {
  if(typeof value!=="string"||utf8Length(value)>MAX_PRESET_BYTES)return null;
  try {const doc:unknown=JSON.parse(value);return record(doc)&&doc.schema_version===2&&typeof doc.preset_name==="string"&&typeof doc.master_enabled==="boolean"&&record(doc.effects)&&effectKeys.every(k=>{const effect=doc.effects;return record(effect)&&record(effect[k])&&typeof effect[k].enabled==="boolean";})?doc:null;}
  catch{return null;}
}
export function isRuntimeConfig(value:unknown):value is string {return presetRecord(value)!==null;}
function envelope(value:Record<string,unknown>):boolean {return value.protocolVersion===VERSION&&value.scope===SCOPE&&session(value.sessionId)&&u64(value.runtimeRevision)&&value.applied===false;}
export function parseRuntimeSnapshot(value:unknown):RuntimeSnapshot|null {
  if(!record(value)||!exact(value,["protocolVersion","scope","sessionId","runtimeRevision","statusFrameId","masterRequested","applied","metricsFrameId","submittedFrames","cpuSubmitNs","configJson","effects"])||!envelope(value)||!optionalU64(value.statusFrameId,true)||typeof value.masterRequested!=="boolean"||!optionalU64(value.metricsFrameId,true)||!u64(value.submittedFrames)||!optionalU64(value.cpuSubmitNs)||!Array.isArray(value.effects)||value.effects.length!==EFFECTS.length)return null;
  const config=presetRecord(value.configJson);if(!config||config.master_enabled!==value.masterRequested||!record(config.effects))return null;
  if(value.submittedFrames==="0"&&(value.metricsFrameId!==null||value.cpuSubmitNs!==null))return null;
  if(value.submittedFrames!=="0"&&(value.metricsFrameId===null||BigInt(value.metricsFrameId)<BigInt(value.submittedFrames)))return null;
  if(value.statusFrameId!==null&&(value.metricsFrameId===null||BigInt(value.statusFrameId)>BigInt(value.metricsFrameId)))return null;
  for(let i=0;i<EFFECTS.length;i++) {
    const row:unknown=value.effects[i], key=effectKeys[i];if(!record(row)||key===undefined||!exact(row,["id","requested","effective","availability","applied"])||row.id!==EFFECTS[i]||row.availability!=="unavailable"||row.applied!==false||typeof row.requested!=="boolean"||typeof row.effective!=="boolean")return null;
    const effect=config.effects[key];if(!record(effect)||row.requested!==effect.enabled||row.effective!==(row.requested&&value.masterRequested))return null;
  }
  return value as RuntimeSnapshot;
}
export function parseRuntimeAck(value:unknown):RuntimeAck|null {
  if(!record(value)||!exact(value,["protocolVersion","scope","sessionId","requestId","expectedRevision","runtimeRevision","frameId","operation","effect","configJson","applied"])||!envelope(value)||!u64(value.requestId,true)||!u64(value.expectedRevision)||!u64(value.runtimeRevision)||!u64(value.frameId,true)||!isRuntimeConfig(value.configJson))return null;
  if(value.operation!=="apply_config"&&value.operation!=="reset_effect"&&value.operation!=="save_preset")return null;
  if(value.operation==="reset_effect"?!isEffect(value.effect):value.effect!==null)return null;
  const delta=value.operation==="save_preset"?0n:1n;
  if(BigInt(value.runtimeRevision)!==BigInt(value.expectedRevision)+delta)return null;
  return value as RuntimeAck;
}
function localCode(value:unknown):value is LocalError {
  switch(value){case "invalid":case "unavailable":case "conflict":case "capacity":case "immutable_builtin":case "uncertain":case "superseded":return true;default:return false;}
}
export function parseSaveOutcome(value:unknown):SaveOutcome|null {
  if(!record(value)||!exact(value,["ack","local"])||!record(value.local))return null;
  const ack=parseRuntimeAck(value.ack);if(!ack||ack.operation!=="save_preset")return null;
  if(value.local.kind==="failed"&&exact(value.local,["kind","code"])&&localCode(value.local.code))return {ack,local:{kind:"failed",code:value.local.code}};
  if(value.local.kind==="receipt"&&exact(value.local,["kind","snapshot"])) {
    const snapshot=parseLocalSnapshot(value.local.snapshot);
    if(snapshot&&(snapshot.persistence==="saved"||snapshot.persistence==="unchanged"))return {ack,local:{kind:"receipt",snapshot}};
  }
  return null;
}
export function localTarget(snapshot:LocalSnapshot|null):LocalTarget|null {
  if(!snapshot||snapshot.mode!=="catalog"||snapshot.activeProfile===null||snapshot.revision<1)return null;
  const active=snapshot.profiles.find(row=>row.id===snapshot.activeProfile);
  return active&&!active.builtin&&active.schemaVersion===2?{schemaVersion:1,storeId:snapshot.storeId,expectedRevision:snapshot.revision,profileId:active.id}:null;
}
export function runtimeTarget(current:RuntimeCurrent|null):RuntimeTarget|null {return current?{sessionId:current.sessionId,expectedRevision:current.runtimeRevision}:null;}
export function matchesAck(ack:RuntimeAck,target:RuntimeTarget,operation:RuntimeOperation,effect:EffectId|null=null):boolean {
  return ack.sessionId===target.sessionId&&ack.expectedRevision===target.expectedRevision&&ack.operation===operation&&ack.effect===effect;
}
/** Local label remains local; all other captured runtime intent must match persisted bytes. */
export function matchesLocalReceipt(outcome:SaveOutcome,target:LocalTarget):boolean {
  if(outcome.local.kind!=="receipt")return false;
  const s=outcome.local.snapshot, active=localTarget(s);
  if(!active||active.storeId!==target.storeId||active.profileId!==target.profileId||s.revision!==target.expectedRevision+(s.persistence==="saved"?1:0))return false;
  const captured=presetRecord(outcome.ack.configJson),saved=presetRecord(s.currentJson);
  const intent=(doc:Record<string,unknown>)=>JSON.stringify(Object.entries(doc).filter(([key])=>key!=="preset_name"));
  return captured!==null&&saved!==null&&intent(captured)===intent(saved);
}
export function blankLiveState():LiveState {return {current:null,snapshot:null,draft:{text:"",origin:null,dirty:false},lastAck:null};}
function currentOf(snapshot:RuntimeSnapshot|RuntimeAck):RuntimeCurrent {return {sessionId:snapshot.sessionId,runtimeRevision:snapshot.runtimeRevision,configJson:snapshot.configJson};}
export function loadDraft(current:RuntimeCurrent,text=current.configJson,dirty=false):RuntimeDraft {return {text,origin:runtimeTarget(current),dirty};}
export function acceptSnapshot(state:LiveState,snapshot:RuntimeSnapshot):LiveState {
  const current=currentOf(snapshot);
  return {current,snapshot,lastAck:state.lastAck?.sessionId===current.sessionId?state.lastAck:null,draft:state.draft.dirty?state.draft:loadDraft(current)};
}
export function acceptAck(state:LiveState,ack:RuntimeAck):LiveState {
  const current=currentOf(ack);
  return {current,snapshot:null,lastAck:ack,draft:state.draft.dirty&&ack.operation!=="apply_config"?state.draft:loadDraft(current)};
}
export function disconnectState(state:LiveState):LiveState {return {...state,current:null,snapshot:null,lastAck:null};}
export function canApplyDraft(state:LiveState):boolean {
  const t=runtimeTarget(state.current),origin=state.draft.origin;
  return t!==null&&origin!==null&&t.sessionId===origin.sessionId&&t.expectedRevision===origin.expectedRevision&&isRuntimeConfig(state.draft.text);
}
export type LiveAction = "connect"|"refresh"|RuntimeOperation;
export type Ticket = {id:number;generation:number;kind:LiveAction};
/** The actual panel uses this gate: disconnect invalidates late replies, but never
 * starts a second request while the first operation could still be pending. */
export class LiveRequests {
  private generation=0;private next=0;private active:Ticket|null=null;
  start(kind:LiveAction):Ticket|null {if(this.active)return null;return this.active={id:++this.next,generation:this.generation,kind};}
  current(ticket:Ticket):boolean {return this.active===ticket&&ticket.generation===this.generation;}
  invalidate():void {this.generation+=1;}
  pending():LiveAction|null {return this.active?.kind??null;}
  finish(ticket:Ticket):boolean {if(this.active!==ticket)return false;this.active=null;return true;}
}
/** One actual native invocation per UI operation, independent of the UI deadline.
 * `settle` resolves only when the underlying invoke resolves/rejects. A timed-out
 * response is never adopted, but request tickets and local leases stay held. */
export class InvocationTracker {
  private settled:Promise<void>|null=null;
  run<T>(read:()=>Promise<T>):Promise<T> {
    if(this.settled!==null)return Promise.reject(new Error("duplicate invocation"));
    const actual=Promise.resolve().then(read);
    this.settled=actual.then(()=>undefined,()=>undefined);
    return actual;
  }
  settle():Promise<void> {return this.settled??Promise.resolve();}
}
/** Synchronous same-window local-operation lease, independent from authoritative native CAS. */
export class LocalLease {private held=false;acquire():boolean {if(this.held)return false;this.held=true;return true;}release():void {this.held=false;}}
export function localErrorFromRuntime(code:RuntimeError):LocalError|null {
  switch(code){case "local_invalid":return "invalid";case "local_unavailable":return "unavailable";case "local_conflict":return "conflict";case "local_immutable":return "immutable_builtin";case "local_capacity":return "capacity";case "local_uncertain":return "uncertain";case "local_superseded":return "superseded";default:return null;}
}
function runtimeCode(value:unknown,mutation:boolean):RuntimeError {
  switch(value){case "invalid":case "disconnected":case "peer_mismatch":case "version_mismatch":case "session_mismatch":case "conflict":case "unavailable":case "busy":case "capacity":case "replay":case "uncertain":case "local_invalid":case "local_unavailable":case "local_conflict":case "local_immutable":case "local_capacity":case "local_uncertain":case "local_superseded":return value;case "timeout":return "timeout";default:return mutation?"uncertain":"unavailable";}
}
export async function callRuntime<T>(native:boolean,read:()=>Promise<unknown>,parse:(value:unknown)=>T|null,mutation:boolean,timeoutMs=16000):Promise<RuntimeResult<T>> {
  if(!native)return {kind:"preview"};
  let timeout:ReturnType<typeof setTimeout>|undefined;
  const deadline=Symbol("native request deadline");
  try {
    const value=await Promise.race([read(),new Promise<never>((_,reject)=>{timeout=setTimeout(()=>reject(deadline),timeoutMs);})]);
    const parsed=parse(value);return parsed?{kind:"ok",value:parsed}:{kind:"error",code:mutation?"uncertain":"unavailable"};
  }catch(error){return {kind:"error",code:error===deadline?(mutation?"uncertain":"timeout"):runtimeCode(error,mutation)};}
  finally{clearTimeout(timeout);}
}

/** Actual closed frontend bridge used by RuntimePanel. No method is selected by raw JSON. */
export type NativeInvoke=(command:string,args?:Record<string,unknown>)=>Promise<unknown>;
export const readRuntime = (native:boolean,invoke:NativeInvoke,epoch?:string)=>callRuntime(native,()=>epoch?invoke("runtime_lab_refresh",{sessionId:epoch}):invoke("runtime_lab_connect"),parseRuntimeSnapshot,false,26000);
export const sendRuntimeApply = (native:boolean,invoke:NativeInvoke,target:RuntimeTarget,json:string)=>callRuntime(native,()=>invoke("runtime_lab_apply",{request:{target,json}}),parseRuntimeAck,true);
export const sendRuntimeReset = (native:boolean,invoke:NativeInvoke,target:RuntimeTarget,effect:EffectId)=>callRuntime(native,()=>invoke("runtime_lab_reset",{request:{target,effect}}),parseRuntimeAck,true);
export const sendRuntimeSave = (native:boolean,invoke:NativeInvoke,target:RuntimeTarget,local:LocalTarget)=>callRuntime(native,()=>invoke("runtime_lab_save",{request:{target,local}}),parseSaveOutcome,true);

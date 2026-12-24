import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Language } from "./copy";
import { EFFECTS, MAX_PRESET_BYTES, type EffectId, type ErrorCode as LocalError, type LocalSnapshot } from "./preset-local";
import { acceptAck, acceptSnapshot, blankLiveState, canApplyDraft, disconnectState, isRuntimeConfig, InvocationTracker, LiveRequests, loadDraft, localErrorFromRuntime, localTarget, matchesAck, matchesLocalReceipt, readRuntime, runtimeTarget, sendRuntimeApply, sendRuntimeReset, sendRuntimeSave, type NativeInvoke, type RuntimeError, type RuntimeOperation } from "./runtime-live";

const messages = {
  ru: {
    title:"Нативный стенд GGE", hint:"Только явно запущенный собственный стенд D3D11. Это не GTA V, не подключение к игре и не включение игровых эффектов.",
    nativeOnly:"Веб-предпросмотр не подключается к стенду.", connect:"Подключиться к стенду", refresh:"Прочитать состояние стенда", disconnect:"Отключиться от стенда", disconnected:"Нет соединения со стендом.",
    settling:"Нативный запрос ещё завершается. Новые действия заблокированы; при зависании перезапустите менеджер.", checking:"Проверяем локальный стенд…", pending:"Запрос отправлен. Ожидаем подтверждение границы кадра…", connected:"Состояние стенда прочитано.", disconnectedPending:"Соединение забыто; прежний запрос мог завершиться. Не повторяйте действие, сначала сверяйте состояние.",
    acknowledged:"Запрос конфигурации подтверждён стендом; игровые эффекты не применены.", capturedSaved:"Снимок конфигурации подтверждён стендом и сохранён как отдельная локальная ревизия.", capturedUnchanged:"Снимок подтверждён; сохранённый локальный профиль уже совпадает.", capturedFailed:"Снимок стенда подтверждён, локальное сохранение не подтверждено.",
    session:"Сессия стенда", revision:"Ревизия runtime", frame:"Кадр ACK", request:"ID запроса", ack:"Последнее подтверждение", expected:"Ожидалась ревизия", config:"JSON намерения runtime (v2)", draft:"Черновик", stale:"Черновик относится к другой сессии или ревизии. Он сохранён для копирования; явно загрузите актуальный JSON для нового запроса.",
    useRuntime:"Загрузить текущий JSON runtime", useLocal:"Загрузить сохранённый локальный пресет v2", apply:"Отправить намерение", reset:"Сбросить эффект на стенде", effect:"Эффект", save:"Сохранить снимок стенда в выбранный локальный пресет", saveHint:"Для сохранения выберите существующий пользовательский профиль v2 в локальном каталоге выше. Сохраняется подтверждённый снимок runtime, а не черновик.", localTarget:"Локальная цель", localRevision:"Локальная ревизия", noTarget:"Нет выбранного пользовательского профиля v2.",
    master:"Master (запрошено)", requested:"Запрошено", effective:"После master", effectUnavailable:"Недоступно: нет подтверждённого эффекта", yes:"Да", no:"Нет", applied:"Игровые эффекты применены", capabilities:"Запросы и доступность", metrics:"Наблюдения собственного стенда", submitted:"Отправлено кадров", cpu:"CPU submit, нс", gpu:"GPU-эффекты / FPS / VRAM", unknown:"Недоступно", refreshMetrics:"Новые метрики и доступность требуют повторной явной проверки стенда.",
    apply_config:"Намерение", reset_effect:"Сброс эффекта", save_preset:"Снимок для сохранения", localError:"Локальная операция", invalid:"Некорректный запрос или пресет.", peer_mismatch:"Локальный процесс не прошёл проверку.", timeout:"Стенд не ответил вовремя. Сверьте состояние.", version_mismatch:"Версия протокола не совпадает. Соединение не принято.", session_mismatch:"Сессия стенда изменилась. Подключитесь явно.", conflict:"Ревизия runtime изменилась. Черновик сохранён; сначала сверяйте состояние.", unavailable:"Нет подтверждённых данных от стенда.", busy:"Стенд или локальная операция заняты.", capacity:"Лимит запросов или ревизий.", replay:"Повторный запрос отклонён. Сначала сверяйте состояние.", uncertain:"Исход запроса не подтверждён. Не повторяйте его; подключитесь и сверяйте состояние.", local_invalid:"Недопустимая локальная цель.", local_unavailable:"Локальное хранилище недоступно.", local_conflict:"Локальная версия или выбранный профиль изменились.", local_immutable:"Встроенный профиль неизменяем.", local_capacity:"Лимит локального хранилища.", local_uncertain:"Исход локального сохранения не подтверждён.", local_superseded:"Локальное сохранение состоялось, но версия уже изменилась.",
  },
  en: {
    title:"GGE native lab", hint:"Only an explicitly started owned D3D11 lab peer. This is not GTA V, a game attachment, or active game effects.",
    nativeOnly:"Web preview does not contact the lab.", connect:"Connect to lab", refresh:"Read lab state", disconnect:"Disconnect from lab", disconnected:"No lab connection.",
    settling:"The native request is still settling. New actions remain locked; restart Manager if it never returns.", checking:"Checking the local lab…", pending:"Request sent. Waiting for frame-boundary acknowledgement…", connected:"Lab state loaded.", disconnectedPending:"Connection forgotten; the prior request may have completed. Do not retry it; reconcile first.",
    acknowledged:"Configuration intent acknowledged by the lab; game effects are not applied.", capturedSaved:"Lab configuration snapshot acknowledged and saved as a separate local revision.", capturedUnchanged:"Snapshot acknowledged; the selected local profile already matches.", capturedFailed:"Lab snapshot acknowledged; local save was not confirmed.",
    session:"Lab session", revision:"Runtime revision", frame:"ACK frame", request:"Request ID", ack:"Last acknowledgement", expected:"Expected revision", config:"Runtime intent JSON (v2)", draft:"Draft", stale:"Draft belongs to another session or revision. It is retained for copying; explicitly load current JSON for a new request.",
    useRuntime:"Load current runtime JSON", useLocal:"Load saved local v2 preset", apply:"Send intent", reset:"Reset effect in lab", effect:"Effect", save:"Save lab snapshot to selected local preset", saveHint:"Select an existing custom v2 profile in the local catalogue above. Save uses the acknowledged runtime snapshot, not the editor draft.", localTarget:"Local destination", localRevision:"Local revision", noTarget:"No existing custom v2 profile selected.",
    master:"Master (requested)", requested:"Requested", effective:"After master", effectUnavailable:"Unavailable: no confirmed effect", yes:"Yes", no:"No", applied:"Game effects applied", capabilities:"Intent and availability", metrics:"Owned-lab observations", submitted:"Frames submitted", cpu:"CPU submit, ns", gpu:"GPU effects / FPS / VRAM", unknown:"Unavailable", refreshMetrics:"New metrics and availability require another explicit lab check.",
    apply_config:"Intent", reset_effect:"Effect reset", save_preset:"Snapshot for save", localError:"Local operation", invalid:"Invalid request or preset.", peer_mismatch:"The local process failed verification.", timeout:"Lab response timed out. Reconcile state.", version_mismatch:"Protocol version mismatch. Connection refused.", session_mismatch:"Lab session changed. Explicitly reconnect.", conflict:"Runtime revision changed. Draft retained; reconcile first.", unavailable:"No verified lab response.", busy:"The lab or local operation is busy.", capacity:"Request or revision limit reached.", replay:"Repeated request rejected. Reconcile first.", uncertain:"Request outcome unconfirmed. Do not retry; connect and compare first.", local_invalid:"Invalid local destination.", local_unavailable:"Local store unavailable.", local_conflict:"Local revision or selected profile changed.", local_immutable:"Built-in profiles are immutable.", local_capacity:"Local store capacity reached.", local_uncertain:"Local save outcome unconfirmed.", local_superseded:"Local save completed but the revision changed again.",
  },
} as const;
type Message = keyof typeof messages.en;
const localMessages:Record<LocalError,Message>={invalid:"local_invalid",unavailable:"local_unavailable",conflict:"local_conflict",capacity:"local_capacity",immutable_builtin:"local_immutable",uncertain:"local_uncertain",superseded:"local_superseded"};

export function RuntimePanel({language,native,localSnapshot,localBusy,acquireLocal,releaseLocal,onLocalResult}:{
  language:Language;native:boolean;localSnapshot:LocalSnapshot|null;localBusy:boolean;
  acquireLocal:()=>boolean;releaseLocal:()=>void;onLocalResult:(snapshot:LocalSnapshot|null,code:LocalError|null)=>void;
}) {
  const c=messages[language];
  const [live,setLive]=useState(blankLiveState);
  const [message,setMessage]=useState<Message>("disconnected");
  const [localFailure,setLocalFailure]=useState<LocalError|null>(null);
  const [busy,setBusy]=useState(false);
  const [effect,setEffect]=useState<EffectId>("G01");
  const requests=useRef(new LiveRequests());
  const destination=localTarget(localSnapshot);
  const destinationRow=localSnapshot?.profiles.find(p=>p.id===destination?.profileId);
  const available=!busy&&native&&live.current!==null;
  const savedLocalJson=localSnapshot?.currentJson;
  const localV2=isRuntimeConfig(savedLocalJson);
  // One visible, accessible name per receipt: UIA and screen readers do not need
  // to combine text from multiple roots or infer authority from a button click.
  const sessionReceipt=live.current?`${c.session}: ${live.current.sessionId} · ${c.revision}: ${live.current.runtimeRevision}`:"";
  const ackReceipt=live.lastAck?`${c.ack}: ${c[live.lastAck.operation]}${live.lastAck.effect?` (${live.lastAck.effect})`:""} · ${c.request}: ${live.lastAck.requestId} · ${c.expected}: ${live.lastAck.expectedRevision} · ${c.revision}: ${live.lastAck.runtimeRevision} · ${c.frame}: ${live.lastAck.frameId} · ${c.applied}: ${c.no}`:"";

  function disconnect() {
    const pending=requests.current.pending();requests.current.invalidate();setLive(disconnectState);
    if(pending==="save_preset")onLocalResult(null,"uncertain");
    setLocalFailure(null);setMessage(pending?"disconnectedPending":"disconnected");
  }
  useEffect(()=>()=>{requests.current.invalidate();},[]);
  useEffect(()=>{
    if(!native){const pending=requests.current.pending();requests.current.invalidate();setLive(disconnectState);if(pending==="save_preset")onLocalResult(null,"uncertain");setMessage(pending?"disconnectedPending":"disconnected");}
  },[native,onLocalResult]);

  async function query(refresh:boolean) {
    if(!native||busy)return;
    const expected=refresh?live.current?.sessionId:undefined;
    if(refresh&&!expected)return;
    const ticket=requests.current.start(refresh?"refresh":"connect");if(!ticket)return;
    setBusy(true);setLocalFailure(null);setMessage("checking");
    const tracked=new InvocationTracker();
    const bridge:NativeInvoke=(command,args)=>tracked.run(()=>invoke<unknown>(command,args));
    try {
      const result=await readRuntime(native,bridge,expected);
      if(!requests.current.current(ticket))return;
      if(result.kind==="ok"&&(!expected||result.value.sessionId===expected)) {setLive(s=>acceptSnapshot(s,result.value));setMessage("connected");}
      else {setLive(disconnectState);setMessage(result.kind==="ok"?"session_mismatch":result.kind==="error"?result.code:"disconnected");}
    }finally{await tracked.settle();if(requests.current.finish(ticket))setBusy(false);}
  }
  function failed(code:RuntimeError,operation:RuntimeOperation) {
    setLive(disconnectState);setMessage(code);
    if(operation==="save_preset")onLocalResult(null,localErrorFromRuntime(code)??"uncertain");
  }
  async function mutate(operation:RuntimeOperation) {
    if(!available)return;
    const target=runtimeTarget(live.current);if(!target)return;
    if(operation==="apply_config"&&!canApplyDraft(live))return;
    const local=operation==="save_preset"?destination:null;
    if(operation==="save_preset"&&(!local||!acquireLocal()))return;
    const ticket=requests.current.start(operation);
    if(!ticket){if(local)releaseLocal();return;}
    setBusy(true);setLocalFailure(null);setMessage("pending");
    const tracked=new InvocationTracker();
    const bridge:NativeInvoke=(command,args)=>tracked.run(()=>invoke<unknown>(command,args));
    try {
      if(operation==="save_preset"&&local) {
        const result=await sendRuntimeSave(native,bridge,target,local);
        if(!requests.current.current(ticket))return;
        if(result.kind!=="ok"){failed(result.kind==="error"?result.code:"uncertain",operation);return;}
        const outcome=result.value;
        if(!matchesAck(outcome.ack,target,operation)){failed("uncertain",operation);return;}
        setLive(s=>acceptAck(s,outcome.ack));
        if(outcome.local.kind==="failed") {onLocalResult(null,outcome.local.code);setLocalFailure(outcome.local.code);setMessage("capturedFailed");}
        else if(matchesLocalReceipt(outcome,local)) {onLocalResult(outcome.local.snapshot,null);setMessage(outcome.local.snapshot.persistence==="saved"?"capturedSaved":"capturedUnchanged");}
        else {onLocalResult(null,"uncertain");setLocalFailure("uncertain");setMessage("capturedFailed");}
        return;
      }
      if(operation==="save_preset")return;
      const result=operation==="apply_config"?await sendRuntimeApply(native,bridge,target,live.draft.text):await sendRuntimeReset(native,bridge,target,effect);
      if(!requests.current.current(ticket))return;
      if(result.kind!=="ok"){failed(result.kind==="error"?result.code:"uncertain",operation);return;}
      if(!matchesAck(result.value,target,operation,operation==="reset_effect"?effect:null)){failed("uncertain",operation);return;}
      setLive(s=>acceptAck(s,result.value));setMessage("acknowledged");
    }finally{await tracked.settle();if(local)releaseLocal();if(requests.current.finish(ticket))setBusy(false);}
  }

  return <section className="preset-panel runtime-panel" aria-labelledby="runtime-lab-title">
    <h2 id="runtime-lab-title">{c.title}</h2><p>{c.hint}</p>
    {!native&&<p className="notice">{c.nativeOnly}</p>}
    <div className="actions">
      <button type="button" disabled={!native||busy||live.current!==null} onClick={()=>{void query(false);}}>{c.connect}</button>
      <button type="button" disabled={!available} onClick={()=>{void query(true);}}>{c.refresh}</button>
      <button type="button" disabled={!native||(!live.current&&!busy)} onClick={disconnect}>{c.disconnect}</button>
    </div>
    <p role="status" aria-label={`${c[message]}${localFailure?` · ${c.localError}: ${c[localMessages[localFailure]]}`:""}`}>{c[message]}{localFailure?` · ${c.localError}: ${c[localMessages[localFailure]]}`:""}</p>
    {busy&&message!=="checking"&&message!=="pending"&&<p className="notice" role="status">{c.settling}</p>}
    {live.current&&<>
      <div className="runtime-receipt" role="group" aria-label={sessionReceipt}>{sessionReceipt}</div>
      {live.lastAck&&<div className="runtime-receipt" role="group" aria-label={ackReceipt}>{ackReceipt}</div>}
      <details><summary>{c.metrics} / {c.capabilities}</summary>
        {live.snapshot?<>
          <dl><div><dt>{c.master}</dt><dd>{live.snapshot.masterRequested?c.yes:c.no}</dd></div><div><dt>{c.submitted}</dt><dd>{live.snapshot.submittedFrames}</dd></div><div><dt>{c.cpu}</dt><dd>{live.snapshot.cpuSubmitNs??c.unknown}</dd></div><div><dt>{c.gpu}</dt><dd>{c.unknown}</dd></div></dl>
          <ul className="preset-gates">{live.snapshot.effects.map(row=><li key={row.id}><b>{row.id}</b> {c.requested}: {row.requested?c.yes:c.no} · {c.effective}: {row.effective?c.yes:c.no} · {c.effectUnavailable} · {c.applied}: {c.no}</li>)}</ul>
        </>:<p>{c.refreshMetrics}</p>}
      </details>
      <label>{c.config}{live.draft.dirty?` · ${c.draft}`:""}<textarea rows={7} maxLength={MAX_PRESET_BYTES} disabled={!available} value={live.draft.text} onChange={event=>setLive(s=>({...s,draft:{...s.draft,text:event.target.value,dirty:true}}))}/></label>
      {live.draft.dirty&&!canApplyDraft(live)&&<p className="notice" role="status">{c.stale}</p>}
      <div className="actions">
        <button type="button" disabled={!available} onClick={()=>setLive(s=>s.current?{...s,draft:loadDraft(s.current)}:s)}>{c.useRuntime}</button>
        <button type="button" disabled={!available||localBusy||!localV2} onClick={()=>{if(isRuntimeConfig(savedLocalJson))setLive(s=>s.current?{...s,draft:loadDraft(s.current,savedLocalJson,true)}:s);}}>{c.useLocal}</button>
        <button type="button" disabled={!available||!canApplyDraft(live)} onClick={()=>{void mutate("apply_config");}}>{c.apply}</button>
      </div>
      <label>{c.effect}<select disabled={!available} value={effect} onChange={event=>{const selected=EFFECTS.find(e=>e===event.target.value);if(selected)setEffect(selected);}}>{EFFECTS.map(e=><option key={e}>{e}</option>)}</select></label>
      <button type="button" disabled={!available} onClick={()=>{void mutate("reset_effect");}}>{c.reset}</button>
      <p>{c.saveHint}</p>
      <p>{destination&&destinationRow?`${c.localTarget}: ${destinationRow.name} · ${destination.profileId.slice(-8)} · ${c.localRevision}: ${destination.expectedRevision}`:c.noTarget}</p>
      <button type="button" disabled={!available||localBusy||!destination} onClick={()=>{void mutate("save_preset");}}>{c.save}</button>
    </>}
    {!live.current&&live.draft.dirty&&<label>{c.draft}<textarea readOnly rows={5} value={live.draft.text}/></label>}
  </section>;
}

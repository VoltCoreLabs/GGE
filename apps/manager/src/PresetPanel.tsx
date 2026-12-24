import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Language } from "./copy";
import { InvocationTracker, type LocalEvent } from "./runtime-live";
import { callLocal, editRequest, EFFECTS, MAX_NAME_BYTES, MAX_PRESET_BYTES, parseLocalSnapshot, parseRecovery, utf8Length, type EffectId, type LocalOperation, type LocalSnapshot, type RecoveryExport, type DraftProvenance, canSaveDraft, savedDraftProvenance } from "./preset-local";

const messages = {
  ru: {
    title: "Локальные пресеты", hint: "Сохранение меняет только локальные настройки. Без подтверждённого движка ничего не применяется.", open: "Открыть / инициализировать", recover: "Читать последнюю валидную копию", nativeOnly: "Требуется нативный менеджер.", busy: "Проверяем хранилище…", settling: "Нативная операция ещё завершается; новые действия заблокированы.", loaded: "Локальная версия прочитана", saved: "Локальная версия сохранена", unchanged: "Изменений нет", noVersion: "Нет локальной версии", legacy: "Старый одиночный пресет: миграция выполняется только по вашему запросу.", migration: "Мигрировать в каталог", profile: "Выбранный профиль", name: "Имя нового / выбранного пресета", create: "Создать", duplicate: "Дублировать", rename: "Переименовать", edit: "JSON для локального сохранения или импорта", useSaved: "Заменить черновик сохранённым JSON", save: "Сохранить выбранный", import: "Импортировать как новый", export: "Сохранённый JSON (экспорт)", original: "Исходный JSON (сравнение)", reset: "Сбросить выбранный", resetEffect: "Сбросить эффект", effect: "Эффект", migrate: "Мигрировать выбранный", rollback: "Версия для восстановления", rollbackAction: "Восстановить отдельной новой версией", raw: "Запрошено", effective: "После master", disposition: "Доступность", off: "Выкл.", unavailable: "Недоступно: нет подтверждённого движка и входов", on: "Да", no: "Нет", recovery: "Последняя валидная локальная копия (только чтение)", noneRecovery: "Нет сохранённой копии", preview: "Предпросмотр не обращается к хранилищу.", invalid: "Неверные данные или недопустимое действие.", unavailableError: "Хранилище недоступно или повреждено. Не перезаписываем данные.", conflict: "Версия изменилась. Черновик сохранён в редакторе; откройте хранилище для сверки.", capacity: "Лимит хранилища. История не удалена.", immutable: "Встроенные профили неизменяемы; создайте копию.", uncertain: "Исход сохранения не подтверждён. Не повторяйте действие; откройте хранилище для сверки.", superseded: "Сохранение состоялось, но версия уже изменилась; откройте хранилище для сверки.", draft: "Несохранённый черновик", draftStale: "Черновик относится к другому профилю или ревизии. Можно скопировать/импортировать его; для сохранения выбранного профиля загрузите сохранённый JSON явно.", builtinLabel: "встроенный", budget: "Числа JSON — запрос, не замеренные FPS/VRAM.", revision: "Ревизия", receipt: "Локальная квитанция", readOnly: "Только чтение", fileVisible: "Файл синхронизирован, публикация видима", fileDirectory: "Файл и каталог синхронизированы",
  },
  en: {
    title: "Local presets", hint: "Saving changes local intent only. Nothing is applied without a confirmed engine.", open: "Open / initialize", recover: "Read last valid copy", nativeOnly: "The native manager is required.", busy: "Checking the store…", settling: "The native operation is still settling; new actions remain locked.", loaded: "Local revision loaded", saved: "Local revision saved", unchanged: "No changes", noVersion: "No local revision", legacy: "Legacy single preset: migration occurs only on your request.", migration: "Migrate to catalogue", profile: "Selected profile", name: "Name for a new / selected preset", create: "Create", duplicate: "Duplicate", rename: "Rename", edit: "JSON for local save or import", useSaved: "Replace draft with saved JSON", save: "Save selected", import: "Import as new", export: "Saved JSON (export)", original: "Original JSON (compare)", reset: "Reset selected", resetEffect: "Reset effect", effect: "Effect", migrate: "Migrate selected", rollback: "Revision to restore", rollbackAction: "Restore as a new separate revision", raw: "Requested", effective: "After master", disposition: "Availability", off: "Off", unavailable: "Unavailable: no confirmed engine or inputs", on: "Yes", no: "No", recovery: "Last valid local copy (read only)", noneRecovery: "No saved copy", preview: "Web preview does not access storage.", invalid: "Invalid data or operation.", unavailableError: "The store is unavailable or damaged. No data are overwritten.", conflict: "The revision changed. Your draft remains in the editor; reopen the store to inspect.", capacity: "Storage limit reached. History has not been deleted.", immutable: "Built-in profiles are immutable; create a copy.", uncertain: "The write outcome is unconfirmed. Do not retry; reopen the store to inspect.", superseded: "The write completed but a later revision exists; reopen the store to inspect.", draft: "Unsaved draft", draftStale: "Draft belongs to another profile or revision. You may copy/import it; explicitly load the saved JSON before saving this selection.", builtinLabel: "built-in", budget: "JSON numbers are requests, not measured FPS or VRAM.", revision: "Revision", receipt: "Local receipt", readOnly: "Read only", fileVisible: "File synced and publication visible", fileDirectory: "File and directory synced",
  },
};

const errorLabel = { invalid: "invalid", unavailable: "unavailableError", conflict: "conflict", capacity: "capacity", immutable_builtin: "immutable", uncertain: "uncertain", superseded: "superseded" } as const;

export function PresetPanel({ language, native, localBusy, acquireLocal, releaseLocal, onSnapshot, runtimeEvent }: {
  language: Language; native: boolean; localBusy:boolean; acquireLocal:()=>boolean; releaseLocal:()=>void;
  onSnapshot:(snapshot:LocalSnapshot|null)=>void; runtimeEvent:LocalEvent|null;
}) {
  const c = messages[language];
  const [snapshot, setSnapshot] = useState<LocalSnapshot | null>(null);
  const [recovery, setRecovery] = useState<RecoveryExport | null>(null);
  const [message, setMessage] = useState<keyof typeof c | null>(null);
  const [draft, setDraft] = useState("");
  const [dirty, setDirty] = useState(false);
  const [origin, setOrigin] = useState<DraftProvenance | null>(null);
  const [name, setName] = useState("");
  const [rollback, setRollback] = useState("");
  const [effect, setEffect] = useState<EffectId>("G01");
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const disabled = !native || busy || localBusy;
  const active = snapshot?.profiles.find(p => p.id === snapshot.activeProfile);
  const editable = !disabled && active !== undefined && !active.builtin;
  const validName = name.length > 0 && utf8Length(name) <= MAX_NAME_BYTES;
  const validDraft = draft.length > 0 && utf8Length(draft) <= MAX_PRESET_BYTES;
  const saveMatches = active !== undefined && canSaveDraft(snapshot, origin, active.id);


  function accept(value: LocalSnapshot, keepDraft: boolean) {
    setSnapshot(value); onSnapshot(value); setRecovery(null); setMessage(value.persistence);
    if (!keepDraft) { setDraft(value.currentJson ?? ""); setDirty(false); setOrigin(savedDraftProvenance(value)); }
  }
  function clearSnapshot() {setSnapshot(null);onSnapshot(null);}
  // The runtime's local receipt is authoritative only for its actual CAS. Preserve
  // any dirty local draft and its old provenance; it cannot be saved into the new revision.
  const receivedEvent=useRef(0);
  useEffect(()=>{
    if(!runtimeEvent||runtimeEvent.serial===receivedEvent.current)return;
    receivedEvent.current=runtimeEvent.serial;
    setRecovery(null);
    if(runtimeEvent.snapshot){
      const value=runtimeEvent.snapshot;setSnapshot(value);onSnapshot(value);setMessage(value.persistence);
      if(!dirty){setDraft(value.currentJson??"");setDirty(false);setOrigin(savedDraftProvenance(value));}
    }else{
      setSnapshot(null);onSnapshot(null);setMessage(errorLabel[runtimeEvent.code??"uncertain"]);
    }
  },[runtimeEvent,dirty,onSnapshot]);
  async function change(operation?: LocalOperation) {
    if (inFlight.current || !native || (operation !== undefined && !snapshot)) return;
    if (operation?.op === "save" && (!canSaveDraft(snapshot, origin, operation.profile) || operation.json !== draft)) { setMessage("draftStale"); return; }
    if(!acquireLocal())return;
    inFlight.current = true; setBusy(true); setMessage(null);
    const tracked=new InvocationTracker();
    try {
      const args = operation !== undefined && snapshot ? { request: editRequest(snapshot, operation) } : undefined;
      const result = await callLocal(native, () => tracked.run(()=>invoke<unknown>(operation ? "preset_local_change" : "preset_local_open", args)), parseLocalSnapshot);
      if (result.kind === "ok") {
        accept(result.value, dirty && operation?.op !== "save");
      } else if (result.kind === "error") {
        setMessage(errorLabel[result.code]);
        if (["conflict", "unavailable", "uncertain", "superseded"].includes(result.code)) clearSnapshot();
      } else { setMessage("preview"); }
    } finally { await tracked.settle(); inFlight.current = false; setBusy(false); releaseLocal(); }
  }
  async function readRecovery(profile: string | null = null) {
    if (inFlight.current || !native) return;
    if(!acquireLocal())return;
    inFlight.current = true; setBusy(true); setMessage(null);
    const tracked=new InvocationTracker();
    try {
      const result = await callLocal(native, () => tracked.run(()=>invoke<unknown>("preset_local_recover", {profile})), parseRecovery);
      if (result.kind === "ok") { clearSnapshot(); setRecovery(result.value); setMessage("readOnly"); }
      else if (result.kind === "error") { clearSnapshot(); setRecovery(null); setMessage(errorLabel[result.code]); }
      else { setMessage("preview"); }
    } finally { await tracked.settle(); inFlight.current = false; setBusy(false); releaseLocal(); }
  }
  const rollbackRevision = /^\d{1,3}$/.test(rollback) ? Number(rollback) : 0;
  return <section className="preset-panel" aria-labelledby="preset-local-title">
    <h2 id="preset-local-title">{c.title}</h2><p>{c.hint}</p>
    {!native && <p className="notice">{c.nativeOnly}</p>}
    <div className="actions"><button type="button" disabled={disabled} onClick={() => { void change(); }}>{c.open}</button><button type="button" disabled={disabled} onClick={() => { void readRecovery(null); }}>{c.recover}</button></div>
    <p role="status">{message ? c[message] : busy || localBusy ? c.busy : c.noVersion}</p>
    {(busy||localBusy)&&message&&<p className="notice" role="status">{c.settling}</p>}
    {snapshot && <>
      <p>{c.revision}: {snapshot.revision} · {c.receipt}: {snapshot.durability === "file_synced_and_visible" ? c.fileVisible : snapshot.durability === "file_and_directory_synced" ? c.fileDirectory : "—"}</p>
      {snapshot.mode === "legacy" && <p className="notice">{c.legacy} <button type="button" disabled={disabled} onClick={() => { void change({ op: "initialize_catalog" }); }}>{c.migration}</button></p>}
      {snapshot.mode === "catalog" && <>
        <label>{c.profile}<select disabled={disabled} value={snapshot.activeProfile ?? ""} onChange={event => { void change({op:"select",profile:event.target.value}); }}>
          {snapshot.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name} · v{profile.schemaVersion} · {profile.builtin ? c.builtinLabel : profile.id.slice(-8)}</option>)}
        </select></label>
        <label>{c.name}<input disabled={disabled} value={name} maxLength={MAX_NAME_BYTES} onChange={event => setName(event.target.value)} /></label>
        <div className="actions">
          <button type="button" disabled={disabled || !validName} onClick={() => { void change({op:"create",name}); }}>{c.create}</button>
          <button type="button" disabled={disabled || !validName || !active} onClick={() => { if (active) void change({op:"duplicate",profile:active.id,name}); }}>{c.duplicate}</button>
          <button type="button" disabled={!editable || !validName} onClick={() => { if (active) void change({op:"rename",profile:active.id,name}); }}>{c.rename}</button>
          <button type="button" disabled={!editable} onClick={() => { if (active) void change({op:"reset",profile:active.id}); }}>{c.reset}</button>
          <button type="button" disabled={!editable || active?.schemaVersion !== 1} onClick={() => { if (active) void change({op:"migrate",profile:active.id}); }}>{c.migrate}</button>
        </div>
        <label>{c.effect}<select value={effect} disabled={!editable || active?.schemaVersion !== 2} onChange={event => { const selected = EFFECTS.find(item => item === event.target.value); if (selected) setEffect(selected); }}>{EFFECTS.map(item => <option key={item}>{item}</option>)}</select></label>
        <button type="button" disabled={!editable || active?.schemaVersion !== 2} onClick={() => { if (active) void change({op:"reset_effect",profile:active.id,effect}); }}>{c.resetEffect}</button>
      </>}
      <label>{c.rollback}<input type="number" min="1" max={snapshot.revision - 1} value={rollback} disabled={disabled || snapshot.revision < 2} onChange={event => setRollback(event.target.value)} /></label>
      <button type="button" disabled={disabled || rollbackRevision < 1 || rollbackRevision >= snapshot.revision} onClick={() => { void change({op:"rollback",revision:rollbackRevision}); }}>{c.rollbackAction}</button>
      <details><summary>{c.export} / {c.original}</summary>
        <label>{c.export}<textarea readOnly value={snapshot.currentJson ?? ""} rows={4} /></label>
        <label>{c.original}<textarea readOnly value={snapshot.originalJson ?? ""} rows={4} /></label>
        <button type="button" disabled={disabled || snapshot.currentJson === null} onClick={() => { setDraft(snapshot.currentJson ?? ""); setDirty(false); setOrigin(savedDraftProvenance(snapshot)); }}>{c.useSaved}</button>
      </details>
      <label>{c.edit}{dirty ? ` · ${c.draft}` : ""}<textarea rows={7} maxLength={MAX_PRESET_BYTES} disabled={disabled || snapshot.mode !== "catalog"} value={draft} onChange={event => { setDraft(event.target.value); setDirty(true); }} /></label>
      {dirty && !saveMatches && <p className="notice" role="status">{c.draftStale}</p>}
      <p>{c.budget}</p>
      <div className="actions">
        <button type="button" disabled={!editable || !validDraft || !saveMatches} onClick={() => { if (active) void change({op:"save",profile:active.id,json:draft}); }}>{c.save}</button>
        <button type="button" disabled={disabled || snapshot.mode !== "catalog" || !validDraft} onClick={() => { void change({op:"import",json:draft}); }}>{c.import}</button>
      </div>
      {snapshot.gates.length > 0 && <details><summary>{c.disposition}</summary><ul className="preset-gates">{snapshot.gates.map(gate => <li key={gate.id}><b>{gate.id}</b> {c.raw}: {gate.requested ? c.on : c.no} · {c.effective}: {gate.effective ? c.on : c.no} · {gate.disposition === "off" ? c.off : c.unavailable}</li>)}</ul></details>}
    </>}
    {dirty && !snapshot && <label>{c.draft}<textarea readOnly value={draft} rows={5} /></label>}
    {recovery && <section><h3>{c.recovery} · {c.revision} {recovery.revision}</h3>
      {recovery.profiles.length > 0 && <label>{c.profile}<select disabled={disabled} value={recovery.selectedProfile ?? ""} onChange={event => { void readRecovery(event.target.value); }}>{recovery.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name} · v{profile.schemaVersion} · {profile.builtin ? c.builtinLabel : profile.id.slice(-8)}</option>)}</select></label>}
      {recovery.currentJson === null ? <p>{c.noneRecovery}</p> : <><label>{c.export}<textarea readOnly rows={6} value={recovery.currentJson} /></label><label>{c.original}<textarea readOnly rows={4} value={recovery.originalJson ?? ""} /></label></>}
    </section>}
  </section>;
}

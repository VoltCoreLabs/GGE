import { useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { copy, type Language } from "./copy";
import { readReport, type Report } from "./status";
import "./manager.css";
import { PresetPanel } from "./PresetPanel";
import { RuntimePanel } from "./RuntimePanel";
import { LocalLease, type LocalEvent } from "./runtime-live";
import type { LocalSnapshot, ErrorCode as LocalError } from "./preset-local";

function App() {
  const [language, setLanguage] = useState<Language>("ru");
  const [report, setReport] = useState<Report>({ kind: "checking" });
  const sequence = useRef(0);
  const lease=useRef(new LocalLease());
  const [localBusy,setLocalBusy]=useState(false);
  const [localSnapshot,setLocalSnapshot]=useState<LocalSnapshot|null>(null);
  const [runtimeEvent,setRuntimeEvent]=useState<LocalEvent|null>(null);
  const acquireLocal=useCallback(()=>{if(!lease.current.acquire())return false;setLocalBusy(true);return true;},[]);
  const releaseLocal=useCallback(()=>{lease.current.release();setLocalBusy(false);},[]);
  const onLocalResult=useCallback((snapshot:LocalSnapshot|null,code:LocalError|null)=>{
    setLocalSnapshot(snapshot);setRuntimeEvent(previous=>({serial:(previous?.serial??0)+1,snapshot,code}));
  },[]);
  const c = copy[language];
  const refresh = useCallback(async () => {
    const id = ++sequence.current;
    setReport({ kind: "checking" });
    const result = await readReport(isTauri(), () => invoke<unknown>("manager_status"));
    if (sequence.current === id) setReport(result);
  }, []);
  useEffect(() => { void refresh(); return () => { sequence.current += 1; }; }, [refresh]);
  useEffect(() => { document.documentElement.lang = language; document.title = "GGE · " + c.brand; }, [language, c]);
  const badge = { checking: c.checking, native: c.offline, preview: c.preview, error: c.error }[report.kind];
  return <div className="shell">
    <a className="skip" href="#content">{c.skip}</a>
    <aside className="rail">
      <div className="brand"><svg aria-hidden="true" viewBox="0 0 42 42"><path d="M5 8h32l-7 12H13zM34 22l-5 12H14l6-12zM3 11l9 23 6-12-5-7z"/></svg>GGE</div>
      <p className="subtitle">{c.brand}</p>
      <nav aria-label={c.nav}><a href="#content" aria-current="page">{c.home}</a><a href="#check-details">{c.details}</a></nav>
      <div className="edition"><span>{c.target}</span><b>GTA V Legacy</b><span>Windows x64 / Direct3D 11</span></div>
    </aside>
    <main id="content" tabIndex={-1}>
      <header><span>{c.location}</span><button type="button" className="language" lang={language === "ru" ? "en" : "ru"} aria-label={c.switchLanguage} onClick={() => setLanguage(language === "ru" ? "en" : "ru")}>{c.otherLanguage}</button></header>
      <div className="heading"><h1>{c.heading}</h1><p className="state" role="status"><i aria-hidden="true"/>{badge}</p></div>
      <section className="field" aria-labelledby="selected-copy"><div className="field-guide" aria-hidden="true"><i/><i/><i/></div>
        <p>{c.role}</p><h2 id="selected-copy">{c.title}</h2><p>{c.intro}</p>
      </section>
      {report.kind === "preview" && <p className="notice">{c.previewHelp}</p>}
      {report.kind === "error" && <p className="notice" role="alert">{c.errorHelp}</p>}
      <dl>
        <div><dt>{c.compat}</dt><dd>{c.unknown}</dd></div>
        <div><dt>{c.monitor}</dt><dd>{c.noMetrics}</dd></div>
        <div><dt>{c.manager}</dt><dd>{report.kind === "native" ? report.status.managerVersion : c.noVersion}</dd></div>
      </dl>
      <div className="actions"><button type="button" disabled>{c.installing}</button><button type="button" disabled={report.kind === "checking" || report.kind === "preview"} onClick={() => { void refresh(); }}>{report.kind === "checking" ? c.checkingButton : c.refresh}</button></div>
      <PresetPanel language={language} native={report.kind === "native"} localBusy={localBusy} acquireLocal={acquireLocal} releaseLocal={releaseLocal} onSnapshot={setLocalSnapshot} runtimeEvent={runtimeEvent}/>
      <RuntimePanel language={language} native={report.kind === "native"} localBusy={localBusy} localSnapshot={localSnapshot} acquireLocal={acquireLocal} releaseLocal={releaseLocal} onLocalResult={onLocalResult}/>
      <details id="check-details"><summary>{c.help}</summary><p>{c.explain}</p></details>
    </main>
  </div>;
}
const root = document.getElementById("root");
if (!root) throw new Error("Missing manager root");
createRoot(root).render(<App/>);

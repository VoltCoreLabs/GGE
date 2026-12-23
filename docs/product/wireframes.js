"use strict";
const en = {
  scenario:"Response scenario (study)", simOffline:"Disconnected", simPending:"Waiting for a response", simConflict:"Revision mismatch", simApplied:"Matching ACK received", proof:"Interface study", manager:"Manager", overlay:"In-game menu", brandSub:"Graphics manager",
  home:"Home", presets:"Presets", workspace:"Local game installation", managerHome:"Home",
  offline:"Disconnected", target:"Story mode", choose:"No game copy selected",
  chooseHelp:"Installation is unavailable until the build and files have been checked. This study does not read your disk.",
  compat:"Compatibility", notChecked:"Not checked", monitor:"Performance", noSession:"No session data",
  install:"Install", localPreset:"Local selection", presetHelp:"The selection lasts only until you close this page. Without an engine response it has not been applied.",
  look:"Image style", quality:"Quality profile", selection:"Selected in this study", runtime:"Engine state",
  unconfirmed:"Unconfirmed", apply:"Apply in game", noSnapshot:"No engine snapshot", quick:"Quick settings",
  overlayHelp:"No confirmed data are available. No effect is reported as enabled.", master:"Master switch",
  unavailable:"Unavailable", currentPreset:"Active preset", unknown:"Unknown", frameTime:"Frame time",
  notMeasured:"Not measured", why:"Why are controls unavailable?",
  reason:"Controls require a valid capability snapshot and the current session. A saved preset cannot provide either.",
  previewOnly:"Native menu prototype", back:"Back to manager"
};
const byId = id => document.getElementById(id);
const words = [...document.querySelectorAll("[data-i]")];
const ru = Object.fromEntries(words.map(el => [el.dataset.i, el.textContent]));
let language = "ru";
let panel = "home";
function localize() {
  const dict = language === "ru" ? ru : en;
  for (const el of words) el.textContent = dict[el.dataset.i];
  document.documentElement.lang = language;
  const control = byId("language");
  control.textContent = language === "ru" ? "English" : "Русский";
  control.lang = language === "ru" ? "en" : "ru";
  control.setAttribute("aria-label",language === "ru" ? "Switch to English" : "Переключить на русский");
  for (const el of document.querySelectorAll("[data-navlabel]"))
    el.setAttribute("aria-label",el.dataset.navlabel === "views" ? (language === "ru" ? "Макеты" : "Wireframes") : (language === "ru" ? "Разделы макета" : "Study sections"));
  scenarioText();
  byId("manager-title").textContent = dict[panel === "home" ? "managerHome" : "presets"];
}
function view() {
  const page = location.hash === "#overlay" ? "overlay" : "manager";
  for (const id of ["manager","overlay"]) {
    byId(id).hidden = id !== page;
    const link = byId("link-" + id);
    if (id === page) link.setAttribute("aria-current","page");
    else link.removeAttribute("aria-current");
  }
}
function selectPanel(value) {
  panel = value;
  for (const btn of document.querySelectorAll("[data-panel]")) {
    const current = btn.dataset.panel === panel;
    btn.classList.toggle("selected",current);
    btn.setAttribute("aria-pressed",String(current));
    byId(btn.dataset.panel + "-panel").hidden = !current;
  }
  localize();
}
byId("language").addEventListener("click",() => { language = language === "ru" ? "en" : "ru"; localize(); });
for (const el of document.querySelectorAll("[data-panel]")) el.addEventListener("click",() => selectPanel(el.dataset.panel));
for (const el of [byId("look"),byId("quality")]) el.addEventListener("change",() => {
  byId("scenario").value = "offline"; scenarioText();
  byId("draft").textContent = byId("look").value + " / " + byId("quality").value;
});
window.addEventListener("hashchange",view);
view();

function scenarioText() {
  const text = {
    offline: ["Ничего не отправлено. Локальный выбор не применён.", "Nothing was sent. The local selection has not been applied."],
    pending: ["В этом сценарии запрос отправлен. Подтверждения ещё нет.", "In this scenario the request was sent. It has not been confirmed."],
    conflict: ["Конфликт версий: изменения не применены. Перед повтором перечитайте настройки движка.", "Revision conflict: nothing was applied. Read the engine settings before retrying."],
    applied: ["В этом примере совпали сессия, запрос и ревизия. Движок подтвердил применение. Реального подключения нет.", "In this example session, request and revision match. The engine acknowledged the change. There is no live connection."]
  };
  byId("receipt").textContent = text[byId("scenario").value][language === "ru" ? 0 : 1];
}
byId("scenario").addEventListener("change",scenarioText);
scenarioText();
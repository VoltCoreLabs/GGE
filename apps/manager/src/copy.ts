const ru = {
  skip: "К основному содержимому", brand: "Менеджер графики", nav: "Разделы", home: "Главная",
  details: "Подробности проверки", target: "Целевая версия", role: "Сюжетный режим",
  heading: "Локальная копия игры", offline: "Движок не подключён", preview: "Веб-предпросмотр",
  checking: "Читаем статус менеджера…", error: "Нет ответа от менеджера",
  title: "Копия игры не выбрана", intro: "Менеджер ещё не проверял файлы и версию игры. Установка недоступна.",
  runtime: "Связь с движком", noRuntime: "Нет подключения", compat: "Совместимость", unknown: "Не проверена",
  monitor: "Производительность", noMetrics: "Нет данных сессии", manager: "Версия менеджера", noVersion: "Не получена",
  refresh: "Обновить статус", checkingButton: "Проверяем…", installing: "Установить",
  help: "Что проверяет менеджер?", explain: "Локальный статус менеджера не означает подключение к игре. Менеджер не меняет файлы игры. Отдельно можно явно подключиться к собственному стенду; это не подтверждает FPS или активные игровые эффекты.",
  previewHelp: "Вы открыли веб-предпросмотр. Нативный менеджер и данные игры здесь недоступны.",
  errorHelp: "Не удалось получить ответ от локального менеджера. Обновите статус или перезапустите приложение.",
  current: "Состояние", switchLanguage: "Switch to English", otherLanguage: "English", location: "Рабочая область",
};
type Copy = { [K in keyof typeof ru]: string };
const en: Copy = {
  skip: "Skip to main content", brand: "Graphics manager", nav: "Navigation", home: "Home",
  details: "Check details", target: "Target edition", role: "Story mode",
  heading: "Local game installation", offline: "Engine disconnected", preview: "Web preview",
  checking: "Reading manager status…", error: "Manager did not respond",
  title: "No game copy selected", intro: "The manager has not checked the game build or files. Installation is unavailable.",
  runtime: "Engine connection", noRuntime: "Not connected", compat: "Compatibility", unknown: "Not checked",
  monitor: "Performance", noMetrics: "No session data", manager: "Manager version", noVersion: "Not available",
  refresh: "Refresh status", checkingButton: "Checking…", installing: "Install",
  help: "What does the manager check?", explain: "Local Manager status does not mean a game connection. The Manager does not change game files. A separate owned lab connection can be requested explicitly; this does not establish game FPS or active game effects.",
  previewHelp: "You opened the web preview. The native manager and game data are not available here.",
  errorHelp: "The local manager did not return a valid response. Refresh the status or restart the app.",
  current: "Status", switchLanguage: "Переключить на русский", otherLanguage: "Русский", location: "Workspace",
};
export const copy = { ru, en };
export type Language = keyof typeof copy;

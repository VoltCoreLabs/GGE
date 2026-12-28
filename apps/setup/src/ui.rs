//! Native GPUI Setup. Background blocking work owns its native handles; the UI
//! offers only explicit typed actions and never treats request initiation as success.
use crate::backend::{
    Action, Error, RecoveryBinding, RecoveryKind, RecoveryReview, Session, StartupStage, Status,
    Token, UpdateReadiness,
};
mod maintenance;
mod update_readiness;
use gpui::{
    A11ySubtreeBuilder, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
};
use gpui::{
    AccessibleAction, App, Bounds, Context, FocusHandle, KeyBinding, Role, SharedString, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use maintenance::{Failure, MaintenanceGuidance};
use std::io::Write as _;
struct Semantic<E> {
    element: E,
    disabled: bool,
}
impl<E: Element> Element for Semantic<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.element.source_location()
    }
    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.element.a11y_role()
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.element.write_a11y_info(node);
        if self.disabled {
            node.set_disabled()
        }
    }
    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder)
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector, bounds, state, window, cx)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, state, prepaint, window, cx)
    }
}
actions!(setup, [TabNext, TabPrevious]);
#[derive(Clone, Copy)]
enum Notice {
    Action(Action),
    RecoveryFinalized,
    RecoveryResumed,
    RecoveryBackupsFinalized,
    RecoveryCanceled,
    Launched,
    ManagerRevealRequested,
}
/// A confirmation binds the exact observed ownership/revision token and
/// selected action. It never implicitly retargets the current status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pending<T> {
    action: Action,
    token: T,
}
impl<T: Eq> Pending<T> {
    fn matches(&self, token: &T, allowed: bool) -> bool {
        allowed && &self.token == token
    }
}
/// All rendered mouse, key and accessibility callbacks share this binding.
/// Generation also prevents replay after cancel/re-request of identical action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ViewBinding<T, R> {
    generation: u64,
    token: Option<T>,
    confirmation: Option<Pending<T>>,
    recovery: Option<R>,
    busy: bool,
    english: bool,
}
impl<T: Eq, R: Eq> ViewBinding<T, R> {
    fn matches(&self, current: &Self) -> bool {
        self == current
    }
}
struct Setup {
    session: Option<Session>,
    status: Option<Status>,
    error: Option<Failure>,
    notice: Option<Notice>,
    confirmation: Option<Pending<Token>>,
    recovery: Option<RecoveryReview>,
    generation: u64,
    stale_action: bool,
    english: bool,
    busy: bool,
    uninstall_requested: bool,
    focus: FocusHandle,
}
impl Setup {
    fn new(window: &mut Window, cx: &mut Context<Self>, uninstall_requested: bool) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            session: None,
            status: None,
            error: None,
            notice: None,
            confirmation: None,
            recovery: None,
            generation: 0,
            stale_action: false,
            english: false,
            busy: false,
            uninstall_requested,
            focus,
        };
        this.refresh(cx);
        this
    }
    fn text(&self, ru: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { ru }
    }
    fn binding(&self) -> ViewBinding<Token, RecoveryBinding> {
        ViewBinding {
            generation: self.generation,
            token: self.status.as_ref().map(|status| status.token),
            confirmation: self.confirmation,
            recovery: self.recovery.as_ref().map(RecoveryReview::binding),
            busy: self.busy,
            english: self.english,
        }
    }
    fn advance_generation(&mut self) {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("Setup UI generation exhausted");
    }
    fn invoke_bound(
        &mut self,
        rendered: &ViewBinding<Token, RecoveryBinding>,
        action: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        if !rendered.matches(&self.binding()) {
            self.stale_action = true;
            cx.notify();
            return;
        }
        // Invalidate all old callbacks before performing this action. Even a
        // repeated old Confirm with the same label/token must not approve
        // another confirmation generated after a Cancel.
        self.advance_generation();
        self.stale_action = false;
        action(self, cx);
        cx.notify();
    }
    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        action: fn(&mut Self, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let binding = self.binding();
        let element = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label)
            .px_4()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x355456))
            .bg(rgb(if enabled { 0x244449 } else { 0x263035 }))
            .text_color(rgb(if enabled { 0xd4f3ea } else { 0x849396 }))
            .when(enabled, |el| {
                el.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x35646a)))
                    .focus(|s| s.border_color(rgb(0x81d8bd)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke_bound(&binding, action, cx);
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if !event.is_held
                                && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            {
                                this.invoke_bound(&binding, action, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.invoke_bound(&binding, action, cx);
                        });
                    })
            })
            .child(label);
        Semantic {
            element,
            disabled: !enabled,
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        self.confirmation = None;
        self.recovery = None;
        let work = cx.background_executor().spawn(async move {
            match Session::startup() {
                Ok((session, status)) => {
                    let _ = writeln!(
                        std::io::stderr().lock(),
                        "GGE_STARTUP role=setup stage=inspect result=ok code={}",
                        status.startup_code()
                    );
                    Ok((session, status))
                }
                Err(failure) => {
                    let _ = writeln!(
                        std::io::stderr().lock(),
                        "GGE_STARTUP role=setup stage={} result=error code={}",
                        failure.stage().code(),
                        failure.code()
                    );
                    Err(failure)
                }
            }
        });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok((session, status)) => {
                        this.session = Some(session);
                        if this.uninstall_requested && status.can_uninstall {
                            this.confirmation = Some(Pending {
                                action: Action::Uninstall,
                                token: status.token,
                            });
                        }
                        this.uninstall_requested = false;
                        this.status = Some(status);
                        this.error = None;
                    }
                    Err(error) => {
                        this.session = None;
                        this.status = None;
                        this.error = Some(Failure::Inspection(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn request(&mut self, action: Action) {
        if !self.busy
            && self.confirmation.is_none()
            && self.recovery.is_none()
            && let Some(status) = self.status.as_ref()
            && status.allows(action)
        {
            self.confirmation = Some(Pending {
                action,
                token: status.token,
            });
            self.notice = None;
        }
    }
    fn install(&mut self, _: &mut Context<Self>) {
        self.request(Action::Install)
    }
    fn repair(&mut self, _: &mut Context<Self>) {
        self.request(Action::Repair)
    }
    fn update(&mut self, _: &mut Context<Self>) {
        self.request(Action::Update)
    }
    fn uninstall(&mut self, _: &mut Context<Self>) {
        self.request(Action::Uninstall)
    }
    fn cancel(&mut self, _: &mut Context<Self>) {
        if !self.busy {
            self.confirmation = None;
        }
    }
    fn english(&mut self, _: &mut Context<Self>) {
        self.english = true
    }
    fn russian(&mut self, _: &mut Context<Self>) {
        self.english = false
    }
    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(pending) = self.confirmation.take() else {
            return;
        };
        let Some(status) = self.status.as_ref() else {
            return;
        };
        if !pending.matches(&status.token, status.allows(pending.action)) {
            self.error = Some(Failure::Confirmation);
            self.status = None;
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let token = pending.token;
        let action = pending.action;
        self.busy = true;
        self.error = None;
        self.notice = None;
        let work = cx
            .background_executor()
            .spawn(async move { session.apply(action, token) });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        this.notice = Some(Notice::Action(action));
                    }
                    Err(error) => {
                        this.status = None;
                        this.error = Some(Failure::Action(action, error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn can_review_finalization(&self) -> bool {
        !self.busy
            && self.status.is_none()
            && self.confirmation.is_none()
            && self.recovery.is_none()
            && match self.error {
                Some(Failure::Inspection(failure)) => {
                    failure.stage() == StartupStage::OwnedJournal
                        && failure.error() == Error::Incomplete
                }
                Some(Failure::Action(Action::Update, Error::Interrupted)) => true,
                _ => false,
            }
    }
    fn review_finalization(&mut self, cx: &mut Context<Self>) {
        self.review_recovery(cx, RecoveryKind::Finalization);
    }
    fn review_backup_resume(&mut self, cx: &mut Context<Self>) {
        self.review_recovery(cx, RecoveryKind::ManagerBackupCut);
    }
    fn review_applied_backups(&mut self, cx: &mut Context<Self>) {
        self.review_recovery(cx, RecoveryKind::AppliedBackups);
    }
    fn review_recovery(&mut self, cx: &mut Context<Self>, kind: RecoveryKind) {
        if !self.can_review_finalization() {
            return;
        }
        self.busy = true;
        self.notice = None;
        self.session = None;
        let work = cx.background_executor().spawn(async move {
            match kind {
                RecoveryKind::Finalization => Session::review_finalization(),
                RecoveryKind::ManagerBackupCut => Session::review_backup_resume(),
                RecoveryKind::AppliedBackups => Session::review_applied_backups(),
            }
        });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok(review) => this.recovery = Some(review),
                    Err(error) => {
                        this.error = Some(match kind {
                            RecoveryKind::Finalization => Failure::RecoveryReview(error),
                            RecoveryKind::ManagerBackupCut => Failure::RecoveryResumeReview(error),
                            RecoveryKind::AppliedBackups => Failure::RecoveryBackupsReview(error),
                        })
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn cancel_finalization(&mut self, _: &mut Context<Self>) {
        if !self.busy && self.recovery.take().is_some() {
            self.notice = Some(Notice::RecoveryCanceled);
        }
    }
    fn confirm_finalization(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.status.is_some() || self.confirmation.is_some() {
            return;
        }
        let Some(review) = self.recovery.take() else {
            return;
        };
        let kind = review.kind();
        self.busy = true;
        self.notice = None;
        self.error = None;
        let work = cx.background_executor().spawn(async move {
            match kind {
                RecoveryKind::Finalization => Session::finalize_update(review),
                RecoveryKind::ManagerBackupCut => Session::resume_backup_update(review),
                RecoveryKind::AppliedBackups => Session::finalize_applied_backups(review),
            }
        });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok((session, status)) => {
                        this.session = Some(session);
                        this.status = Some(status);
                        this.notice = Some(match kind {
                            RecoveryKind::Finalization => Notice::RecoveryFinalized,
                            RecoveryKind::ManagerBackupCut => Notice::RecoveryResumed,
                            RecoveryKind::AppliedBackups => Notice::RecoveryBackupsFinalized,
                        });
                    }
                    Err(error) => {
                        this.session = None;
                        this.status = None;
                        this.error = Some(match kind {
                            RecoveryKind::Finalization => Failure::RecoveryFinalization(error),
                            RecoveryKind::ManagerBackupCut => Failure::RecoveryResume(error),
                            RecoveryKind::AppliedBackups => {
                                Failure::RecoveryBackupsFinalization(error)
                            }
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn launch(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(status) = self.status.as_ref() else {
            return;
        };
        if !status.can_launch {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let token = status.token;
        self.busy = true;
        self.error = None;
        self.notice = None;
        let work = cx
            .background_executor()
            .spawn(async move { session.launch(token) });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok(()) => this.notice = Some(Notice::Launched),
                    Err(error) => {
                        this.error = Some(Failure::Launch(error));
                        this.status = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn can_reveal_manager(&self) -> bool {
        !self.busy
            && self.error.is_none()
            && self.confirmation.is_none()
            && self.recovery.is_none()
            && self.session.is_some()
            && self.status.as_ref().is_some_and(|status| status.can_launch)
    }
    fn reveal_manager(&mut self, cx: &mut Context<Self>) {
        if !self.can_reveal_manager() {
            return;
        }
        let (Some(status), Some(session)) = (self.status.as_ref(), self.session.clone()) else {
            return;
        };
        let token = status.token;
        self.busy = true;
        self.error = None;
        self.notice = None;
        let work = cx
            .background_executor()
            .spawn(async move { session.reveal_manager(token) });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.busy = false;
                this.advance_generation();
                match result {
                    Ok(()) => this.notice = Some(Notice::ManagerRevealRequested),
                    Err(error) => {
                        this.error = Some(Failure::RevealManager(error));
                        this.status = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn error_text(&self, error: Error) -> &'static str {
        match error{
            Error::Locked=>self.text("Файл или установщик занят. Закройте менеджер и обновите состояние.","A file or Setup is in use. Close the Manager and refresh."),
            Error::Modified|Error::LinkOrAlias|Error::NonRegular=>self.text("Обнаружены чужие, изменённые или связанные файлы. Изменения не разрешены.","Foreign, modified or linked files detected. Changes are refused."),
            Error::Incomplete=>self.text("Незавершённое или неподтверждённое служебное состояние. Изменения заблокированы.","Incomplete or unverified maintenance state. Writes are blocked."),
            Error::Interrupted=>self.text("Операция прервана: собственные файлы могли быть частично изменены. Журнал и сохранённые копии оставлены для проверки; дальнейшие изменения блокированы. Не повторяйте операцию автоматически.","Operation interrupted: owned files may be partially changed. Journal and any private retained backups are preserved for inspection; further writes are blocked. Do not retry automatically."),
            Error::Legacy=>self.text("Обнаружена прежняя установка. Удалите её штатным способом самостоятельно.","A known legacy installation was detected. Use its own uninstaller first."),
            Error::Conflict=>self.text("Владение или ревизия изменились. Обновите состояние.","Ownership or revision changed. Refresh."),
            Error::Limit=>self.text("Недостаточно места или достигнут безопасный предел.","Insufficient space or a safe limit was reached."),
            Error::Bundle|Error::Source=>self.text("Нет точного встроенного пакета или исходный Setup изменился.","The exact embedded bundle is missing or the source Setup changed."),
            Error::WrongAction=>self.text("Действие недоступно для текущего состояния.","Action unavailable for the current state."),
            Error::Launch=>self.text("Не удалось запустить проверенный менеджер.","Could not launch the verified Manager."),
            _=>self.text("Проверка локальных данных не пройдена. Изменения не подтверждены.","Local data validation failed. Changes are not confirmed."),
        }
    }
    fn summary(&self) -> &'static str {
        if self.busy {
            return self.text("Проверяем или выполняем операцию…", "Checking or working…");
        }
        if let Some(review) = self.recovery.as_ref() {
            return match review.kind() {
                RecoveryKind::Finalization => self.text(
                    "Новые файлы проверены; требуется подтверждение записи квитанции.",
                    "New payload verified; receipt finalization needs confirmation.",
                ),
                RecoveryKind::ManagerBackupCut => self.text(
                    "Точное состояние резервной копии проверено; требуется подтверждение продолжения обновления.",
                    "Exact Manager backup cut verified; Update resume needs confirmation.",
                ),
                RecoveryKind::AppliedBackups => self.text(
                    "Новые файлы и полный набор собственных старых копий проверены; требуется подтверждение очистки и записи квитанции.",
                    "New files and complete owned old backups verified; cleanup and receipt need confirmation.",
                ),
            };
        }
        if let Some(error) = self.error {
            if matches!(error, Failure::RevealManager(Error::Unavailable)) {
                return self.text(
                    "Запрос показа в Проводнике не подтверждён. Проверьте состояние.",
                    "Explorer selection request was not confirmed. Refresh status.",
                );
            }
            return self.error_text(error.error());
        }
        let Some(status) = self.status.as_ref() else {
            return self.text("Состояние недоступно", "Status unavailable");
        };
        if status.package_version.is_none() {
            return self.text("Нет встроенного пакета", "No embedded package");
        }
        if status.repair_needed {
            return self.text("Требуется восстановление", "Repair needed");
        }
        if status.installed_version.is_some() {
            self.text("Менеджер установлен", "Manager installed")
        } else if status.can_install {
            self.text("Готов к установке", "Ready to install")
        } else {
            self.text("Установка недоступна", "Installation unavailable")
        }
    }
    fn notice_text(&self) -> &'static str {
        match self.notice{
            Some(Notice::Action(Action::Install))=>self.text("Менеджер установлен и проверен.","Manager installed and verified."),
            Some(Notice::Action(Action::Repair))=>self.text("Менеджер восстановлен и проверен.","Manager repaired and verified."),
            Some(Notice::Action(Action::Update))=>self.text("Менеджер обновлён и проверен.","Manager updated and verified."),
            Some(Notice::Action(Action::Uninstall))=>self.text("Менеджер и принадлежащие ему ярлык и запись удалены. Служебный Setup сохранён, если присутствовал.","Manager and its owned shortcut and registration removed. The maintenance Setup is retained if present."),
            Some(Notice::RecoveryFinalized)=>self.text("Квитанция обновления записана и проверена. Файлы приложения не менялись при завершении.","Update receipt published and verified. Finalization did not change application files."),
            Some(Notice::RecoveryResumed)=>self.text("Подготовленное обновление продолжено, записано и проверено.","Prepared Update resumed, committed and verified."),
            Some(Notice::RecoveryBackupsFinalized)=>self.text("Проверенные старые копии удалены, квитанция обновления записана и проверена. Новые файлы и регистрация не изменялись.","Verified old backups removed, Update receipt committed and verified. New files and registration were not changed."),
            Some(Notice::RecoveryCanceled)=>self.text("Восстановление отменено. Ничего не записано.","Recovery canceled. Nothing written."),
            Some(Notice::Launched)=>self.text("Запрошен запуск проверенного менеджера.","Verified Manager launch requested."),
            Some(Notice::ManagerRevealRequested)=>self.text("Запрошен показ проверенного менеджера в Проводнике.","Verified Manager selection requested in Explorer."),
            None=>"",
        }
    }
    fn revision_text(&self, revision: Option<u16>) -> String {
        format!(
            "{}: {}",
            self.text("Ревизия", "Revision"),
            revision.map_or_else(
                || self.text("начальная", "initial").to_owned(),
                |n| n.to_string()
            )
        )
    }
    fn confirmation_text(&self, action: Action) -> &'static str {
        match action{
            Action::Install=>self.text("Установить только GGE Manager для текущего пользователя?","Install GGE Manager for the current user only?"),
            Action::Repair=>self.text("Восстановить отсутствующие собственные файлы точного пакета?","Restore missing owned files from the exact bundle?"),
            Action::Update=>self.text("Обновить только проверенные файлы менеджера и Setup?","Update only the verified Manager and Setup files?"),
            Action::Uninstall=>self.text("Удалить менеджер и принадлежащие ярлык и запись? Пресеты не затрагиваются. Служебный Setup остаётся для повторной установки.","Remove the Manager and its owned shortcut and registration? Presets are untouched. Maintenance Setup remains for reinstall."),
        }
    }
}
impl Setup {
    fn maintenance_guidance(&self) -> Option<MaintenanceGuidance> {
        if self.busy || self.recovery.is_some() {
            return None;
        }
        MaintenanceGuidance::current(self.error, self.status.as_ref())
    }
    fn game_package_line(&self) -> Option<String> {
        use crate::game_bundle::GamePackage;
        match crate::game_bundle::compiled() {
            GamePackage::ManagerOnly => None,
            GamePackage::Rejected => Some(
                self.text(
                    "Встроенный пакет отклонён. Действия установки недоступны.",
                    "Embedded release rejected. Setup actions unavailable.",
                )
                .to_string(),
            ),
            GamePackage::Verified {
                version,
                manifest_sha256,
                assets,
                total_bytes,
            } => Some(format!(
                "{} {version}; SHA-256 {manifest_sha256}; {} {assets}, {total_bytes} B. {}",
                self.text("Подписанный пакет проверен:", "Signed release verified:"),
                self.text("Файлы:", "Assets:"),
                self.text(
                    "Установка игры недоступна.",
                    "Game installation unavailable."
                )
            )),
        }
    }
}
fn line(id: &'static str, value: impl Into<SharedString>) -> impl IntoElement {
    let value = value.into();
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(value.clone())
        .text_color(rgb(0xbacdcb))
        .child(value)
}
impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.as_ref();
        let ready = !self.busy && self.confirmation.is_none();
        div().id("setup").accessibility_id("setup-root").role(Role::Application).aria_label("GGE Manager Setup")
            .track_focus(&self.focus).on_action(cx.listener(|_,_:&TabNext,window,cx|window.focus_next(cx)))
            .on_action(cx.listener(|_,_:&TabPrevious,window,cx|window.focus_prev(cx)))
            .size_full().flex().flex_col().bg(rgb(0x10191d)).text_color(rgb(0xf0f6f5))
            .child(div().bg(rgb(0x162429)).px_6().py_5().flex().justify_between().items_center()
                .child(div().flex().flex_col().gap_1()
                    .child(div().text_3xl().font_weight(gpui::FontWeight::BOLD).text_color(rgb(0x89e4c8)).child("GGE"))
                    .child(div().text_lg().child(self.text("Установка менеджера","Manager setup"))))
                .child(div().flex().gap_2()
                    .child(self.button("setup-language-ru","Русский",self.english,Self::russian,cx))
                    .child(self.button("setup-language-en","English",!self.english,Self::english,cx))))
            .child(div().id("setup-main").accessibility_id("setup-main").role(Role::Document).aria_label(self.text("Установка GGE Manager","GGE Manager setup")).flex_1().overflow_y_scroll().flex().flex_col().p_6().gap_4()
                .child(div().text_sm().text_color(rgb(0x9eb5b4)).child(self.text("Windows x64 · только текущий пользователь · тестовый пакет менеджера","Windows x64 · current user only · Manager development package")))
                .child(div().p_4().bg(rgb(0x1b2b30)).rounded_lg().flex().flex_col().gap_2()
                    .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(self.text("Состояние","Status")))
                    .child(line("setup-status",self.summary()))
                    .when_some(status,|el,s|el
                        .child(line("setup-install-location",format!("{}: {}",self.text("Установка","Location"),s.install_path.display())))
                        .child(line("setup-maintenance-location",format!("{}: {}",self.text("Служебный Setup","Maintenance Setup"),s.maintenance_path.display())))
                        .child(line("setup-package-version",format!("{}: {}",self.text("Пакет","Package"),s.package_version.as_deref().unwrap_or("—"))))
                        .child(line("setup-revision",self.revision_text(s.revision)))
                        .child(line("setup-maintenance-retained",format!("{}: {}",self.text("Служебный Setup сохранён","Maintenance Setup retained"),if s.maintenance_retained{self.text("Да","Yes")}else{self.text("Нет","No")})))
                        .when(s.revision==Some(31),|el|el.child(line("setup-capacity",self.text("Достигнут резерв истории. Разрешено только проверенное удаление или запуск, если доступны.","History reserve reached. Only verified uninstall or launch remains available, when eligible."))))
                        .when(s.revision.is_some_and(|r|r>=32),|el|el.child(line("setup-capacity",self.text("Предел истории исчерпан. Дальнейшие изменения, включая повторную установку, недоступны.","History limit reached. Further mutations, including reinstall, are unavailable."))))
                        .when_some(s.package_sha256.as_ref(),|el,sha|el.child(line("setup-package-sha",format!("SHA-256: {sha}"))))
                        .when_some(s.installed_version.as_ref(),|el,version|el.child(line("setup-installed-version",format!("{}: {version}",self.text("Установленная версия","Installed version")))))
                        .when_some(s.installed_sha256.as_ref(),|el,sha|el.child(line("setup-installed-sha",format!("{}: {sha}",self.text("Ожидаемый SHA-256","Expected SHA-256")))))))
                .when_some(self.maintenance_guidance(), |el, advice| el.child(
                    div().id("setup-maintenance-guidance").accessibility_id("setup-maintenance-guidance").role(Role::Group)
                        .aria_label(self.text("Проверка и восстановление", "Maintenance and recovery"))
                        .p_4().rounded_lg().border_1().border_color(rgb(0x355456)).bg(rgb(0x1b2b30)).flex().flex_col().gap_2()
                        .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(self.text("Проверка и восстановление", "Maintenance and recovery")))
                        .child(line("setup-maintenance-state",advice.title(self.english)))
                        .child(line("setup-maintenance-next",advice.next(self.english)))
                        .when_some(self.error, |el, failure| el.child(line("setup-maintenance-code",format!("{}: {} / {}",self.text("Код для поддержки (без личных данных)","Support code (no personal data)"),failure.stage(),failure.error().diagnostic_code()))))
                ))
                .when(self.can_review_finalization(), |el| el.child(
                    div().p_4().rounded_lg().border_1().border_color(rgb(0x355456)).bg(rgb(0x1b2b30)).flex().flex_col().gap_2()
                    .child(line("setup-recovery-inspect-description", self.text("Проверить полностью применённое обновление с отсутствующей квитанцией, точное прерывание перед публикацией нового Manager либо уже применённое обновление с полным набором собственных старых копий. Другие частичные состояния и откат не поддерживаются.", "Review a fully applied update missing its receipt, the exact interruption before publishing the new Manager, or an applied Update with all owned old backups. Other partial states and rollback are unsupported.")))
                    .child(self.button("setup-recovery-review", self.text("Проверить завершение обновления (чтение)", "Review update finalization (read only)"), true, Self::review_finalization, cx))
                    .child(self.button("setup-resume-review", self.text("Проверить продолжение обновления (чтение)", "Review backup-cut Update resume (read only)"), true, Self::review_backup_resume, cx))
                    .child(self.button("setup-backups-review", self.text("Проверить старые копии после применённого обновления (чтение)", "Review applied Update old backups (read only)"), true, Self::review_applied_backups, cx))))
                .when_some(self.recovery.as_ref().filter(|r| r.kind() == RecoveryKind::Finalization), |el, review| el.child(
                    div().id("setup-recovery-confirmation").accessibility_id("setup-recovery-confirmation").role(Role::Group)
                    .aria_label(self.text("Завершение квитанции обновления", "Update receipt finalization"))
                    .p_4().rounded_lg().border_1().border_color(rgb(0x8c7041)).bg(rgb(0x2a2923)).flex().flex_col().gap_3()
                    .child(line("setup-recovery-review-status", self.text("Проверены новые файлы менеджера и Setup, ярлык, регистрация и точный журнал. Подтверждение заново всё проверит и запишет только отсутствующую квитанцию; никакого перемещения, удаления или изменения файлов приложения.", "New Manager and Setup files, shortcut, registration and exact journal verified. Confirmation rechecks everything and publishes only the missing receipt; no application file move, deletion or replacement.")))
                    .child(line("setup-recovery-review-version", format!("{}: {} → {} · {}: {}", self.text("Версия", "Version"), review.old_version(), review.new_version(), self.text("Ревизия", "Revision"), review.revision())))
                    .child(div().flex().gap_3()
                        .child(self.button("setup-recovery-confirm", self.text("Подтвердить запись квитанции", "Confirm receipt finalization"), !self.busy, Self::confirm_finalization, cx))
                        .child(self.button("setup-recovery-cancel", self.text("Отмена", "Cancel"), !self.busy, Self::cancel_finalization, cx)))))
                .when_some(self.recovery.as_ref().filter(|r| r.kind() == RecoveryKind::ManagerBackupCut), |el, review| el.child(
                    div().id("setup-resume-confirmation").accessibility_id("setup-resume-confirmation").role(Role::Group)
                    .aria_label(self.text("Продолжение подготовленного обновления", "Resume prepared Update"))
                    .p_4().rounded_lg().border_1().border_color(rgb(0x8c7041)).bg(rgb(0x2a2923)).flex().flex_col().gap_3()
                    .child(line("setup-resume-review-status", self.text("Проверены точные резервная копия и подготовленные файлы, старый Setup, ярлык, регистрация и журнал. Подтверждение заново всё проверит, опубликует подготовленные файлы, обновит собственную регистрацию, удалит только проверенные старые копии и запишет квитанцию. Это продолжение обновления, не откат.", "Exact backup, staged files, prior Setup, shortcut, registration and journal verified. Confirmation rechecks everything, publishes the staged files, updates owned registration, removes only verified old backups and commits the receipt. This resumes Update, not rollback.")))
                    .child(line("setup-resume-review-version", format!("{}: {} → {} · {}: {}", self.text("Версия", "Version"), review.old_version(), review.new_version(), self.text("Ревизия", "Revision"), review.revision())))
                    .child(div().flex().gap_3()
                        .child(self.button("setup-resume-confirm", self.text("Подтвердить продолжение обновления", "Confirm Update resume"), !self.busy, Self::confirm_finalization, cx))
                        .child(self.button("setup-resume-cancel", self.text("Отмена", "Cancel"), !self.busy, Self::cancel_finalization, cx)))))
                .when_some(self.recovery.as_ref().filter(|r| r.kind() == RecoveryKind::AppliedBackups), |el, review| el.child(
                    div().id("setup-backups-confirmation").accessibility_id("setup-backups-confirmation").role(Role::Group)
                    .aria_label(self.text("Завершение применённого обновления", "Finalize applied Update"))
                    .p_4().rounded_lg().border_1().border_color(rgb(0x8c7041)).bg(rgb(0x2a2923)).flex().flex_col().gap_3()
                    .child(line("setup-backups-review-status", self.text("Проверены новые Manager и Setup, ярлык, регистрация, точный журнал и полный набор старых собственных копий. Подтверждение заново всё проверит, удалит только эти старые копии и запишет отсутствующую квитанцию. Новые файлы и Registry не изменяются; это не откат.", "New Manager and Setup, shortcut, registration, exact journal and all owned old backups verified. Confirmation rechecks everything, removes only those old backups and commits the missing receipt. No new-file or Registry changes; not rollback.")))
                    .child(line("setup-backups-review-version", format!("{}: {} → {} · {}: {}", self.text("Версия", "Version"), review.old_version(), review.new_version(), self.text("Ревизия", "Revision"), review.revision())))
                    .child(div().flex().gap_3()
                        .child(self.button("setup-backups-confirm", self.text("Подтвердить удаление старых копий и запись квитанции", "Confirm old backup cleanup and receipt"), !self.busy, Self::confirm_finalization, cx))
                        .child(self.button("setup-backups-cancel", self.text("Отмена", "Cancel"), !self.busy, Self::cancel_finalization, cx)))))
                .child(div().flex().flex_wrap().gap_3()
                    .child(self.button("setup-install",self.text("Установить","Install"),ready&&status.is_some_and(|s|s.can_install),Self::install,cx))
                    .child(self.button("setup-repair",self.text("Восстановить","Repair"),ready&&status.is_some_and(|s|s.can_repair),Self::repair,cx))
                    .child(self.button("setup-update",self.text("Обновить","Update"),ready&&status.is_some_and(|s|s.can_update),Self::update,cx))
                    .child(self.button("setup-uninstall",self.text("Удалить","Uninstall"),ready&&status.is_some_and(|s|s.can_uninstall),Self::uninstall,cx))
                    .child(self.button("setup-launch",self.text("Запустить менеджер","Launch Manager"),ready&&status.is_some_and(|s|s.can_launch),Self::launch,cx))
                    .child(self.button("setup-reveal-manager",self.text("Показать менеджер в Проводнике","Show Manager in Explorer"),self.can_reveal_manager(),Self::reveal_manager,cx))
                    .child(self.button("setup-refresh",self.text("Проверить состояние","Refresh status"),ready,Self::refresh,cx)))
                .when(self.stale_action,|el|el.child(line("setup-stale",self.text("Состояние изменилось. Действие отклонено; проверьте текущее состояние.","State changed. Action refused; review the current status."))))
                .when_some(self.confirmation,|el,pending|el.child(div().p_4().rounded_lg().border_1().border_color(rgb(0x8c7041)).bg(rgb(0x2a2923)).flex().flex_col().gap_3()
                    .child(div().id("setup-confirmation").accessibility_id("setup-confirmation").role(Role::Group).aria_label(self.confirmation_text(pending.action)).child(self.confirmation_text(pending.action)))
                    .child(line("setup-confirmation-revision",self.revision_text(status.and_then(|s|s.revision))))
                    .when_some(status.filter(|s|pending.action==Action::Update&&pending.matches(&s.token,s.can_update)),|el,s|el
                        .child(line("setup-confirmation-update-current",update_readiness::current(s,self.english)))
                        .child(line("setup-confirmation-update-proposed",update_readiness::proposed(s,self.english)))
                        .child(line("setup-confirmation-update-kind",update_readiness::description(s.update_readiness(),self.english))))
                    .child(div().flex().gap_3()
                        .child(self.button("setup-confirm",self.text("Подтвердить","Confirm"),!self.busy,Self::confirm,cx))
                        .child(self.button("setup-cancel",self.text("Отмена","Cancel"),!self.busy,Self::cancel,cx)))))
                .when(self.notice.is_some(),|el|el.child(line("setup-result",self.notice_text())))
                .when(!self.busy && self.confirmation.is_none() && self.recovery.is_none(), |el| el.child(
                    div().id("setup-update-guidance").accessibility_id("setup-update-guidance").role(Role::Group)
                        .aria_label(self.text("Локальное обновление", "Local update"))
                        .p_4().rounded_lg().border_1().border_color(rgb(0x355456)).bg(rgb(0x1b2b30)).flex().flex_col().gap_2()
                        .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(self.text("Локальное обновление", "Local update")))
                        .child(line("setup-update-readiness",update_readiness::description(status.map_or(UpdateReadiness::Unavailable,Status::update_readiness),self.english)))
                        .when_some(status, |el,s| el
                            .child(line("setup-update-current",update_readiness::current(s,self.english)))
                            .child(line("setup-update-proposed",update_readiness::proposed(s,self.english)))
                            .when(s.revision.is_some(), |el| el.child(line("setup-update-revision",self.revision_text(s.revision)))))
                        .child(line("setup-update-source",self.text("Для обновления отдельно получите и независимо проверьте локальный Setup, затем откройте его самостоятельно. Сравнение версий и SHA-256 не подтверждает издателя. Автоматической загрузки или запуска нет.","Obtain and independently qualify a separate local Setup, then open it yourself. Version and SHA-256 comparison does not verify its publisher. Nothing is downloaded or run automatically.")))
                ))
                .when_some(self.game_package_line(), |el, text| el.child(line("setup-game-release", text)))
                .child(div().text_sm().text_color(rgb(0x9eb5b4)).child(self.text("Только менеджер. Не устанавливает GTA V, графический мод или драйвер. Настройки и пресеты пользователя не изменяются.","Manager only. Does not install GTA V, graphics mod or drivers. User settings and presets remain untouched.")))
                .child(div().text_sm().text_color(rgb(0x9eb5b4)).child(self.text("Незавершённая операция сохраняется для проверки; автоматический откат не заявлен.","Interrupted work is preserved for inspection; automatic rollback is not claimed."))))
    }
}
pub fn run() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let uninstall_requested = match args.as_slice() {
        [] => false,
        [arg] if arg == "--uninstall" => true,
        _ => return std::process::ExitCode::FAILURE,
    };
    // Verify once before UI dispatch; the optional large payload is never
    // hashed on render callbacks or converted into a game installation action.
    let _ = crate::game_bundle::compiled();
    let Ok(platform) = gpui_platform_windows::WindowsPlatform::new(false) else {
        let _ = writeln!(
            std::io::stderr().lock(),
            "GGE_STARTUP role=setup stage=platform result=error"
        );
        return std::process::ExitCode::FAILURE;
    };
    let opened = std::rc::Rc::new(std::cell::Cell::new(false));
    let completed = opened.clone();
    gpui::Application::with_platform(std::rc::Rc::new(platform)).run(move |cx: &mut App| {
        // GPUI may start headless when its process window station is not
        // interactive. A visible Setup must not report successful startup.
        if cx.graphical_environment().is_none() {
            let _ = writeln!(
                std::io::stderr().lock(),
                "GGE_STARTUP role=setup stage=windowing result=error"
            );
            cx.quit();
            return;
        }
        cx.bind_keys([
            KeyBinding::new("tab", TabNext, None),
            KeyBinding::new("shift-tab", TabPrevious, None),
        ]);
        let bounds = Bounds::centered(None, size(px(720.), px(670.)), cx);
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(540.), px(480.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("GGE Manager Setup".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Setup::new(window, cx, uninstall_requested)),
        );
        // The returned task finishes only after Window::new and the initial
        // draw. Keep it alive, observe actual failure, and quit fail-closed.
        cx.spawn(async move |cx| match open.await {
            Ok(_) => {
                completed.set(true);
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "GGE_STARTUP role=setup stage=window result=ok"
                );
                cx.update(|app| app.activate(true));
            }
            Err(_) => {
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "GGE_STARTUP role=setup stage=window result=error"
                );
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
    if opened.get() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_setup_confirmation_cannot_retarget_another_action_or_revision() {
        let install = Pending {
            action: Action::Install,
            token: 7u64,
        };
        assert!(install.matches(&7, true));
        assert!(!install.matches(&8, true));
        assert!(!install.matches(&7, false));
        let old = ViewBinding {
            generation: 10,
            token: Some(7),
            confirmation: Some(install),
            recovery: None::<u64>,
            busy: false,
            english: true,
        };
        assert!(old.matches(&old));
        let other = ViewBinding {
            confirmation: Some(Pending {
                action: Action::Uninstall,
                token: 7,
            }),
            generation: 11,
            ..old
        };
        assert!(!old.matches(&other));
        let changed = ViewBinding {
            token: Some(8),
            confirmation: Some(Pending {
                action: Action::Install,
                token: 8,
            }),
            ..old
        };
        assert!(!old.matches(&changed));
        // Even identical token/action after cancel and request is not the old
        // rendered confirmation. Busy and language state changes also refuse.
        assert!(!old.matches(&ViewBinding {
            generation: 12,
            ..old
        }));
        assert!(!old.matches(&ViewBinding { busy: true, ..old }));
        let reviewed = ViewBinding {
            recovery: Some(17),
            confirmation: None,
            generation: 13,
            ..old
        };
        assert!(!reviewed.matches(&ViewBinding {
            recovery: Some(18),
            ..reviewed
        }));
        assert!(!reviewed.matches(&ViewBinding {
            recovery: None,
            ..reviewed
        }));
        assert!(!reviewed.matches(&ViewBinding {
            generation: 14,
            ..reviewed
        }));
        assert!(!old.matches(&ViewBinding {
            english: false,
            ..old
        }));
    }
    #[test]
    fn disabled_setup_button_exposes_native_accesskit_disabled_without_click_action() {
        let disabled = Semantic {
            element: div()
                .id("disabled")
                .role(Role::Button)
                .aria_label("Disabled"),
            disabled: true,
        };
        let mut node = accesskit::Node::new(disabled.a11y_role().unwrap());
        disabled.write_a11y_info(&mut node);
        assert!(node.is_disabled() && !node.supports_action(AccessibleAction::Click));
    }
}

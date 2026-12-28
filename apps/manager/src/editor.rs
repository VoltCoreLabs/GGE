//! Bounded native GPUI text field, including UTF-16 IME ranges, grapheme-aware
//! editing, text selection, clipboard, and an accessible value action. This
//! uses the GPUI ElementInputHandler API rather than a WebView or JS text box.
use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, GlobalElementId, InputHandler,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role, ScrollHandle,
    ShapedLine, SharedString, Style, TextRun, UTF16Selection, Window, actions, div, fill, point,
    prelude::*, px, rgb, rgba, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    gge_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        DocumentHome,
        DocumentEnd,
        SelectDocumentHome,
        SelectDocumentEnd,
        Up,
        Down,
        SelectAll,
        Home,
        End,
        Copy,
        Cut,
        Paste,
        Enter,
        Undo,
        Redo
    ]
);

pub(crate) fn bind(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("GgeInput")),
        KeyBinding::new("delete", Delete, Some("GgeInput")),
        KeyBinding::new("left", Left, Some("GgeInput")),
        KeyBinding::new("right", Right, Some("GgeInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("GgeInput")),
        KeyBinding::new("shift-right", SelectRight, Some("GgeInput")),
        KeyBinding::new("ctrl-left", WordLeft, Some("GgeInput")),
        KeyBinding::new("ctrl-right", WordRight, Some("GgeInput")),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some("GgeInput")),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some("GgeInput")),
        KeyBinding::new("shift-home", SelectHome, Some("GgeInput")),
        KeyBinding::new("shift-end", SelectEnd, Some("GgeInput")),
        KeyBinding::new("ctrl-home", DocumentHome, Some("GgeInput")),
        KeyBinding::new("ctrl-end", DocumentEnd, Some("GgeInput")),
        KeyBinding::new("ctrl-shift-home", SelectDocumentHome, Some("GgeInput")),
        KeyBinding::new("ctrl-shift-end", SelectDocumentEnd, Some("GgeInput")),
        KeyBinding::new("up", Up, Some("GgeInput")),
        KeyBinding::new("down", Down, Some("GgeInput")),
        KeyBinding::new("home", Home, Some("GgeInput")),
        KeyBinding::new("end", End, Some("GgeInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("GgeInput")),
        KeyBinding::new("ctrl-c", Copy, Some("GgeInput")),
        KeyBinding::new("ctrl-x", Cut, Some("GgeInput")),
        KeyBinding::new("ctrl-v", Paste, Some("GgeInput")),
        KeyBinding::new("enter", Enter, Some("GgeInput")),
        KeyBinding::new("ctrl-z", Undo, Some("GgeInput")),
        KeyBinding::new("ctrl-y", Redo, Some("GgeInput")),
    ]);
}
struct VisualLine {
    start: usize,
    end: usize,
    shaped: ShapedLine,
}
struct Layout {
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    lines: Vec<VisualLine>,
}
#[derive(Clone)]
struct Edit {
    text: String,
    anchor: usize,
    cursor: usize,
}
/// History belongs to the actual bound document, not incidental JSON bytes.
#[derive(Default)]
struct EditHistory {
    authority: u64,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    marked: Option<Range<usize>>,
}
impl EditHistory {
    fn rebind(&mut self, authority: u64, same_bytes: bool) -> bool {
        if self.authority == authority && same_bytes {
            return false;
        }
        self.authority = authority;
        self.undo.clear();
        self.redo.clear();
        self.marked = None;
        true
    }
}
/// Every rendered input callback and native platform input handler carries
/// this epoch. Rebind and editable lease transitions invalidate old handles.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct InputEpoch(u64);
impl InputEpoch {
    fn advance(&mut self) {
        self.0 = self
            .0
            .checked_add(1)
            .expect("editor input generation exhausted");
    }
    fn matches(self, current: Self) -> bool {
        self == current
    }
}
pub(crate) struct Editor {
    id: &'static str,
    label: SharedString,
    pub text: String,
    edit_generation: u64,
    input_epoch: InputEpoch,
    history: EditHistory,
    editable: bool,
    multiline: bool,
    max_bytes: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    anchor: usize,
    cursor: usize,
    layout: Option<Layout>,
    selecting: bool,
    reveal_pending: bool,
}
impl Editor {
    pub(crate) fn new(
        id: &'static str,
        label: &str,
        multiline: bool,
        max_bytes: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id,
            label: label.to_owned().into(),
            text: String::new(),
            edit_generation: 0,
            input_epoch: InputEpoch::default(),
            history: EditHistory::default(),
            editable: false,
            multiline,
            max_bytes,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            anchor: 0,
            cursor: 0,
            layout: None,
            selecting: false,
            reveal_pending: false,
        }
    }
    pub(crate) fn edit_generation(&self) -> u64 {
        self.edit_generation
    }
    pub(crate) fn configure(&mut self, label: &str, editable: bool, cx: &mut Context<Self>) {
        if self.label.as_ref() != label || self.editable != editable {
            self.label = label.to_owned().into();
            if self.editable != editable {
                self.editable = editable;
                self.invalidate_native_input(cx);
            }
            cx.notify();
        }
    }
    fn invalidate_native_input(&mut self, cx: &mut Context<Self>) {
        self.input_epoch.advance();
        // Keep the text/undo of a retained dirty draft but unmark old IME text,
        // disarm its old native input handler and require explicit refocus.
        self.history.marked = None;
        self.selecting = false;
        self.focus = cx.focus_handle();
    }
    pub(crate) fn load(&mut self, text: &str, generation: u64, cx: &mut Context<Self>) {
        if !self.history.rebind(generation, self.text == text) {
            return;
        }
        self.text = text.to_owned();
        self.edit_generation = self
            .edit_generation
            .checked_add(1)
            .expect("editor generation exhausted");
        self.invalidate_native_input(cx);
        self.anchor = 0;
        self.cursor = 0;
        self.layout = None;
        self.reveal_pending = false;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }
    fn listener<E: 'static>(
        &self,
        cx: &Context<Self>,
        callback: fn(&mut Self, &E, &mut Window, &mut Context<Self>),
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let epoch = self.input_epoch;
        cx.listener(move |editor, event, window, cx| {
            if epoch.matches(editor.input_epoch) {
                callback(editor, event, window, cx);
            }
        })
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    fn previous(&self) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < self.cursor).then_some(index))
            .unwrap_or(0)
    }
    fn next(&self) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > self.cursor).then_some(index))
            .unwrap_or(self.text.len())
    }
    fn select(&mut self, cursor: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        if !extend {
            self.anchor = cursor;
        }
        self.cursor = cursor;
        window.notify_text_selection_changed(&self.focus);
        self.reveal();
        cx.notify();
    }
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection();
        self.select(
            if selection.is_empty() {
                self.previous()
            } else {
                selection.start
            },
            false,
            window,
            cx,
        );
    }
    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection();
        self.select(
            if selection.is_empty() {
                self.next()
            } else {
                selection.end
            },
            false,
            window,
            cx,
        );
    }
    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select(self.previous(), true, window, cx);
    }
    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select(self.next(), true, window, cx);
    }
    fn move_keyboard(
        &mut self,
        movement: KeyboardMovement,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The native IME owns its marked composition until it settles. A
        // new shortcut must not move its live selection to another segment.
        if !self.focus.is_focused(window) || self.history.marked.is_some() {
            return;
        }
        if let Some(cursor) = keyboard_destination(&self.text, self.cursor, movement) {
            self.select(cursor, extend, window, cx);
        }
    }
    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.select(self.text.len(), true, window, cx);
    }
    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        self.select(start, false, window, cx);
    }
    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        self.select(end, false, window, cx);
    }
    fn vertical(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let Some(i) = layout
            .lines
            .iter()
            .position(|line| self.cursor >= line.start && self.cursor <= line.end)
        else {
            return;
        };
        let next = i.saturating_add_signed(delta).min(layout.lines.len() - 1);
        let x = layout.lines[i]
            .shaped
            .x_for_index(self.cursor - layout.lines[i].start);
        let line = &layout.lines[next];
        self.select(
            line.start + line.shaped.closest_index_for_x(x),
            false,
            window,
            cx,
        );
    }
    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, window, cx);
    }
    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, window, cx);
    }
    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection().is_empty() {
            self.anchor = self.previous();
        }
        self.replace(self.selection(), "", window, cx, true);
    }
    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection().is_empty() {
            self.anchor = self.next();
        }
        self.replace(self.selection(), "", window, cx, true);
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection();
        if !sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[sel].to_owned()));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable {
            self.copy(&Copy, window, cx);
            self.replace(self.selection(), "", window, cx, true);
        }
    }
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace(self.selection(), &value, window, cx, true);
        }
    }
    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace(self.selection(), "\n", window, cx, true);
        }
    }
    fn snapshot(&self) -> Edit {
        Edit {
            text: self.text.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }
    fn restore(&mut self, edit: Edit, window: &Window, cx: &mut Context<Self>) {
        if self.text != edit.text {
            self.edit_generation = self.edit_generation.saturating_add(1);
        }
        self.text = edit.text;
        self.anchor = edit.anchor;
        self.cursor = edit.cursor;
        self.layout = None;
        self.history.marked = None;
        self.reveal_pending = true;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable
            && let Some(edit) = self.history.undo.pop()
        {
            self.history.redo.push(self.snapshot());
            self.restore(edit, window, cx);
        }
    }
    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable
            && let Some(edit) = self.history.redo.pop()
        {
            self.history.undo.push(self.snapshot());
            self.restore(edit, window, cx);
        }
    }
    fn replace(
        &mut self,
        range: Range<usize>,
        value: &str,
        window: &Window,
        cx: &mut Context<Self>,
        record: bool,
    ) -> bool {
        let Some(value) = allowed_replacement(
            &self.text,
            &range,
            value,
            self.editable,
            self.multiline,
            self.max_bytes,
        ) else {
            return false;
        };
        if record && self.text[range.clone()] != value {
            if self.history.undo.len() == 32 {
                self.history.undo.remove(0);
            }
            self.history.undo.push(self.snapshot());
            self.history.redo.clear();
        }
        if self.text[range.clone()] != value {
            self.edit_generation = self.edit_generation.saturating_add(1);
        }
        self.text.replace_range(range.clone(), &value);
        self.cursor = range.start + value.len();
        self.anchor = self.cursor;
        self.history.marked = None;
        self.layout = None;
        self.reveal_pending = true;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
        true
    }
    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut count = 0;
        for (i, ch) in self.text.char_indices() {
            if count + ch.len_utf16() > offset {
                return i;
            }
            count += ch.len_utf16();
        }
        self.text.len()
    }
    fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }
    fn range16(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.start > range.end {
            return None;
        }
        Some(self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end))
    }
    fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let i = layout
            .lines
            .iter()
            .enumerate()
            .find(|(i, _)| pos.y < layout.bounds.top() + layout.line_height * (*i + 1) as f32)
            .map_or(layout.lines.len() - 1, |(i, _)| i);
        let line = &layout.lines[i];
        Some(
            line.start
                + line
                    .shaped
                    .closest_index_for_x(pos.x - layout.bounds.left()),
        )
    }
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        if let Some(offset) = self.hit(event.position) {
            self.select(offset, event.modifiers.shift, window, cx);
        }
    }
    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting
            && let Some(offset) = self.hit(event.position)
        {
            self.select(offset, true, window, cx);
        }
    }
    fn reveal(&self) {
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let Some((i, line)) = layout
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| self.cursor >= line.start && self.cursor <= line.end)
        else {
            return;
        };
        let viewport = self.scroll.bounds();
        let mut offset = self.scroll.offset();
        let x = layout.bounds.left() + line.shaped.x_for_index(self.cursor - line.start);
        let y = layout.bounds.top() + layout.line_height * i as f32;
        if x < viewport.left() {
            offset.x += viewport.left() - x;
        } else if x > viewport.right() - px(8.) {
            offset.x -= x - (viewport.right() - px(8.));
        }
        if y < viewport.top() {
            offset.y += viewport.top() - y;
        } else if y + layout.line_height > viewport.bottom() {
            offset.y -= y + layout.line_height - viewport.bottom();
        }
        self.scroll.set_offset(offset);
    }
}
impl EntityInputHandler for Editor {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.editable
    }
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range16(range)?;
        *adjusted = Some(self.to_utf16(range.start)..self.to_utf16(range.end));
        Some(self.text[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = self.selection();
        Some(UTF16Selection {
            range: self.to_utf16(s.start)..self.to_utf16(s.end),
            reversed: self.cursor < self.anchor,
        })
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.range16(range) {
            self.anchor = r.start;
            self.select(r.end, true, window, cx);
        }
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.history
            .marked
            .as_ref()
            .map(|r| self.to_utf16(r.start)..self.to_utf16(r.end))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = if let Some(range) = range {
            let Some(r) = self.range16(range) else {
                return;
            };
            r
        } else {
            self.history
                .marked
                .clone()
                .unwrap_or_else(|| self.selection())
        };
        self.replace(r, value, window, cx, true);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = if let Some(range) = range {
            let Some(r) = self.range16(range) else {
                return;
            };
            r
        } else {
            self.history
                .marked
                .clone()
                .unwrap_or_else(|| self.selection())
        };
        let start = r.start;
        if self.replace(r, value, window, cx, self.history.marked.is_none()) {
            if self.cursor > start {
                self.history.marked = Some(start..self.cursor);
            }
            if let Some(selected) = selected {
                let start16 = self.to_utf16(start);
                let inserted = self.to_utf16(self.cursor) - start16;
                self.anchor = self.offset_from_utf16(start16 + selected.start.min(inserted));
                self.cursor = self.offset_from_utf16(start16 + selected.end.min(inserted));
            }
            window.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range16(range)?;
        let l = self.layout.as_ref()?;
        let (i, line) = l
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| r.start >= line.start && r.start <= line.end)?;
        Some(Bounds::new(
            point(
                l.bounds.left() + line.shaped.x_for_index(r.start - line.start),
                l.bounds.top() + l.line_height * i as f32,
            ),
            size(
                (line.shaped.x_for_index(r.end.min(line.end) - line.start)
                    - line.shaped.x_for_index(r.start - line.start))
                .max(px(1.)),
                l.line_height,
            ),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.hit(p).map(|i| self.to_utf16(i))
    }
}
/// The actual edit admission used by keyboard, paste, OS IME and UIA SetValue.
/// When disabled by the native-operation lease, even a delayed valid input is
/// refused without mutating text, selection history or the draft generation.
fn allowed_replacement(
    text: &str,
    range: &Range<usize>,
    value: &str,
    editable: bool,
    multiline: bool,
    max_bytes: usize,
) -> Option<String> {
    if !editable
        || range.start > range.end
        || range.end > text.len()
        || !text.is_char_boundary(range.start)
        || !text.is_char_boundary(range.end)
        || value.len() > max_bytes
    {
        return None;
    }
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    if (!multiline && value.contains('\n')) || text.len() - range.len() + value.len() > max_bytes {
        return None;
    }
    Some(value)
}
struct BoundInput {
    view: Entity<Editor>,
    epoch: InputEpoch,
    inner: ElementInputHandler<Editor>,
}
impl BoundInput {
    fn new(bounds: Bounds<Pixels>, view: Entity<Editor>, epoch: InputEpoch) -> Self {
        Self {
            inner: ElementInputHandler::new(bounds, view.clone()),
            view,
            epoch,
        }
    }
    fn current(&self, cx: &App) -> bool {
        self.epoch.matches(self.view.read(cx).input_epoch)
    }
}
impl InputHandler for BoundInput {
    fn selected_text_range(
        &mut self,
        ignore: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        if self.current(cx) {
            self.inner.selected_text_range(ignore, window, cx)
        } else {
            None
        }
    }
    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        if self.current(cx) {
            self.inner.marked_text_range(window, cx)
        } else {
            None
        }
    }
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        if self.current(cx) {
            self.inner.text_for_range(range, adjusted, window, cx)
        } else {
            None
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.current(cx) {
            self.inner.replace_text_in_range(range, text, window, cx);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.current(cx) {
            self.inner
                .replace_and_mark_text_in_range(range, text, selected, window, cx);
        }
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        if self.current(cx) {
            self.inner.unmark_text(window, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        if self.current(cx) {
            self.inner.bounds_for_range(range, window, cx)
        } else {
            None
        }
    }
    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Bounds<Pixels>> {
        if self.current(cx) {
            self.inner.selection_bounds_for_range(range, window, cx)
        } else {
            vec![]
        }
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        if self.current(cx) {
            self.inner.character_index_for_point(point, window, cx)
        } else {
            None
        }
    }
    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        if self.current(cx) {
            self.inner.set_selected_text_range(range, window, cx);
        }
    }
    fn element_bounds(&mut self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        if self.current(cx) {
            self.inner.element_bounds(window, cx)
        } else {
            None
        }
    }
    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut App) -> Option<usize> {
        if self.current(cx) {
            self.inner.text_length_utf16(window, cx)
        } else {
            None
        }
    }
    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.current(cx) && self.inner.accepts_text_input(window, cx)
    }
    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.current(cx) && self.inner.prefers_ime_for_printable_keys(window, cx)
    }
}
struct TextSurface(Entity<Editor>);
impl Element for TextSurface {
    type RequestLayoutState = ();
    type PrepaintState = Option<Layout>;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let editor = self.0.read(cx);
        let lines = editor.text.split('\n').count();
        let width = (editor
            .text
            .split('\n')
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0) as f32
            * 14.)
            .max(260.);
        let mut style = Style::default();
        style.size.width = px(width).into();
        style.size.height = (window.line_height() * lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.0.read(cx);
        let style = window.text_style();
        let mut start = 0;
        let lines = editor
            .text
            .split('\n')
            .map(|text| {
                let end = start + text.len();
                let run = TextRun {
                    len: text.len(),
                    font: style.font(),
                    color: style.color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    text.to_owned().into(),
                    style.font_size.to_pixels(window.rem_size()),
                    &[run],
                    None,
                );
                let line = VisualLine { start, end, shaped };
                start = end + 1;
                line
            })
            .collect();
        Some(Layout {
            bounds,
            line_height: window.line_height(),
            lines,
        })
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = prepaint.take() else {
            return;
        };
        let editor = self.0.read(cx);
        let focus = editor.focus.clone();
        let selection = editor.selection();
        let cursor = editor.cursor;
        let marked = editor.history.marked.clone();
        let epoch = editor.input_epoch;
        window.handle_input(&focus, BoundInput::new(bounds, self.0.clone(), epoch), cx);
        for (i, line) in layout.lines.iter().enumerate() {
            let y = bounds.top() + layout.line_height * i as f32;
            let x = |offset: usize| {
                bounds.left()
                    + line
                        .shaped
                        .x_for_index(offset.saturating_sub(line.start).min(line.end - line.start))
            };
            if !selection.is_empty() && selection.start <= line.end && selection.end > line.start {
                window.paint_quad(fill(
                    Bounds::new(
                        point(x(selection.start.max(line.start)), y),
                        size(
                            (x(selection.end.min(line.end)) - x(selection.start.max(line.start)))
                                .max(px(2.)),
                            layout.line_height,
                        ),
                    ),
                    rgba(0x54a88f55),
                ));
            }
            let _ = line.shaped.paint(
                point(bounds.left(), y),
                layout.line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            if let Some(range) = marked.as_ref()
                && range.start < line.end
                && range.end > line.start
            {
                let left = x(range.start.max(line.start));
                let right = x(range.end.min(line.end));
                window.paint_quad(fill(
                    Bounds::new(
                        point(left, y + layout.line_height - px(1.)),
                        size((right - left).max(px(1.)), px(1.)),
                    ),
                    rgb(0x8be4c8),
                ));
            }
            if focus.is_focused(window)
                && selection.is_empty()
                && cursor >= line.start
                && cursor <= line.end
            {
                window.paint_quad(fill(
                    Bounds::new(point(x(cursor), y), size(px(2.), layout.line_height)),
                    rgb(0x8be4c8),
                ));
            }
        }
        self.0.update(cx, |editor, cx| {
            editor.layout = Some(layout);
            if std::mem::take(&mut editor.reveal_pending) {
                let prior = editor.scroll.offset();
                editor.reveal();
                if editor.scroll.offset() != prior {
                    cx.notify();
                }
            }
        });
    }
}
/// Word navigation uses deterministic runs of grapheme clusters containing
/// Unicode letters, numbers or underscore. Everything else is a separator;
/// this is not locale-dependent word segmentation.
#[derive(Clone, Copy)]
enum KeyboardMovement {
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
}

fn word_cluster(cluster: &str) -> bool {
    cluster.chars().any(|c| c.is_alphanumeric() || c == '_')
}

fn keyboard_destination(text: &str, cursor: usize, movement: KeyboardMovement) -> Option<usize> {
    if !text.is_char_boundary(cursor) {
        return None;
    }
    Some(match movement {
        KeyboardMovement::WordLeft => text
            .grapheme_indices(true)
            .rev()
            .skip_while(|(index, _)| *index >= cursor)
            .skip_while(|(_, cluster)| !word_cluster(cluster))
            .take_while(|(_, cluster)| word_cluster(cluster))
            .last()
            .map_or(0, |(index, _)| index),
        KeyboardMovement::WordRight => text
            .grapheme_indices(true)
            .skip_while(|(index, cluster)| *index + cluster.len() <= cursor)
            .skip_while(|(_, cluster)| word_cluster(cluster))
            .find_map(|(index, cluster)| word_cluster(cluster).then_some(index))
            .unwrap_or(text.len()),
        KeyboardMovement::LineStart => text[..cursor].rfind('\n').map_or(0, |i| i + 1),
        KeyboardMovement::LineEnd => text[cursor..].find('\n').map_or(text.len(), |i| {
            let end = cursor + i;
            // Editing normally uses LF; also never split a loaded CRLF.
            if end > 0 && text.as_bytes()[end - 1] == b'\r' {
                end - 1
            } else {
                end
            }
        }),
        KeyboardMovement::DocumentStart => 0,
        KeyboardMovement::DocumentEnd => text.len(),
    })
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let input_epoch = self.input_epoch;
        let edit_generation = self.edit_generation;
        let element = div()
            .id(self.id)
            .accessibility_id(self.id)
            .role(if self.multiline {
                Role::MultilineTextInput
            } else {
                Role::TextInput
            })
            .aria_label(self.label.clone())
            .aria_value(self.text.clone())
            .track_focus(&self.focus)
            .tab_stop(true)
            .key_context("GgeInput")
            .cursor(CursorStyle::IBeam)
            .bg(rgb(0x10191d))
            .border_1()
            .border_color(rgb(0x486465))
            .focus(|style| style.border_color(rgb(0x8be4c8)))
            .on_action(self.listener(cx, Self::backspace))
            .on_action(self.listener(cx, Self::delete))
            .on_action(self.listener(cx, Self::left))
            .on_action(self.listener(cx, Self::right))
            .on_action(self.listener(cx, Self::up))
            .on_action(self.listener(cx, Self::down))
            .on_action(self.listener(cx, Self::select_left))
            .on_action(self.listener(cx, Self::select_right))
            .on_action(self.listener(cx, |this, _: &WordLeft, window, cx| {
                this.move_keyboard(KeyboardMovement::WordLeft, false, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &WordRight, window, cx| {
                this.move_keyboard(KeyboardMovement::WordRight, false, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &SelectWordLeft, window, cx| {
                this.move_keyboard(KeyboardMovement::WordLeft, true, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &SelectWordRight, window, cx| {
                this.move_keyboard(KeyboardMovement::WordRight, true, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &SelectHome, window, cx| {
                this.move_keyboard(KeyboardMovement::LineStart, true, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &SelectEnd, window, cx| {
                this.move_keyboard(KeyboardMovement::LineEnd, true, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &DocumentHome, window, cx| {
                this.move_keyboard(KeyboardMovement::DocumentStart, false, window, cx);
            }))
            .on_action(self.listener(cx, |this, _: &DocumentEnd, window, cx| {
                this.move_keyboard(KeyboardMovement::DocumentEnd, false, window, cx);
            }))
            .on_action(
                self.listener(cx, |this, _: &SelectDocumentHome, window, cx| {
                    this.move_keyboard(KeyboardMovement::DocumentStart, true, window, cx);
                }),
            )
            .on_action(
                self.listener(cx, |this, _: &SelectDocumentEnd, window, cx| {
                    this.move_keyboard(KeyboardMovement::DocumentEnd, true, window, cx);
                }),
            )
            .on_action(self.listener(cx, Self::select_all))
            .on_action(self.listener(cx, Self::home))
            .on_action(self.listener(cx, Self::end))
            .on_action(self.listener(cx, Self::copy))
            .on_action(self.listener(cx, Self::cut))
            .on_action(self.listener(cx, Self::paste))
            .on_action(self.listener(cx, Self::enter))
            .on_action(self.listener(cx, Self::undo))
            .on_action(self.listener(cx, Self::redo))
            .on_mouse_down(MouseButton::Left, self.listener(cx, Self::mouse_down))
            .on_mouse_move(self.listener(cx, Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                self.listener(cx, |this, _, _, _| this.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                self.listener(cx, |this, _, _, _| this.selecting = false),
            )
            .when(self.editable, |el| {
                el.on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
                    if let Some(accesskit::ActionData::Value(value)) = data {
                        entity.update(cx, |this, cx| {
                            if input_epoch.matches(this.input_epoch)
                                && edit_generation == this.edit_generation
                            {
                                this.replace(0..this.text.len(), value, window, cx, true);
                            }
                        });
                    }
                })
            })
            .h(px(if self.multiline { 156. } else { 36. }))
            .px_2()
            .py_2()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .font_family("Consolas")
            .text_size(px(13.))
            .line_height(px(19.))
            .child(TextSurface(cx.entity()));
        crate::semantics::Semantic::new(element, false, !self.editable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_readonly_ime_paste_and_uia_value_all_use_same_edit_guard() {
        let text = "а😀";
        assert!(
            allowed_replacement(text, &(0..text.len()), "replacement", false, true, 16384)
                .is_none()
        );
        assert!(
            allowed_replacement(text, &(0..text.len()), "replacement", true, true, 16384).is_some()
        );
        // Malformed byte offsets into a multi-byte code point cannot retarget.
        assert!(allowed_replacement(text, &(1..2), "x", true, true, 16384).is_none());
        assert!(allowed_replacement(text, &(0..text.len()), "a\rb", true, false, 96).is_none());
        assert_eq!(
            allowed_replacement(text, &(0..text.len()), "a\r\nb", true, true, 96).as_deref(),
            Some("a\nb")
        );
        assert!(
            allowed_replacement(text, &(0..0), &"x".repeat(16384), true, true, 16384).is_none()
        );

        use KeyboardMovement::*;
        // All offsets are UTF-8 bytes, including the Cyrillic+combining
        // grapheme and emoji. Word runs skip separators (not code-point count).
        let text = "a_1, я\u{301} 😀 family\nnext";
        for (movement, cursor, target) in [
            (WordLeft, 7, 5),
            (WordLeft, 5, 0),
            (WordLeft, 15, 5),
            (WordLeft, 26, 22),
            (WordRight, 0, 5),
            (WordRight, 7, 15),
            (WordRight, 15, 22),
            (WordRight, 22, 26),
            (WordRight, 26, 26),
            (LineStart, 15, 0),
            (LineEnd, 15, 21),
            (LineStart, 22, 22),
            (LineEnd, 22, 26),
            (DocumentStart, 15, 0),
            (DocumentEnd, 0, 26),
        ] {
            assert_eq!(keyboard_destination(text, cursor, movement), Some(target));
            assert!(target == text.len() || text.grapheme_indices(true).any(|(i, _)| i == target));
        }
        assert_eq!(keyboard_destination(text, 6, WordLeft), None);
        assert_eq!(keyboard_destination(text, 27, DocumentEnd), None);
        let text = "e\u{301} 👩‍👩‍👦 _id";
        let id = text.find("_id").unwrap();
        assert_eq!(keyboard_destination(text, 0, WordRight), Some(id));
        assert_eq!(keyboard_destination(text, id, WordLeft), Some(0));
        assert_eq!(keyboard_destination("x\r\ny", 0, LineEnd), Some(1));
        assert_eq!(keyboard_destination("x\r\ny", 3, LineStart), Some(3));
    }
    #[test]
    fn same_byte_rebind_clears_undo_redo_and_composition_but_retained_dirty_origin_does_not() {
        for old_authority in [7, 42] {
            let mut history = EditHistory {
                authority: old_authority,
                undo: vec![Edit {
                    text: "old authority A".into(),
                    anchor: 3,
                    cursor: 3,
                }],
                redo: vec![Edit {
                    text: "redo A".into(),
                    anchor: 2,
                    cursor: 2,
                }],
                marked: Some(0..1),
            };
            assert!(!history.rebind(old_authority, true));
            assert_eq!(history.undo[0].text, "old authority A");
            assert_eq!(history.redo[0].text, "redo A");
            assert_eq!(history.marked, Some(0..1));
            assert!(history.rebind(old_authority + 1, true));
            assert!(history.undo.is_empty() && history.redo.is_empty() && history.marked.is_none());
            assert_eq!(history.authority, old_authority + 1);
        }
    }

    #[test]
    fn old_native_ime_and_rendered_uia_contexts_never_match_after_rebind_or_lease_transition() {
        let mut current = InputEpoch::default();
        let old = current;
        assert!(old.matches(current));
        current.advance();
        assert!(!old.matches(current));
        let during = current;
        current.advance();
        assert!(!old.matches(current) && !during.matches(current));
        assert!(current.matches(current));
    }
}

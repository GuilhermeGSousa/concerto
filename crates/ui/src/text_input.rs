use std::time::Duration;

use concerto_color::{Color, LinearRgba};
use concerto_ecs::{
    command::CommandQueue,
    component::Component,
    entity::Entity,
    events::{Event, event_reader::EventReader, event_writer::EventWriter},
    query::{
        Query,
        filter::{Added, With, Without},
    },
    resource::{Res, ResMut},
};
use concerto_foundation::time::Instant;
use concerto_window::{
    clipboard::{ClipboardPasted, WindowClipboard},
    input::{Input, InputState, KeyCode, MouseButton, PhysicalKey},
    plugin::Window,
};
use glam::Vec2;
use glyphon::{
    Action, Attrs, Buffer, Cursor, Edit, Editor, FontSystem, LayoutRun, Shaping, Wrap,
    cosmic_text::{Change, Motion, Selection},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    focus::FocusedWidget,
    interaction::{DOUBLE_CLICK, DRAG_THRESHOLD, UIInputState},
    material::UIMaterial,
    node::{
        Overflow, Position, UILayout, UINode, UIRect, UITextMeasure, ui_text_attrs, ui_text_metrics,
    },
    text::UIText,
    theme::UITheme,
    transform::UIValue,
};

const BLINK: Duration = Duration::from_millis(530);
const CARET: f32 = 1.0;

/// A single-line text input, edited through cosmic-text while focused.
///
/// Its whole text is selected when it gains focus. With a `UIText` and a
/// `UINode` it is drawn by a label inside it that holds that text, and scrolls
/// horizontally to keep the caret visible.
#[derive(Component)]
pub struct UITextInput {
    /// Current string value of the field.
    pub value: String,
    /// Shown when the field is empty.
    ///
    /// It is drawn at half the alpha of the field's text colour, which is fixed
    /// when the field is set up.
    pub placeholder: String,
    /// Byte offset of the insert cursor within `value`.
    pub cursor: usize,
    /// Byte offset within `value` of the selection's other end, the cursor being one; `None` when
    /// nothing is selected.
    pub selection_anchor: Option<usize>,
}

impl UITextInput {
    /// An empty field showing `placeholder`.
    pub fn new(placeholder: impl Into<String>) -> Self {
        Self {
            value: String::new(),
            placeholder: placeholder.into(),
            cursor: 0,
            selection_anchor: None,
        }
    }
}

/// Fired whenever a [`UITextInput`]'s value changes.
#[derive(Event)]
pub struct UITextInputChanged {
    /// The field's entity.
    pub entity: Entity,
    /// The new value.
    pub value: String,
}

/// Fired when Enter is pressed in a focused [`UITextInput`].
#[derive(Event)]
pub struct UITextInputSubmitted {
    /// The field's entity.
    pub entity: Entity,
    /// The value submitted.
    pub value: String,
}

/// Fired when Escape is pressed in a focused [`UITextInput`].
#[derive(Event)]
pub struct UITextInputCancelled {
    /// The field's entity.
    pub entity: Entity,
}

#[derive(Component)]
pub(crate) struct UITextInputParts {
    pub(crate) viewport: Entity,
    pub(crate) selection: Entity,
    pub(crate) label: Entity,
    pub(crate) caret: Entity,
    pub(crate) text_color: Color,
}

struct Written {
    value: String,
    cursor: usize,
    selection_anchor: Option<usize>,
}

impl Written {
    fn of(input: &UITextInput) -> Self {
        Self {
            value: input.value.clone(),
            cursor: input.cursor,
            selection_anchor: input.selection_anchor,
        }
    }
}

struct PointerPress {
    origin: Vec2,
    at: Vec2,
    focusing: bool,
    dragging: bool,
}

#[derive(Component)]
pub(crate) struct UITextEditState {
    editor: Editor<'static>,
    attrs: Attrs<'static>,
    written: Written,
    focused: bool,
    undo: Vec<Change>,
    redo: Vec<Change>,
    typing: bool,
    blink_start: Instant,
    press_time: Option<Instant>,
    press_count: u32,
    pointer: Option<PointerPress>,
    scroll: f32,
    follow: bool,
    word: Option<(usize, usize)>,
}

impl UITextEditState {
    fn new(font_system: &mut FontSystem, text: &UIText, input: &UITextInput) -> Self {
        let mut buffer = Buffer::new(font_system, ui_text_metrics(text));
        buffer.set_wrap(Wrap::None);
        let mut state = Self {
            editor: Editor::new(buffer),
            attrs: ui_text_attrs(text),
            written: Written::of(input),
            focused: false,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            blink_start: Instant::now(),
            press_time: None,
            press_count: 0,
            pointer: None,
            scroll: 0.0,
            follow: false,
            word: None,
        };
        state.load(input);
        state
    }

    fn load(&mut self, input: &UITextInput) {
        let attrs = &self.attrs;
        self.editor.with_buffer_mut(|buffer| {
            buffer.set_text(&input.value, attrs, Shaping::Advanced, None)
        });
        self.place(input);
    }

    fn sync(&mut self, input: &UITextInput) {
        if input.value != self.written.value {
            self.load(input);
            self.forget_history();
        } else if input.cursor != self.written.cursor
            || input.selection_anchor != self.written.selection_anchor
        {
            self.place(input);
        }
    }

    fn line_text(&self) -> String {
        self.editor
            .with_buffer(|buffer| buffer.lines.first().map(|line| line.text().to_owned()))
            .unwrap_or_default()
    }

    fn place(&mut self, input: &UITextInput) {
        self.word = None;
        let line = self.line_text();
        let cursor = char_floor(&line, input.cursor);
        let anchor = input
            .selection_anchor
            .map(|anchor| char_floor(&line, anchor));
        self.set_caret(cursor, anchor);
    }

    fn set_caret(&mut self, cursor: usize, anchor: Option<usize>) {
        self.editor.set_cursor(Cursor::new(0, cursor));
        self.editor.set_selection(match anchor {
            Some(anchor) if anchor != cursor => Selection::Normal(Cursor::new(0, anchor)),
            _ => Selection::None,
        });
    }

    fn value(&self) -> String {
        self.editor.with_buffer(|buffer| {
            buffer
                .lines
                .iter()
                .map(|line| line.text())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    fn selection_range(&self) -> Option<(Cursor, Cursor)> {
        self.editor
            .selection_bounds()
            .filter(|(start, end)| (start.line, start.index) != (end.line, end.index))
    }

    fn caret(&self) -> (usize, Option<usize>) {
        let cursor = self.editor.cursor().index;
        let Some((start, end)) = self.selection_range() else {
            return (cursor, None);
        };
        let at_start = match self.editor.selection() {
            Selection::Line(press) => cursor < press.index,
            _ => start.index == cursor,
        };
        if at_start {
            (start.index, Some(end.index))
        } else {
            (end.index, Some(start.index))
        }
    }

    fn collapse_empty_selection(&mut self) {
        if self.selection_range().is_none() {
            self.editor.set_selection(Selection::None);
        }
    }

    fn select_all(&mut self) {
        self.typing = false;
        self.word = None;
        let end = self.line_text().len();
        self.editor.set_cursor(Cursor::new(0, end));
        self.editor
            .set_selection(Selection::Normal(Cursor::new(0, 0)));
        self.collapse_empty_selection();
    }

    fn motion(&mut self, font_system: &mut FontSystem, motion: Motion, extend: bool) {
        self.typing = false;
        self.word = None;
        let (cursor, anchor) = self.caret();
        self.set_caret(cursor, anchor);
        if !extend {
            self.editor.set_selection(Selection::None);
        } else if self.editor.selection() == Selection::None {
            self.editor
                .set_selection(Selection::Normal(self.editor.cursor()));
        }
        self.editor.action(font_system, Action::Motion(motion));
        self.collapse_empty_selection();
    }

    fn edit(&mut self, typed: bool, apply: impl FnOnce(&mut Editor<'static>)) {
        self.word = None;
        self.editor.start_change();
        apply(&mut self.editor);
        let Some(change) = self
            .editor
            .finish_change()
            .filter(|change| !change.items.is_empty())
        else {
            return;
        };
        self.redo.clear();
        match self.undo.last_mut() {
            Some(run) if typed && self.typing => run.items.extend(change.items),
            _ => self.undo.push(change),
        }
        self.typing = typed;
    }

    fn delete_word(&mut self, font_system: &mut FontSystem, motion: Motion) {
        self.word = None;
        if self.selection_range().is_none() {
            self.editor
                .set_selection(Selection::Normal(self.editor.cursor()));
            self.editor.action(font_system, Action::Motion(motion));
            self.collapse_empty_selection();
        }
        self.edit(false, |editor| {
            editor.delete_selection();
        });
    }

    fn copy(&self) -> Option<String> {
        self.selection_range()
            .and_then(|_| self.editor.copy_selection())
    }

    fn undo(&mut self) {
        self.typing = false;
        self.word = None;
        if let Some(change) = self.undo.pop() {
            let mut reverse = change.clone();
            reverse.reverse();
            self.editor.set_selection(Selection::None);
            self.editor.apply_change(&reverse);
            self.redo.push(change);
        }
    }

    fn redo(&mut self) {
        self.typing = false;
        self.word = None;
        if let Some(change) = self.redo.pop() {
            self.editor.set_selection(Selection::None);
            self.editor.apply_change(&change);
            self.undo.push(change);
        }
    }

    fn hit_point(&self, at: Vec2) -> (i32, i32) {
        let line_height = self
            .editor
            .with_buffer(|buffer| buffer.metrics().line_height);
        let y = at.y.clamp(0.0, (line_height - 1.0).max(0.0));
        (at.x.round() as i32, y as i32)
    }

    fn press(
        &mut self,
        font_system: &mut FontSystem,
        (screen, at): (Vec2, Vec2),
        extend: bool,
        focusing: bool,
        now: Instant,
    ) {
        self.typing = false;
        self.blink_start = now;
        let count = count_press(self.press_time, self.press_count, now);
        self.press_time = Some(now);
        self.press_count = count;
        self.pointer = Some(PointerPress {
            origin: screen,
            at,
            focusing,
            dragging: false,
        });
        if focusing {
            return;
        }
        self.follow = true;
        let (x, y) = self.hit_point(at);
        self.editor.shape_as_needed(font_system, false);
        if extend && self.word.is_some() {
            self.extend_word_to(at);
            self.collapse_empty_selection();
            return;
        }
        if count == 2 {
            self.select_word_at(at);
            self.collapse_empty_selection();
            return;
        }
        self.word = None;
        let action = match count {
            1 if extend => Action::Drag { x, y },
            1 => Action::Click { x, y },
            _ => Action::TripleClick { x, y },
        };
        self.editor.action(font_system, action);
        self.collapse_empty_selection();
    }

    fn drag(&mut self, font_system: &mut FontSystem, screen: Vec2, at: Vec2) {
        let Some(press) = self.pointer.as_mut() else {
            return;
        };
        if !press.dragging && press.origin.distance(screen) < DRAG_THRESHOLD {
            return;
        }
        let restart = press.focusing && !press.dragging;
        press.dragging = true;
        let pressed_at = press.at;
        self.follow = true;
        self.editor.shape_as_needed(font_system, false);
        if restart {
            self.word = None;
            let (x, y) = self.hit_point(pressed_at);
            self.editor.action(font_system, Action::Click { x, y });
        }
        if self.word.is_some() {
            self.extend_word_to(at);
        } else {
            let (x, y) = self.hit_point(at);
            self.editor.action(font_system, Action::Drag { x, y });
        }
        self.collapse_empty_selection();
    }

    fn extend_word_to(&mut self, at: Vec2) {
        let (Some((start, end)), Some(index)) = (self.word, self.glyph_at(at)) else {
            return;
        };
        let (pointer_start, pointer_end) = word_at(&self.line_text(), index);
        let (anchor, cursor) = if pointer_start < start {
            (end, pointer_start)
        } else {
            (start, pointer_end)
        };
        self.editor.set_cursor(Cursor::new(0, cursor));
        self.editor
            .set_selection(Selection::Normal(Cursor::new(0, anchor)));
    }

    fn select_word_at(&mut self, at: Vec2) {
        self.word = None;
        let Some(index) = self.glyph_at(at) else {
            return;
        };
        let (start, end) = word_at(&self.line_text(), index);
        self.word = Some((start, end));
        self.editor.set_cursor(Cursor::new(0, end));
        self.editor
            .set_selection(Selection::Normal(Cursor::new(0, start)));
    }

    fn glyph_at(&self, at: Vec2) -> Option<usize> {
        self.editor.with_buffer(|buffer| {
            let run = buffer.layout_runs().next()?;
            run.glyphs
                .iter()
                .find(|glyph| glyph.x <= at.x && at.x <= glyph.x + glyph.w)
                .map(|glyph| glyph.start)
        })
    }

    fn marks(&self) -> (f32, f32, Option<(f32, f32)>) {
        let (cursor, _) = self.caret();
        let selection = self.selection_range();
        self.editor.with_buffer(|buffer| {
            let Some(run) = buffer.layout_runs().next() else {
                return (0.0, 0.0, None);
            };
            let highlight = selection.and_then(|(start, end)| {
                let mut spans = run.highlight(
                    Cursor::new(start.line, start.index),
                    Cursor::new(end.line, end.index),
                );
                spans.next().map(|first| {
                    spans.fold(first, |(x, w), (span_x, span_w)| {
                        let left = x.min(span_x);
                        (left, (x + w).max(span_x + span_w) - left)
                    })
                })
            });
            (caret_x(&run, cursor), run.line_w, highlight)
        })
    }

    fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.typing = false;
    }
}

fn word_at(line: &str, index: usize) -> (usize, usize) {
    let mut last = (0, 0);
    for (start, segment) in line.split_word_bound_indices() {
        last = (start, start + segment.len());
        if index < last.1 {
            return last;
        }
    }
    last
}

fn count_press(last: Option<Instant>, count: u32, now: Instant) -> u32 {
    match last {
        Some(at) if now.duration_since(at) < DOUBLE_CLICK => (count + 1).min(3),
        _ => 1,
    }
}

fn caret_x(run: &LayoutRun, index: usize) -> f32 {
    run.glyphs
        .iter()
        .find(|glyph| glyph.start >= index)
        .map(|glyph| glyph.x)
        .or_else(|| run.glyphs.last().map(|glyph| glyph.x + glyph.w))
        .unwrap_or(0.0)
}

fn followed_scroll(scroll: f32, caret_x: f32, line_w: f32, visible: f32) -> f32 {
    let mut scroll = scroll;
    if caret_x + CARET - scroll > visible {
        scroll = (caret_x + CARET - visible).ceil();
    }
    if caret_x - scroll < 0.0 {
        scroll = caret_x.floor();
    }
    scroll.clamp(0.0, (line_w + CARET - visible).ceil().max(0.0))
}

fn caret_shown(start: Instant, now: Instant) -> bool {
    (now.duration_since(start).as_millis() / BLINK.as_millis()).is_multiple_of(2)
}

fn char_floor(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[derive(Debug, PartialEq, Eq)]
enum Finish {
    Submit,
    Cancel,
}

fn finish_key(just_pressed: impl Fn(KeyCode) -> bool) -> Option<Finish> {
    if just_pressed(KeyCode::Enter) || just_pressed(KeyCode::NumpadEnter) {
        Some(Finish::Submit)
    } else if just_pressed(KeyCode::Escape) {
        Some(Finish::Cancel)
    } else {
        None
    }
}

fn shift_held(input: &Input) -> bool {
    input.is_held(PhysicalKey::Code(KeyCode::ShiftLeft))
        || input.is_held(PhysicalKey::Code(KeyCode::ShiftRight))
}

/// Edits the focused [`UITextInput`] through its cosmic-text editor and writes the result back to it.
pub(crate) fn update_text_inputs(
    mut focused: ResMut<FocusedWidget>,
    (input, window, pointer): (Res<Input>, Res<Window>, Res<UIInputState>),
    mut clipboard: ResMut<WindowClipboard>,
    mut measure: ResMut<UITextMeasure>,
    mut fields: Query<(
        Entity,
        &mut UITextInput,
        Option<&mut UITextEditState>,
        Option<&UITextInputParts>,
    )>,
    texts: Query<&UIText>,
    layouts: Query<&UILayout>,
    mut cmd: CommandQueue,
    (mut changed, mut submitted, mut cancelled): (
        EventWriter<UITextInputChanged>,
        EventWriter<UITextInputSubmitted>,
        EventWriter<UITextInputCancelled>,
    ),
    mut pasted: EventReader<ClipboardPasted>,
) {
    let pastes: Vec<String> = pasted
        .read()
        .filter(|paste| !paste.0.is_empty())
        .map(|paste| single_line(&paste.0))
        .collect();
    let now = Instant::now();
    let keystroke = input.just_pressed_keys().next().is_some()
        || !input.typed_chars().is_empty()
        || !pastes.is_empty();
    for (entity, mut text_input, mut existing, parts) in fields.iter_mut() {
        if **focused != Some(entity) {
            if let Some(state) = existing.as_mut()
                && state.focused
            {
                state.focused = false;
                state.forget_history();
                state.press_time = None;
                state.pointer = None;
            }
            continue;
        }

        let font_system = measure.font_system();
        let label = parts.map_or(entity, |parts| parts.label);
        let viewport = parts.map_or(entity, |parts| parts.viewport);
        let mut created = None;
        let state: &mut UITextEditState = match existing.as_mut() {
            Some(state) => state,
            None => {
                let default_text = UIText::default();
                let text = texts.get_entity(label);
                created.insert(UITextEditState::new(
                    font_system,
                    text.unwrap_or(&default_text),
                    &text_input,
                ))
            }
        };

        state.sync(&text_input);
        let focusing = !state.focused;
        if focusing {
            state.focused = true;
            state.follow = false;
            state.blink_start = now;
            state.select_all();
        }
        if let Some(layout) = layouts.get_entity(viewport) {
            let screen = window.logical_pointer_position(&input);
            let at = screen - layout.rect.min + Vec2::new(state.scroll, 0.0);
            state.apply_pointer(
                font_system,
                &input,
                &pointer,
                entity,
                (screen, at),
                focusing,
                now,
            );
        }
        if state.apply_keys(font_system, &input, &mut clipboard, &pastes) {
            state.follow = true;
        }
        if keystroke {
            state.blink_start = now;
        }
        state.editor.shape_as_needed(font_system, false);

        let value = state.value();
        let (cursor, selection_anchor) = state.caret();
        if text_input.value != value {
            text_input.value = value.clone();
            changed.write(UITextInputChanged {
                entity,
                value: value.clone(),
            });
        }
        if text_input.cursor != cursor {
            text_input.cursor = cursor;
        }
        if text_input.selection_anchor != selection_anchor {
            text_input.selection_anchor = selection_anchor;
        }
        state.written = Written {
            value,
            cursor,
            selection_anchor,
        };
        if let Some(state) = created {
            cmd.insert(state, entity);
        }

        match finish_key(|key| input.is_just_pressed(PhysicalKey::Code(key))) {
            Some(Finish::Submit) => {
                submitted.write(UITextInputSubmitted {
                    entity,
                    value: text_input.value.clone(),
                });
            }
            Some(Finish::Cancel) => {
                cancelled.write(UITextInputCancelled { entity });
                **focused = None;
            }
            None => {}
        }
    }
}

fn single_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

fn dimmed(color: Color) -> Color {
    match color {
        Color::LinearRgba(mut color) => {
            color.a *= 0.5;
            Color::LinearRgba(color)
        }
        Color::Srgba(mut color) => {
            color.a *= 0.5;
            Color::Srgba(color)
        }
        Color::Hsla(mut color) => {
            color.a *= 0.5;
            Color::Hsla(color)
        }
    }
}

fn quad_color(color: Color, shown: bool) -> LinearRgba {
    let mut color = color.to_linear();
    if !shown {
        color.a = 0.0;
    }
    color
}

/// Moves each new text field's text onto a label in a viewport child that clips to the field's content box; the viewport holds a selection quad under the label and the field a caret quad, both hidden until it has focus.
pub(crate) fn setup_text_inputs(
    fields: Query<(Entity, &UITextInput, &UIText), (Added<UITextInput>, With<UINode>)>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    for (entity, input, text) in fields.iter() {
        let line_height = UIValue::Px(text.line_height);
        let quad = |width: f32, color: Color| {
            let mut material = UIMaterial::flat(color);
            material.color = quad_color(color, false);
            (
                UINode::default()
                    .with_position(Position::Absolute)
                    .with_size(UIValue::Px(width), line_height),
                material,
            )
        };
        let label_text = UIText {
            text: input.shown_text().to_owned(),
            ellipsis: false,
            ..text.clone()
        };
        let mut field = cmd.entity(entity);
        let mut viewport = field.spawn_child(
            UINode::default()
                .with_flex_grow(1.0)
                .with_flex_shrink(1.0)
                .with_min_width(UIValue::Px(0.0))
                .with_overflow_x(Overflow::Hidden),
        );
        let selection = viewport
            .spawn_child(quad(0.0, theme.text_selection))
            .entity();
        let label = viewport
            .spawn_child((
                UINode::default()
                    .with_flex_shrink(0.0)
                    .with_padding(UIRect {
                        right: CARET,
                        ..UIRect::default()
                    }),
                label_text,
            ))
            .entity();
        let viewport = viewport.entity();
        let caret = field.spawn_child(quad(CARET, theme.caret)).entity();
        field.insert(UITextInputParts {
            viewport,
            selection,
            label,
            caret,
            text_color: text.color.unwrap_or(theme.text),
        });
        cmd.remove::<UIText>(entity);
    }
}

fn project_quad(
    quads: &mut Query<(&mut UINode, &mut UIMaterial), Without<UIText>>,
    quad: Entity,
    place: Option<(Vec2, f32)>,
    color: Color,
    shown: bool,
) {
    let Some((mut node, mut material)) = quads.get_entity_mut(quad) else {
        return;
    };
    let color = quad_color(color, shown);
    if material.color != color {
        material.color = color;
    }
    let Some((at, width)) = place else {
        return;
    };
    let (left, top, width) = (UIValue::Px(at.x), UIValue::Px(at.y), UIValue::Px(width));
    if node.inset.left != left || node.inset.top != top || node.width != width {
        node.inset.left = left;
        node.inset.top = top;
        node.width = width;
    }
}

/// Shows each text field's value on its label in the field's text colour, or its placeholder dimmed to half that alpha while the value is empty, and while it has focus scrolls the label in whole pixels to follow the caret once its text overflowed the viewport, placing its selection quad in the viewport and its caret quad on the field over the glyphs they mark, blinking the caret and hiding it outside the visible text only while the text overflowed on the previous frame's layout; placement waits for the viewport's first layout, and blur scrolls back to the start.
pub(crate) fn project_text_inputs(
    mut fields: Query<(
        &UITextInput,
        &UITextInputParts,
        Option<&mut UITextEditState>,
        Option<&UILayout>,
    )>,
    mut labels: Query<(&mut UIText, &mut UINode)>,
    layouts: Query<&UILayout>,
    mut quads: Query<(&mut UINode, &mut UIMaterial), Without<UIText>>,
    theme: Res<UITheme>,
) {
    let now = Instant::now();
    for (input, parts, mut state, layout) in fields.iter_mut() {
        let Some((mut text, mut label_node)) = labels.get_entity_mut(parts.label) else {
            continue;
        };
        let shown = input.shown_text();
        if text.text != shown {
            text.text = shown.to_owned();
        }
        let color = if input.value.is_empty() {
            dimmed(parts.text_color)
        } else {
            parts.text_color
        };
        if text.color != Some(color) {
            text.color = Some(color);
        }

        if let Some(state) = state
            .as_mut()
            .filter(|state| !state.focused && (state.scroll != 0.0 || state.follow))
        {
            state.scroll = 0.0;
            state.follow = false;
        }
        let kept = state.as_ref().map_or(0.0, |state| state.scroll);
        let placed = layout
            .zip(layouts.get_entity(parts.viewport))
            .zip(layouts.get_entity(parts.label));
        let focused = state.filter(|state| state.focused).zip(placed);
        let (caret, selection, blink, scroll) = match focused {
            Some((mut state, ((field, viewport), label))) => {
                let (caret_x, line_w, highlight) = state.marks();
                let visible = viewport.rect.size.x;
                let overflowed = label.rect.size.x > visible;
                let scroll = if !overflowed {
                    0.0
                } else if state.follow {
                    followed_scroll(state.scroll, caret_x, line_w, visible)
                } else {
                    state.scroll
                };
                if state.scroll != scroll {
                    state.scroll = scroll;
                }
                let label_y = label.content_rect.min.y - viewport.rect.min.y;
                let viewport_offset = viewport.rect.min - field.rect.min;
                let caret_x = caret_x - scroll;
                (
                    Some((viewport_offset + Vec2::new(caret_x, label_y), CARET)),
                    highlight.map(|(x, width)| (Vec2::new(x - scroll, label_y), width)),
                    caret_shown(state.blink_start, now)
                        && (!overflowed || (-CARET..=visible + CARET).contains(&caret_x)),
                    scroll,
                )
            }
            None => (None, None, false, kept),
        };
        let left = if scroll == 0.0 {
            UIValue::Auto
        } else {
            UIValue::Px(-scroll)
        };
        if label_node.inset.left != left {
            label_node.inset.left = left;
        }
        project_quad(
            &mut quads,
            parts.selection,
            selection,
            theme.text_selection,
            selection.is_some(),
        );
        project_quad(&mut quads, parts.caret, caret, theme.caret, blink);
    }
}

impl UITextInput {
    fn shown_text(&self) -> &str {
        if self.value.is_empty() {
            &self.placeholder
        } else {
            &self.value
        }
    }
}

impl UITextEditState {
    fn apply_pointer(
        &mut self,
        font_system: &mut FontSystem,
        input: &Input,
        pointer: &UIInputState,
        entity: Entity,
        (screen, at): (Vec2, Vec2),
        focusing: bool,
        now: Instant,
    ) {
        match input.get_mouse_button_state(MouseButton::Left) {
            InputState::Pressed if pointer.pressed(MouseButton::Left) == Some(entity) => {
                self.press(font_system, (screen, at), shift_held(input), focusing, now);
            }
            InputState::Down if pointer.captured(MouseButton::Left) == Some(entity) => {
                self.drag(font_system, screen, at);
            }
            _ => {}
        }
    }

    fn apply_keys(
        &mut self,
        font_system: &mut FontSystem,
        input: &Input,
        clipboard: &mut WindowClipboard,
        pastes: &[String],
    ) -> bool {
        let held = |key| input.is_held(PhysicalKey::Code(key));
        let pressed = |key| input.is_just_pressed(PhysicalKey::Code(key));
        let command = held(KeyCode::ControlLeft)
            || held(KeyCode::ControlRight)
            || held(KeyCode::MetaLeft)
            || held(KeyCode::MetaRight);
        let shift = shift_held(input);
        let mut acted = false;

        if command && pressed(KeyCode::KeyA) {
            self.select_all();
            acted = true;
        }
        if command
            && pressed(KeyCode::KeyC)
            && let Some(text) = self.copy()
        {
            clipboard.write(text);
        }
        if command
            && pressed(KeyCode::KeyX)
            && let Some(text) = self.copy()
        {
            clipboard.write(text);
            self.edit(false, |editor| {
                editor.delete_selection();
            });
            acted = true;
        }
        if command && pressed(KeyCode::KeyV) {
            clipboard.request_paste();
        }
        if command && pressed(KeyCode::KeyZ) {
            if shift {
                self.redo();
            } else {
                self.undo();
            }
            acted = true;
        }
        if command && pressed(KeyCode::KeyY) {
            self.redo();
            acted = true;
        }
        for paste in pastes {
            self.edit(false, |editor| editor.insert_string(paste, None));
            acted = true;
        }
        for &character in input.typed_chars().iter().filter(|_| !command) {
            self.edit(true, |editor| {
                editor.action(font_system, Action::Insert(character))
            });
            acted = true;
        }

        if pressed(KeyCode::Backspace) {
            acted = true;
            if command {
                self.delete_word(font_system, Motion::PreviousWord);
            } else {
                self.edit(false, |editor| {
                    editor.action(font_system, Action::Backspace)
                });
            }
        }
        if pressed(KeyCode::Delete) {
            acted = true;
            if command {
                self.delete_word(font_system, Motion::NextWord);
            } else {
                self.edit(false, |editor| editor.action(font_system, Action::Delete));
            }
        }

        let moves = [
            (KeyCode::ArrowLeft, Motion::Left, Motion::LeftWord),
            (KeyCode::ArrowRight, Motion::Right, Motion::RightWord),
            (KeyCode::Home, Motion::Home, Motion::Home),
            (KeyCode::End, Motion::End, Motion::End),
        ];
        for (key, motion, word) in moves {
            if pressed(key) {
                self.motion(font_system, if command { word } else { motion }, shift);
                acted = true;
            }
        }
        acted
    }
}

#[cfg(test)]
mod tests {
    use concerto_ecs::{
        IntoSetConfig, IntoSystem, IntoSystemConfig, Schedule, System, World,
        entity::hierarchy::{ChildOf, Children},
        events::{event_channel::EventChannel, event_cursor::EventCursor},
        system::{executor::single_thread::SingleThreadedExecutor, schedule::CompiledSchedule},
    };
    use concerto_window::{
        clipboard::answer_paste_requests,
        input::{MouseButton, actions::ActionFired},
        plugin::Window,
    };
    use glam::Vec2;

    use super::*;
    use crate::{
        anchor::UIPanelStack,
        elements::prelude::*,
        focus::{FocusVisible, UIFocusGained, UIFocusLost, update_focus},
        interaction::{HoveredNode, Interactable, UIInputState, update_ui_interaction},
        node::{
            AlignItems, FlexDirection, UIBox, UILayout, UILayoutDiagnostics, UILayoutEngine,
            UITextMeasure, compute_ui_nodes, install_layout_listeners,
        },
        sets::UiSet,
        text::fonts::UIFonts,
        theme::UITheme,
    };

    #[derive(Debug, PartialEq)]
    struct Caret {
        cursor: usize,
        anchor: Option<usize>,
    }

    fn at(cursor: usize, anchor: Option<usize>) -> Caret {
        Caret { cursor, anchor }
    }

    struct Parts {
        selection: Entity,
        label: Entity,
        caret: Entity,
    }

    struct Fields {
        world: World,
        schedule: CompiledSchedule,
        root: Entity,
    }

    impl Fields {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(Window::new((800, 600), 1.0));
            world.insert_resource(UILayoutEngine::default());
            world.insert_resource(UILayoutDiagnostics::default());
            world.insert_resource(UIPanelStack::default());
            world.insert_resource(UITextMeasure::new(UIFonts::default().build_font_system()));
            world.insert_resource(UITheme::nocturne());
            world.insert_resource(Input::new());
            world.insert_resource(FocusedWidget::default());
            world.insert_resource(FocusVisible::default());
            world.insert_resource(UIInputState::default());
            world.insert_resource(WindowClipboard::default());
            world.insert_resource(EventChannel::<UITextInputChanged>::default());
            world.insert_resource(EventChannel::<UITextInputSubmitted>::default());
            world.insert_resource(EventChannel::<UITextInputCancelled>::default());
            world.insert_resource(EventChannel::<ClipboardPasted>::default());
            world.insert_resource(HoveredNode::default());
            world.insert_resource(EventChannel::<ActionFired>::default());
            world.insert_resource(EventChannel::<UIFocusGained>::default());
            world.insert_resource(EventChannel::<UIFocusLost>::default());
            install_layout_listeners(&mut world);
            let mut schedule = Schedule::new();
            schedule.configure_sets(
                (
                    UiSet::Input,
                    UiSet::Widgets,
                    UiSet::Setup,
                    UiSet::Project,
                    UiSet::Layout,
                )
                    .chain(),
            );
            schedule.add_system(
                (
                    update_ui_interaction,
                    update_focus.after(update_ui_interaction),
                )
                    .in_set(UiSet::Input),
            );
            schedule.add_system(update_text_inputs.in_set(UiSet::Widgets));
            schedule.add_system(setup_text_inputs.in_set(UiSet::Setup));
            schedule.add_system(project_text_inputs.in_set(UiSet::Project));
            schedule.add_system(compute_ui_nodes.in_set(UiSet::Layout));
            let schedule = schedule.compile::<SingleThreadedExecutor>(&mut world);
            let root = world.spawn(
                UINode::default()
                    .with_size(UIValue::Px(800.0), UIValue::Px(600.0))
                    .with_flex_direction(FlexDirection::Column)
                    .with_align_items(AlignItems::Start),
            );
            Self {
                world,
                schedule,
                root,
            }
        }

        fn spawn(&mut self, bundle: impl concerto_ecs::component::bundle::IntoBundle) -> Entity {
            let entity = self.world.spawn(bundle);
            self.world.insert(ChildOf::new(self.root), entity);
            entity
        }

        fn frame(&mut self) {
            self.schedule.run(&mut self.world);
            self.world.tick();
            self.world.get_resource_mut::<Input>().unwrap().update();
        }

        fn frames(&mut self, count: usize) {
            for _ in 0..count {
                self.frame();
            }
        }

        fn focus(&mut self, field: Option<Entity>) {
            **self.world.get_resource_mut::<FocusedWidget>().unwrap() = field;
        }

        fn key(&mut self, key: KeyCode) {
            let input = self.world.get_resource_mut::<Input>().unwrap();
            input.update_key_input(PhysicalKey::Code(key), true);
            self.frame();
            let input = self.world.get_resource_mut::<Input>().unwrap();
            input.update_key_input(PhysicalKey::Code(key), false);
        }

        fn keys(&mut self, keys: &[KeyCode]) {
            let input = self.world.get_resource_mut::<Input>().unwrap();
            for &key in keys {
                input.update_key_input(PhysicalKey::Code(key), true);
            }
            self.frame();
            let input = self.world.get_resource_mut::<Input>().unwrap();
            for &key in keys {
                input.update_key_input(PhysicalKey::Code(key), false);
            }
        }

        fn viewport(&self, field: Entity) -> Entity {
            self.children(field)[0]
        }

        fn scroll(&self, field: Entity) -> f32 {
            match self.get::<UINode>(self.label(field)).inset.left {
                UIValue::Auto => 0.0,
                UIValue::Px(left) => -left,
                other => panic!("the label is inset by {other:?}"),
            }
        }

        fn visible(&self, field: Entity) -> f32 {
            self.get::<UILayout>(self.viewport(field)).rect.size.x
        }

        fn line_width(&self, field: Entity) -> f32 {
            self.get::<UITextEditState>(field)
                .editor
                .with_buffer(|buffer| buffer.layout_runs().next().map_or(0.0, |run| run.line_w))
        }

        fn scroll_to_the_end(&self, field: Entity) -> f32 {
            (self.line_width(field) + CARET - self.visible(field)).ceil()
        }

        fn caret_is_inside(&self, field: Entity) -> bool {
            let Parts { caret, .. } = self.parts(field);
            let caret = self.get::<UILayout>(caret).rect;
            let field = self.get::<UILayout>(field).rect;
            caret.min.x >= field.min.x && caret.max().x <= field.max().x
        }

        fn long(&mut self, value: &str) -> Entity {
            let t = UITheme::nocturne();
            let field = self.spawn(t.text_field("").width(UIValue::Px(80.0)).value(value));
            self.frame();
            field
        }

        fn parts(&self, field: Entity) -> Parts {
            let viewport = self.children(self.viewport(field));
            Parts {
                selection: viewport[0],
                label: viewport[1],
                caret: self.children(field)[1],
            }
        }

        fn alpha(&self, quad: Entity) -> f32 {
            self.get::<UIMaterial>(quad).color.a
        }

        fn show_the_caret_for(&mut self, field: Entity, since: Duration) {
            self.world
                .get_component_for_entity_mut::<UITextEditState>(field)
                .unwrap()
                .blink_start = Instant::now() - since;
        }

        fn children(&self, entity: Entity) -> Vec<Entity> {
            self.world
                .get_component_for_entity::<Children>(entity)
                .map(|children| children.iter().copied().collect())
                .unwrap_or_default()
        }

        fn get<T: Component>(&self, entity: Entity) -> &T {
            self.world
                .get_component_for_entity::<T>(entity)
                .unwrap_or_else(|| panic!("{entity:?} has no {}", std::any::type_name::<T>()))
        }

        fn label(&self, field: Entity) -> Entity {
            self.children(self.viewport(field))[1]
        }

        fn type_text(&mut self, text: &str) {
            let input = self.world.get_resource_mut::<Input>().unwrap();
            for character in text.chars() {
                input.push_typed_char(character);
            }
            self.frame();
        }

        fn point(&mut self, at: Vec2) {
            let input = self.world.get_resource_mut::<Input>().unwrap();
            input.update_mouse_position(at.x as f64, at.y as f64);
        }

        fn hold(&mut self, at: Vec2) {
            self.point(at);
            let input = self.world.get_resource_mut::<Input>().unwrap();
            input.update_mouse_button(MouseButton::Left, true);
            self.frame();
        }

        fn drag(&mut self, at: Vec2) {
            self.point(at);
            self.frame();
        }

        fn release(&mut self) {
            let input = self.world.get_resource_mut::<Input>().unwrap();
            input.update_mouse_button(MouseButton::Left, false);
            self.frame();
        }

        fn caret(&self, field: Entity) -> Caret {
            let input = self.get::<UITextInput>(field);
            at(input.cursor, input.selection_anchor)
        }

        fn glyph(&self, field: Entity, index: usize) -> [f32; 2] {
            self.get::<UITextEditState>(field)
                .editor
                .with_buffer(|buffer| {
                    let run = buffer.layout_runs().next().unwrap();
                    let glyph = run
                        .glyphs
                        .iter()
                        .find(|glyph| glyph.start == index)
                        .unwrap();
                    [glyph.x, glyph.w]
                })
        }

        fn widest_glyph(&self, field: Entity) -> f32 {
            self.get::<UITextEditState>(field)
                .editor
                .with_buffer(|buffer| {
                    let run = buffer.layout_runs().next().unwrap();
                    run.glyphs.iter().map(|glyph| glyph.w).fold(0.0, f32::max)
                })
        }

        fn over_glyph(&self, field: Entity, index: usize) -> Vec2 {
            let [x, w] = self.glyph(field, index);
            let viewport = self.get::<UILayout>(self.viewport(field)).rect;
            viewport.min + Vec2::new(x + w * 0.25 - self.scroll(field), viewport.size.y / 2.0)
        }

        fn beside(&self, field: Entity, right: bool) -> Vec2 {
            let rect = self.get::<UILayout>(field).rect;
            let past = self.widest_glyph(field);
            let x = if right {
                rect.max().x + past
            } else {
                rect.min.x - past
            };
            Vec2::new(x, rect.min.y + rect.size.y / 2.0)
        }
    }

    #[test]
    fn a_long_value_and_its_selection_are_clipped_to_the_content_box() {
        let t = UITheme::nocturne();
        let mut fields = Fields::new();
        let field = fields.spawn(
            t.text_field("")
                .width(UIValue::Px(80.0))
                .value("a value much wider than eighty logical pixels"),
        );
        fields.frame();
        fields.focus(Some(field));
        fields.frames(3);

        let field_layout = fields.get::<UILayout>(field);
        let content = field_layout.content_rect;
        assert!(
            content.size.x < field_layout.rect.size.x,
            "the field has padding"
        );
        let Parts {
            selection, label, ..
        } = fields.parts(field);
        let label = fields.get::<UILayout>(label);
        let selection = fields.get::<UILayout>(selection);
        assert!(
            label.content_rect.size.x > content.size.x,
            "the label keeps the width of its text"
        );
        assert!(
            selection.rect.size.x > content.size.x,
            "focus selects the whole value"
        );
        for clip in [
            label.clip_rect.intersection(label.content_rect),
            selection.clip_rect.intersection(selection.rect),
        ] {
            assert!(clip.has_area(), "{clip:?}");
            assert!(
                clip.min.x >= content.min.x && clip.min.y >= content.min.y,
                "{clip:?} in {content:?}"
            );
            assert!(
                clip.max().x <= content.max().x && clip.max().y <= content.max().y,
                "{clip:?} in {content:?}"
            );
        }
    }

    const LONG: &str = "a value much wider than eighty logical pixels";

    #[test]
    fn typing_past_the_edge_scrolls_so_the_caret_stays_in_the_field() {
        let mut fields = Fields::new();
        let field = fields.long("abc");
        fields.focus(Some(field));
        fields.frames(2);
        fields.key(KeyCode::End);

        let Parts { caret, .. } = fields.parts(field);
        let mut overflowed = false;
        for _ in 0..20 {
            fields.type_text("w");
            assert!(fields.alpha(caret) > 0.0, "the caret stays drawn");
            if overflowed {
                assert!(
                    fields.caret_is_inside(field),
                    "the caret is inside the field"
                );
            }
            overflowed |= fields.scroll(field) > 0.0;
        }
        assert!(overflowed);
        fields.frame();

        let scroll = fields.scroll(field);
        assert!(scroll > 0.0, "the text scrolled");
        assert_eq!(scroll, scroll.round(), "by whole pixels");
        assert_eq!(scroll, fields.scroll_to_the_end(field));
        let label = fields.label(field);
        assert_eq!(fields.get::<UINode>(label).inset.left, UIValue::Px(-scroll));
        let viewport = fields.get::<UILayout>(fields.viewport(field)).rect;
        assert_eq!(
            fields.get::<UILayout>(label).rect.min.x,
            viewport.min.x - scroll
        );
        fields.show_the_caret_for(field, Duration::ZERO);
        fields.frame();
        let Parts { caret, .. } = fields.parts(field);
        assert!(fields.alpha(caret) > 0.0);
        assert!(fields.caret_is_inside(field));
    }

    #[test]
    fn home_and_end_scroll_to_either_end_of_the_text() {
        let mut fields = Fields::new();
        let field = fields.long(LONG);
        fields.focus(Some(field));
        fields.frames(2);

        fields.key(KeyCode::End);
        let end = fields.scroll_to_the_end(field);
        assert!(end > 0.0);
        assert_eq!(fields.scroll(field), end);
        fields.key(KeyCode::Home);
        assert_eq!(
            fields.get::<UINode>(fields.label(field)).inset.left,
            UIValue::Auto
        );
        fields.key(KeyCode::End);
        assert_eq!(fields.scroll(field), end);
    }

    #[test]
    fn the_caret_stays_visible_while_stepping_left_across_the_left_edge() {
        for step in [vec![KeyCode::ArrowLeft], vec![COMMAND, KeyCode::ArrowLeft]] {
            let mut fields = Fields::new();
            let field = fields.long(LONG);
            fields.focus(Some(field));
            fields.frames(2);
            fields.key(KeyCode::End);
            let end = fields.scroll(field);
            let fractional = fields
                .get::<UITextEditState>(field)
                .editor
                .with_buffer(|buffer| {
                    let run = buffer.layout_runs().next().unwrap();
                    run.glyphs
                        .iter()
                        .any(|glyph| glyph.x < end && glyph.x.fract() >= 0.5)
                });
            assert!(fractional, "some glyph past the left edge has x.5 or more");

            let Parts { caret, .. } = fields.parts(field);
            while fields.caret(field).cursor > 0 {
                fields.keys(&step);
                let at = fields.caret(field).cursor;
                assert!(
                    fields.alpha(caret) > 0.0,
                    "{step:?} to {at}: the caret shows"
                );
                let caret = fields.get::<UILayout>(caret).rect;
                let viewport = fields.get::<UILayout>(fields.viewport(field)).rect;
                assert!(
                    caret.min.x >= viewport.min.x && caret.max().x <= viewport.max().x,
                    "{step:?} to {at}: {caret:?} in {viewport:?}"
                );
            }
        }
    }

    #[test]
    fn a_press_on_a_scrolled_field_places_the_caret_on_the_glyph_under_the_pointer() {
        let mut fields = Fields::new();
        let field = fields.long(LONG);
        fields.focus(Some(field));
        fields.frames(2);
        fields.key(KeyCode::End);
        let scroll = fields.scroll(field);
        assert!(scroll > 0.0);

        let index = LONG.len() - 4;
        let point = fields.over_glyph(field, index);
        fields.hold(point);
        fields.release();
        assert_eq!(fields.caret(field), at(index, None));
        assert_eq!(fields.scroll(field), scroll);
    }

    #[test]
    fn a_press_and_drag_on_an_unfocused_long_field_selects_from_the_pressed_glyph() {
        let mut fields = Fields::new();
        let field = fields.long(LONG);
        fields.focus(Some(field));
        fields.frames(2);
        fields.focus(None);
        fields.frames(2);
        let from = fields.over_glyph(field, 2);
        let to = fields.over_glyph(field, 8);

        fields.hold(from);
        fields.drag(to);
        assert_eq!(fields.caret(field), at(8, Some(2)));
        assert_eq!(fields.scroll(field), 0.0);
        let right = fields.beside(field, true);
        fields.drag(right);
        fields.frames(3);
        let Caret { cursor, anchor } = fields.caret(field);
        assert_eq!(anchor, Some(2), "the selection starts at the pressed glyph");
        assert!(cursor > 8);
        assert!(fields.scroll(field) > 0.0);
        fields.release();
    }

    #[test]
    fn the_caret_and_selection_sit_on_the_glyphs_they_mark() {
        let t = UITheme::nocturne();
        let mut fields = Fields::new();
        fields.spawn(t.text_field("above"));
        let field = fields.spawn(
            t.text_field("")
                .width(UIValue::Px(300.0))
                .value("hello world"),
        );
        fields.frame();
        fields.focus(Some(field));
        fields.frames(2);
        {
            let input = fields
                .world
                .get_component_for_entity_mut::<UITextInput>(field)
                .unwrap();
            input.cursor = 7;
            input.selection_anchor = Some(2);
        }
        fields.frames(3);

        let Parts {
            selection,
            label,
            caret,
        } = fields.parts(field);
        let offset =
            fields.get::<UILayout>(label).content_rect.min - fields.get::<UILayout>(field).rect.min;
        assert!(offset.x > 0.0 && offset.y > 0.0, "{offset:?}");
        let in_viewport = fields.get::<UILayout>(label).content_rect.min
            - fields.get::<UILayout>(fields.viewport(field)).rect.min;
        struct Marks {
            left: f32,
            width: f32,
            glyph: f32,
        }
        let marks = fields
            .get::<UITextEditState>(field)
            .editor
            .with_buffer(|buffer| {
                let run = buffer.layout_runs().next().unwrap();
                let highlight = run
                    .highlight(Cursor::new(0, 2), Cursor::new(0, 7))
                    .next()
                    .unwrap();
                let glyph = run.glyphs.iter().find(|glyph| glyph.start == 7).unwrap();
                Marks {
                    left: highlight.0,
                    width: highlight.1,
                    glyph: glyph.x,
                }
            });

        let node = fields.get::<UINode>(selection);
        assert_eq!(node.inset.left, UIValue::Px(in_viewport.x + marks.left));
        assert_eq!(node.inset.top, UIValue::Px(in_viewport.y));
        assert_eq!(node.width, UIValue::Px(marks.width));
        let node = fields.get::<UINode>(caret);
        assert_eq!(node.inset.left, UIValue::Px(offset.x + marks.glyph));
        assert_eq!(node.inset.top, UIValue::Px(offset.y));

        let text_min = fields.get::<UILayout>(label).content_rect.min;
        let drawn = fields.get::<UILayout>(caret).rect.min;
        assert_eq!(
            drawn,
            Vec2::new((text_min.x + marks.glyph).round(), text_min.y),
            "Taffy rounds the insets to whole logical pixels"
        );
        let drawn = fields.get::<UILayout>(selection).rect;
        assert_eq!(drawn.min.x, (text_min.x + marks.left).round());
        assert!((drawn.size.x - marks.width).abs() <= 1.0, "{drawn:?}");

        assert_eq!(
            fields.get::<UIMaterial>(selection).color,
            t.text_selection.to_linear()
        );
    }

    #[test]
    fn the_caret_blinks_by_alpha_and_a_keystroke_shows_it_again() {
        let t = UITheme::nocturne();
        let mut fields = Fields::new();
        let field = fields.spawn(t.text_field("").value("abc"));
        fields.frame();
        fields.focus(Some(field));
        fields.frames(2);
        let Parts { caret, .. } = fields.parts(field);
        fields.show_the_caret_for(field, Duration::ZERO);
        fields.frame();
        assert_eq!(fields.get::<UIMaterial>(caret).color, t.caret.to_linear());
        let visible = fields.get::<UINode>(caret).visible;

        fields.show_the_caret_for(field, Duration::from_millis(795));
        fields.frame();
        assert_eq!(fields.alpha(caret), 0.0);
        assert_eq!(fields.get::<UINode>(caret).visible, visible);

        fields.key(KeyCode::ArrowLeft);
        assert_eq!(fields.get::<UIMaterial>(caret).color, t.caret.to_linear());
    }

    #[test]
    fn an_unfocused_field_hides_its_caret_and_selection() {
        let t = UITheme::nocturne();
        let mut fields = Fields::new();
        let field = fields.spawn(t.text_field("").value("abc"));
        fields.frames(2);
        let Parts {
            selection, caret, ..
        } = fields.parts(field);
        assert_eq!(fields.alpha(selection), 0.0);
        assert_eq!(fields.alpha(caret), 0.0);

        fields.focus(Some(field));
        fields.frames(2);
        fields.show_the_caret_for(field, Duration::ZERO);
        fields.frame();
        assert!(fields.alpha(selection) > 0.0, "focus selects everything");
        assert!(fields.alpha(caret) > 0.0);

        fields.focus(None);
        fields.frame();
        assert_eq!(fields.alpha(selection), 0.0);
        assert_eq!(fields.alpha(caret), 0.0);
    }

    const COMMAND: KeyCode = KeyCode::ControlLeft;
    const SHIFT: KeyCode = KeyCode::ShiftLeft;
    const SCALE: f32 = 1.5;
    const LABEL: Vec2 = Vec2::new(40.0, 20.0);

    fn layout(min: Vec2, size: Vec2) -> UILayout {
        let rect = UIBox { min, size };
        UILayout {
            rect,
            content_rect: rect,
            clip_rect: rect,
            paint_order: 0,
        }
    }

    struct Editing {
        world: World,
        systems: Vec<Box<dyn System<In = ()>>>,
    }

    impl Editing {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(Window::new((1200, 900), SCALE as f64));
            world.insert_resource(FocusedWidget::default());
            world.insert_resource(FocusVisible::default());
            world.insert_resource(HoveredNode::default());
            world.insert_resource(UIInputState::default());
            world.insert_resource(Input::new());
            world.insert_resource(WindowClipboard::default());
            world.insert_resource(UITextMeasure::new(UIFonts::default().build_font_system()));
            world.insert_resource(UITheme::nocturne());
            world.insert_resource(EventChannel::<UITextInputChanged>::default());
            world.insert_resource(EventChannel::<UITextInputSubmitted>::default());
            world.insert_resource(EventChannel::<UITextInputCancelled>::default());
            world.insert_resource(EventChannel::<ClipboardPasted>::default());
            world.insert_resource(EventChannel::<ActionFired>::default());
            world.insert_resource(EventChannel::<UIFocusGained>::default());
            world.insert_resource(EventChannel::<UIFocusLost>::default());
            let mut systems: Vec<Box<dyn System<In = ()>>> = vec![
                Box::new(update_ui_interaction.into_system()),
                Box::new(answer_paste_requests.into_system()),
                Box::new(update_focus.into_system()),
                Box::new(update_text_inputs.into_system()),
                Box::new(project_text_inputs.into_system()),
            ];
            for system in &mut systems {
                system.initialize(&mut world);
            }
            Self { world, systems }
        }

        fn field(&mut self, value: &str, cursor: usize, anchor: Option<usize>) -> Entity {
            let mut input = UITextInput::new("");
            input.value = value.into();
            input.cursor = cursor;
            input.selection_anchor = anchor;
            self.world.spawn(input)
        }

        fn focused(&mut self, value: &str, cursor: usize, anchor: Option<usize>) -> Entity {
            let field = self.field(value, 0, None);
            self.focus(Some(field));
            self.frame();
            self.set_caret(field, cursor, anchor);
            field
        }

        fn input_of(&mut self, field: Entity) -> &mut UITextInput {
            self.world
                .get_component_for_entity_mut::<UITextInput>(field)
                .unwrap()
        }

        fn set_caret(&mut self, field: Entity, cursor: usize, anchor: Option<usize>) {
            let input = self.input_of(field);
            input.cursor = cursor;
            input.selection_anchor = anchor;
        }

        fn focus(&mut self, field: Option<Entity>) {
            **self.world.get_resource_mut::<FocusedWidget>().unwrap() = field;
        }

        fn focused_widget(&self) -> Option<Entity> {
            **self.world.get_resource::<FocusedWidget>().unwrap()
        }

        fn paste(&mut self, text: &str) {
            self.world
                .get_resource_mut::<EventChannel<ClipboardPasted>>()
                .unwrap()
                .push_event(ClipboardPasted(text.into()));
        }

        fn input(&mut self) -> &mut Input {
            self.world.get_resource_mut::<Input>().unwrap()
        }

        fn frame(&mut self) {
            for system in &mut self.systems {
                system.run_and_apply((), &mut self.world);
            }
            self.input().update();
        }

        fn keys(&mut self, keys: &[KeyCode]) {
            for &key in keys {
                self.input().update_key_input(PhysicalKey::Code(key), true);
            }
            self.frame();
            for &key in keys {
                self.input().update_key_input(PhysicalKey::Code(key), false);
            }
        }

        fn type_text(&mut self, text: &str) {
            for character in text.chars() {
                self.input().push_typed_char(character);
            }
            self.frame();
        }

        fn laid_out(&mut self, value: &str) -> Entity {
            let label = self.world.spawn((
                UIText {
                    text: value.into(),
                    wrap: false,
                    ..UIText::default()
                },
                layout(LABEL, Vec2::new(300.0, 18.0)),
                UINode::default(),
            ));
            let quad = || (UINode::default(), UIMaterial::flat(Color::TRANSPARENT));
            let viewport = self.world.spawn(layout(LABEL, Vec2::new(300.0, 18.0)));
            let selection = self.world.spawn(quad());
            let caret = self.world.spawn(quad());
            let mut input = UITextInput::new("");
            input.value = value.into();
            self.world.spawn((
                input,
                UITextInputParts {
                    viewport,
                    selection,
                    label,
                    caret,
                    text_color: UITheme::nocturne().text,
                },
                layout(LABEL - Vec2::new(6.0, 4.0), Vec2::new(312.0, 26.0)),
                Interactable,
            ))
        }

        fn glyph(&self, field: Entity, index: usize) -> [f32; 2] {
            self.world
                .get_component_for_entity::<UITextEditState>(field)
                .expect("the field has been focused")
                .editor
                .with_buffer(|buffer| {
                    let run = buffer.layout_runs().next().unwrap();
                    let glyph = run
                        .glyphs
                        .iter()
                        .find(|glyph| glyph.start == index)
                        .unwrap();
                    [glyph.x, glyph.w]
                })
        }

        fn x_of(&self, field: Entity, index: usize) -> f32 {
            let [x, w] = self.glyph(field, index);
            x + w * 0.25
        }

        fn point(&mut self, x: f32) {
            let at = (LABEL + Vec2::new(x, 9.0)) * SCALE;
            self.input().update_mouse_position(at.x as f64, at.y as f64);
        }

        fn hold(&mut self, x: f32) {
            self.point(x);
            self.input().update_mouse_button(MouseButton::Left, true);
            self.frame();
        }

        fn drag(&mut self, x: f32) {
            self.point(x);
            self.frame();
        }

        fn release(&mut self) {
            self.input().update_mouse_button(MouseButton::Left, false);
            self.frame();
        }

        fn click(&mut self, x: f32) {
            self.hold(x);
            self.release();
        }

        fn shift_click(&mut self, x: f32) {
            self.input()
                .update_key_input(PhysicalKey::Code(SHIFT), true);
            self.click(x);
            self.input()
                .update_key_input(PhysicalKey::Code(SHIFT), false);
        }

        fn let_the_last_press_age(&mut self, field: Entity) {
            let state = self
                .world
                .get_component_for_entity_mut::<UITextEditState>(field)
                .unwrap();
            state.press_time = state.press_time.map(|at| at - DOUBLE_CLICK);
        }

        fn selection(&self, field: Entity) -> Option<[usize; 2]> {
            let Caret { cursor, anchor } = self.caret(field);
            anchor.map(|anchor| [anchor.min(cursor), anchor.max(cursor)])
        }

        fn value(&self, field: Entity) -> &str {
            &self
                .world
                .get_component_for_entity::<UITextInput>(field)
                .unwrap()
                .value
        }

        fn caret(&self, field: Entity) -> Caret {
            let input = self
                .world
                .get_component_for_entity::<UITextInput>(field)
                .unwrap();
            at(input.cursor, input.selection_anchor)
        }

        fn changes(&self) -> usize {
            self.world
                .get_resource::<EventChannel<UITextInputChanged>>()
                .unwrap()
                .len()
        }
    }

    #[test]
    fn a_paste_lands_in_the_focused_field_only() {
        struct Case {
            value: &'static str,
            cursor: usize,
            anchor: Option<usize>,
            focused: bool,
            pasted: &'static str,
            after: &'static str,
            cursor_after: usize,
            anchor_after: Option<usize>,
        }
        for case in [
            Case {
                value: "ab",
                cursor: 1,
                anchor: None,
                focused: true,
                pasted: "x\ny\r\nz",
                after: "ax y zb",
                cursor_after: 6,
                anchor_after: None,
            },
            Case {
                value: "abcd",
                cursor: 3,
                anchor: Some(1),
                focused: true,
                pasted: "X",
                after: "aXd",
                cursor_after: 2,
                anchor_after: None,
            },
            Case {
                value: "abc",
                cursor: 3,
                anchor: Some(0),
                focused: true,
                pasted: "",
                after: "abc",
                cursor_after: 3,
                anchor_after: Some(0),
            },
            Case {
                value: "ab",
                cursor: 1,
                anchor: None,
                focused: false,
                pasted: "x",
                after: "ab",
                cursor_after: 1,
                anchor_after: None,
            },
        ] {
            let mut editing = Editing::new();
            let other = editing.field("other", 0, None);
            let field = if case.focused {
                editing.focused(case.value, case.cursor, case.anchor)
            } else {
                editing.field(case.value, case.cursor, case.anchor)
            };
            editing.paste(case.pasted);
            editing.frame();

            assert_eq!(editing.value(field), case.after, "{:?}", case.pasted);
            assert_eq!(
                editing.caret(field),
                at(case.cursor_after, case.anchor_after),
                "{:?}",
                case.pasted
            );
            assert_eq!(editing.value(other), "other");
            if !case.focused {
                editing.focus(Some(field));
                editing.frame();
                assert_eq!(
                    editing.value(field),
                    case.value,
                    "a dropped paste stays dropped"
                );
            }
            if case.after != case.value {
                editing.keys(&[COMMAND, KeyCode::KeyZ]);
                assert_eq!(editing.value(field), case.value, "undo takes a paste back");
            }
        }
    }

    #[test]
    fn command_v_pastes_the_clipboard_on_a_later_frame() {
        let mut editing = Editing::new();
        let field = editing.field("", 0, None);
        editing.focus(Some(field));
        editing
            .world
            .get_resource_mut::<WindowClipboard>()
            .unwrap()
            .write("copied");
        editing.keys(&[COMMAND, KeyCode::KeyV]);
        assert_eq!(editing.value(field), "");

        editing.frame();
        assert_eq!(editing.value(field), "copied");
        editing.frame();
        assert_eq!(editing.value(field), "copied");
    }

    #[test]
    fn caret_keys_move_by_character_word_or_end_and_shift_extends_the_selection() {
        struct Move {
            keys: &'static [KeyCode],
            cursor: usize,
            anchor: Option<usize>,
        }
        struct Case {
            value: &'static str,
            cursor: usize,
            moves: &'static [Move],
        }
        const RIGHT: KeyCode = KeyCode::ArrowRight;
        const LEFT: KeyCode = KeyCode::ArrowLeft;
        for case in [
            Case {
                value: "aé東",
                cursor: 1,
                moves: &[
                    Move {
                        keys: &[RIGHT],
                        cursor: 3,
                        anchor: None,
                    },
                    Move {
                        keys: &[SHIFT, RIGHT],
                        cursor: 6,
                        anchor: Some(3),
                    },
                    Move {
                        keys: &[SHIFT, LEFT],
                        cursor: 3,
                        anchor: None,
                    },
                    Move {
                        keys: &[SHIFT, LEFT],
                        cursor: 1,
                        anchor: Some(3),
                    },
                    Move {
                        keys: &[LEFT],
                        cursor: 0,
                        anchor: None,
                    },
                    Move {
                        keys: &[LEFT],
                        cursor: 0,
                        anchor: None,
                    },
                ],
            },
            Case {
                value: "hello big world",
                cursor: 0,
                moves: &[
                    Move {
                        keys: &[COMMAND, RIGHT],
                        cursor: 5,
                        anchor: None,
                    },
                    Move {
                        keys: &[COMMAND, RIGHT],
                        cursor: 9,
                        anchor: None,
                    },
                    Move {
                        keys: &[COMMAND, SHIFT, LEFT],
                        cursor: 6,
                        anchor: Some(9),
                    },
                    Move {
                        keys: &[COMMAND, LEFT],
                        cursor: 0,
                        anchor: None,
                    },
                ],
            },
            Case {
                value: "abc",
                cursor: 1,
                moves: &[
                    Move {
                        keys: &[KeyCode::End],
                        cursor: 3,
                        anchor: None,
                    },
                    Move {
                        keys: &[SHIFT, KeyCode::Home],
                        cursor: 0,
                        anchor: Some(3),
                    },
                    Move {
                        keys: &[KeyCode::Home],
                        cursor: 0,
                        anchor: None,
                    },
                    Move {
                        keys: &[SHIFT, KeyCode::End],
                        cursor: 3,
                        anchor: Some(0),
                    },
                    Move {
                        keys: &[COMMAND, KeyCode::KeyA],
                        cursor: 3,
                        anchor: Some(0),
                    },
                ],
            },
        ] {
            let mut editing = Editing::new();
            let field = editing.focused(case.value, case.cursor, None);
            let changes = editing.changes();
            for (index, step) in case.moves.iter().enumerate() {
                editing.keys(step.keys);
                assert_eq!(
                    editing.caret(field),
                    at(step.cursor, step.anchor),
                    "{} move {index}",
                    case.value
                );
            }
            assert_eq!(
                editing.changes(),
                changes,
                "moving the caret changes no value"
            );
        }
    }

    #[test]
    fn deleting_removes_the_selection_or_else_a_character_or_a_word() {
        struct Case {
            value: &'static str,
            cursor: usize,
            anchor: Option<usize>,
            keys: &'static [KeyCode],
            after: &'static str,
            cursor_after: usize,
        }
        const BACK: KeyCode = KeyCode::Backspace;
        const DELETE: KeyCode = KeyCode::Delete;
        let case = |value, cursor, anchor, keys, after, cursor_after| Case {
            value,
            cursor,
            anchor,
            keys,
            after,
            cursor_after,
        };
        for case in [
            case("abcd", 2, None, &[BACK], "acd", 1),
            case("acd", 1, None, &[DELETE], "ad", 1),
            case("aé東x", 6, None, &[BACK], "aéx", 3),
            case("aéx", 1, Some(4), &[DELETE], "a", 1),
            case("a", 1, Some(0), &[BACK], "", 0),
            case("", 0, None, &[BACK], "", 0),
            case("", 0, None, &[DELETE], "", 0),
            case(
                "hello big world",
                9,
                None,
                &[COMMAND, BACK],
                "hello  world",
                6,
            ),
            case("hello  world", 6, None, &[COMMAND, DELETE], "hello ", 6),
            case("hello ", 0, Some(2), &[COMMAND, DELETE], "llo ", 0),
            case("llo ", 4, Some(3), &[COMMAND, BACK], "llo", 3),
        ] {
            let mut editing = Editing::new();
            let field = editing.focused(case.value, case.cursor, case.anchor);
            let changes = editing.changes();

            editing.keys(case.keys);

            let what = format!("{:?} {:?}", case.value, case.keys);
            assert_eq!(editing.value(field), case.after, "{what}");
            assert_eq!(editing.caret(field), at(case.cursor_after, None), "{what}");
            assert_eq!(
                editing.changes() - changes,
                usize::from(case.after != case.value),
                "{what}: one change for a deletion, none when nothing is left"
            );
        }
    }

    #[test]
    fn copy_and_cut_put_the_selection_on_the_clipboard() {
        let mut editing = Editing::new();
        let field = editing.focused("abc", 3, Some(1));

        editing.keys(&[COMMAND, KeyCode::KeyC]);
        assert_eq!(editing.value(field), "abc");
        editing.keys(&[KeyCode::End]);
        editing.keys(&[COMMAND, KeyCode::KeyV]);
        editing.frame();
        assert_eq!(editing.value(field), "abcbc");

        editing.set_caret(field, 5, Some(3));
        editing.keys(&[COMMAND, KeyCode::KeyX]);
        assert_eq!(editing.value(field), "abc");
        assert_eq!(editing.caret(field), at(3, None));
        editing.keys(&[KeyCode::Home]);
        editing.keys(&[COMMAND, KeyCode::KeyV]);
        editing.frame();
        assert_eq!(editing.value(field), "bcabc");
    }

    #[test]
    fn undo_takes_back_a_typed_run_in_one_step_and_redo_restores_it() {
        let mut editing = Editing::new();
        let field = editing.focused("", 0, None);
        editing.type_text("ab");
        editing.type_text("c");
        editing.keys(&[KeyCode::Backspace]);
        assert_eq!(editing.value(field), "ab");

        editing.keys(&[COMMAND, KeyCode::KeyZ]);
        assert_eq!(editing.value(field), "abc");
        assert_eq!(editing.caret(field), at(3, None));
        editing.keys(&[COMMAND, KeyCode::KeyZ]);
        assert_eq!(editing.value(field), "");
        assert_eq!(editing.caret(field), at(0, None));
        editing.keys(&[COMMAND, KeyCode::KeyZ]);
        assert_eq!(editing.value(field), "");

        editing.keys(&[COMMAND, KeyCode::KeyY]);
        assert_eq!(editing.value(field), "abc");
        assert_eq!(editing.caret(field), at(3, None));
        editing.keys(&[COMMAND, SHIFT, KeyCode::KeyZ]);
        assert_eq!(editing.value(field), "ab");
        editing.keys(&[COMMAND, KeyCode::KeyY]);
        assert_eq!(editing.value(field), "ab");

        editing.keys(&[COMMAND, KeyCode::KeyZ]);
        editing.type_text("!");
        editing.keys(&[COMMAND, KeyCode::KeyY]);
        assert_eq!(editing.value(field), "abc!", "a new edit clears redo");
    }

    #[test]
    fn a_press_places_the_caret_and_a_shift_press_extends_the_selection() {
        let mut editing = Editing::new();
        let field = editing.laid_out("hello world");
        editing.click(0.0);
        editing.let_the_last_press_age(field);

        let x = editing.x_of(field, 6);
        editing.click(x);
        assert_eq!(editing.caret(field), at(6, None));
        editing.let_the_last_press_age(field);

        let x = editing.x_of(field, 2);
        editing.shift_click(x);
        assert_eq!(editing.caret(field), at(2, Some(6)));
        editing.let_the_last_press_age(field);

        let x = editing.x_of(field, 9);
        editing.shift_click(x);
        assert_eq!(editing.caret(field), at(9, Some(6)));
    }

    #[test]
    fn a_double_press_selects_a_word_that_survives_the_next_frame() {
        let mut editing = Editing::new();
        let field = editing.laid_out("hello big world");
        editing.click(0.0);
        editing.let_the_last_press_age(field);
        let x = editing.x_of(field, 7);

        editing.click(x);
        assert_eq!(editing.caret(field), at(7, None));
        editing.click(x);
        assert_eq!(editing.selection(field), Some([6, 9]));
        editing.frame();
        editing.frame();
        assert_eq!(editing.selection(field), Some([6, 9]));

        editing.type_text("small");
        assert_eq!(editing.value(field), "hello small world");
    }

    #[test]
    fn dragging_after_a_double_press_extends_by_whole_words() {
        let mut editing = Editing::new();
        let field = editing.laid_out("hello big world");
        editing.click(0.0);
        editing.let_the_last_press_age(field);
        let x = editing.x_of(field, 7);

        editing.click(x);
        editing.hold(x);
        assert_eq!(editing.selection(field), Some([6, 9]));

        editing.drag(editing.x_of(field, 13));
        assert_eq!(editing.caret(field), at(15, Some(6)));
        editing.drag(editing.x_of(field, 1));
        assert_eq!(editing.caret(field), at(0, Some(9)));
        editing.drag(editing.x_of(field, 7));
        assert_eq!(editing.caret(field), at(9, Some(6)));
        editing.release();
        assert_eq!(editing.caret(field), at(9, Some(6)));
    }

    #[test]
    fn presses_inside_the_double_click_window_count_up_to_three() {
        let start = Instant::now();
        let soon = DOUBLE_CLICK / 2;
        assert_eq!(count_press(None, 0, start), 1);
        assert_eq!(count_press(Some(start), 1, start + soon), 2);
        assert_eq!(count_press(Some(start), 2, start + soon), 3);
        assert_eq!(count_press(Some(start), 3, start + soon), 3);
        assert_eq!(count_press(Some(start), 1, start + DOUBLE_CLICK), 1);
        assert_eq!(count_press(Some(start), 2, start + DOUBLE_CLICK * 2), 1);
    }

    #[test]
    fn enter_submits_and_escape_cancels_and_drops_focus() {
        let mut editing = Editing::new();
        let field = editing.focused("abc", 3, None);

        editing.keys(&[KeyCode::Enter]);
        editing.keys(&[KeyCode::NumpadEnter]);
        let submitted = editing
            .world
            .get_resource::<EventChannel<UITextInputSubmitted>>()
            .unwrap()
            .read_from(&mut EventCursor::default())
            .map(|event| {
                assert_eq!(event.entity, field);
                event.value.clone()
            })
            .collect::<Vec<_>>();
        assert_eq!(submitted, ["abc", "abc"]);
        assert_eq!(editing.focused_widget(), Some(field));

        editing.keys(&[KeyCode::Escape]);
        let cancelled = editing
            .world
            .get_resource::<EventChannel<UITextInputCancelled>>()
            .unwrap()
            .len();
        assert_eq!(cancelled, 1);
        assert_eq!(editing.focused_widget(), None);
        assert_eq!(editing.value(field), "abc");
    }
}

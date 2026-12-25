//! The terminal grid as one gpui Element. Prepaint takes the Term's lock once,
//! resizes it (and has the session's PTY told) to the cells that fit, copies
//! the visible cells out with their colors resolved, and lets go; everything
//! after works on the copy: background quads merged across neighboring rows,
//! box drawing and block elements as geometry (boxdraw.rs), and the glyphs.
//! Each row is shaped once (layout_line, with font runs only for bold and
//! italic, so a row whose colors change but text does not hits gpui's line
//! cache), and every glyph is painted on its own cell in its own color.

use super::TermPane;
#[cfg(feature = "shots")]
use super::bench::frames;
use super::boxdraw::{self, Prim};
use super::colors::{self, ForegroundContrast, Rgb24, TermPalette};
use super::io::{Io, PtySize};
use super::parser::Shared;
use crate::font::FAMILY;
use crate::selector::Selector;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as GridPoint};
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::prelude::{ParentElement, Styled};
use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Corners, CursorStyle, DispatchPhase, ElementId, ElementInputHandler, Entity,
    FocusHandle, Font, FontId, FontStyle, FontWeight, GlobalElementId, GlyphId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent, Style,
    TextRun, UnderlineStyle, Window, fill, font, outline, point, px, quad, relative, size,
};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

/// The cell grid's geometry as last laid out, for mouse hit-testing and the
/// IME's candidate window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Geom {
    pub origin: Point<Pixels>,
    pub cell_w: Pixels,
    pub line_h: Pixels,
    pub cols: usize,
    pub rows: usize,
    /// The cursor's cell in the viewport, if it is in view.
    pub cursor: Option<(usize, usize)>,
    pub scale: f32,
}

impl Geom {
    pub(super) fn link_preview_size(&self, row: usize) -> (usize, usize) {
        // Leave room for the strip's padding and border and space above
        // or below the pointer so the strip does not cover the link.
        let frame_cols = (px(10.) / self.cell_w).ceil() as usize;
        let below = self.rows.saturating_sub(row + 1);
        (self.cols.saturating_sub(frame_cols).max(1), row.max(below).saturating_sub(1).max(1))
    }

    /// The size the session's PTY is told: cells, and the grid's size in
    /// device pixels, from the exact scaled cell metrics, rounded per cell
    /// (what TIOCSWINSZ's pixel fields carry; ConPTY takes cells only).
    pub fn pty_size(&self) -> PtySize {
        pty_size(self.cols, self.rows, self.cell_w, self.line_h, self.scale)
    }

    pub fn link_cell(&self, pos: Point<Pixels>) -> Option<(usize, usize)> {
        let x = (pos.x - self.origin.x) / self.cell_w;
        let y = (pos.y - self.origin.y) / self.line_h;
        (x >= 0. && y >= 0. && x < self.cols as f32 && y < self.rows as f32).then_some((x as usize, y as usize))
    }
}

pub fn pty_size(cols: usize, rows: usize, cell_w: Pixels, line_h: Pixels, scale: f32) -> PtySize {
    let cell_w = (cell_w.as_f32() * scale).round() as u32;
    let cell_h = (line_h.as_f32() * scale).round() as u32;
    let clamp = |v: u32| v.min(u16::MAX as u32) as u16;
    PtySize { cols: clamp(cols as u32), rows: clamp(rows as u32), width: clamp(cols as u32 * cell_w), height: clamp(rows as u32 * cell_h) }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Metrics {
    pub font_size: Pixels,
    pub scale: f32,
    pub cell_w: Pixels,
    pub line_h: Pixels,
    pub ascent: Pixels,
    pub descent: Pixels,
}

/// Cell metrics from the font: the advance of 'm' and ascent plus descent,
/// the line rounded up to whole device pixels.
pub fn metrics(window: &Window, font_size: Pixels) -> Metrics {
    let ts = window.text_system();
    let id = ts.resolve_font(&font(FAMILY));
    let scale = window.scale_factor();
    let mut cell_w = ts.advance(id, font_size, 'm').map(|s| s.width).unwrap_or(px(0.));
    let ascent = ts.ascent(id, font_size);
    // Font metrics give the descent below the baseline as a negative number.
    let descent = ts.descent(id, font_size).abs();
    // The test platform's text system has no real metrics.
    if cell_w.as_f32().is_nan() || cell_w.as_f32() <= 0.5 {
        cell_w = font_size * 0.6;
    }
    let mut line = (ascent + descent).as_f32();
    if line.is_nan() || line <= 1.0 {
        line = font_size.as_f32() * 1.3;
    }
    let line_h = px((line * scale).ceil() / scale);
    Metrics { font_size, scale, cell_w, line_h, ascent, descent }
}

#[derive(Clone, Copy, PartialEq)]
struct SCell {
    c: char,
    fg: Rgb24,
    bg: Rgb24,
    base_bg: Rgb24,
    ul: Rgb24,
    flags: Flags,
}

#[derive(PartialEq)]
struct Snap {
    cols: usize,
    rows: usize,
    cells: Vec<SCell>,
    /// Combining marks by cell index.
    zerowidth: Vec<(usize, Vec<char>)>,
    cursor: Option<(usize, usize, CursorShape)>,
    cursor_color: Rgb24,
    default_bg: Rgb24,
    default_fg: Rgb24,
    round_backgrounds: bool,
    edge_above: Option<Vec<Range<usize>>>,
    edge_below: Option<Vec<Range<usize>>>,
    overlays: Vec<(usize, Range<usize>, Rgb24)>,
}

struct BackgroundRun {
    cols: Range<usize>,
    color: Rgb24,
    first_row: usize,
    /// Cells available for rounding at the left and right ends of an edge
    /// before a non-default background in a neighboring row meets it.
    top: [usize; 2],
    bottom: [usize; 2],
    joined: bool,
    continued: bool,
}

impl BackgroundRun {
    fn new(cols: Range<usize>, color: Rgb24, row: usize) -> Self {
        let edge = [cols.len(); 2];
        Self { cols, color, first_row: row, top: edge, bottom: edge, joined: false, continued: false }
    }

    fn clip_sides(&mut self, occupied: [bool; 2]) {
        for (i, occupied) in occupied.into_iter().enumerate() {
            if occupied {
                self.top[i] = 0;
                self.bottom[i] = 0;
            }
        }
    }

    fn paint_quad(&self, end_row: usize, radius: Pixels, x: impl Fn(usize) -> f32, y: impl Fn(usize) -> f32) -> gpui::PaintQuad {
        let Range { start, end } = self.cols;
        let bounds = Bounds::from_corners(point(px(x(start)), px(y(self.first_row))), point(px(x(end)), px(y(end_row))));
        if !self.joined {
            return fill(bounds, hsla(self.color));
        }
        let radius = radius.min(bounds.size.width / 2.).min(bounds.size.height / 2.);
        let left = |room| radius.min(px(x(start + room) - x(start)));
        let right = |room| radius.min(px(x(end) - x(end - room)));
        let radii = Corners {
            top_left: left(self.top[0]),
            top_right: right(self.top[1]),
            bottom_left: left(self.bottom[0]),
            bottom_right: right(self.bottom[1]),
        };
        quad(bounds, radii, hsla(self.color), 0., gpui::transparent_black(), BorderStyle::Solid)
    }
}

/// Both rows are in column order. Each overlapping pair of runs is visited
/// once. Equal spans continue one quad. At a step, only the part that sticks
/// out can have a rounded corner without cutting into the shared edge.
fn join_backgrounds(above: &mut [BackgroundRun], below: &mut [BackgroundRun]) {
    let (mut a, mut b) = (0, 0);
    while let (Some(upper), Some(lower)) = (above.get_mut(a), below.get_mut(b)) {
        let left = upper.cols.start.max(lower.cols.start);
        let right = upper.cols.end.min(lower.cols.end);
        if left < right {
            lower.joined = true;
            upper.joined = true;
            if upper.cols == lower.cols && upper.color == lower.color {
                lower.first_row = upper.first_row;
                lower.top = upper.top;
                upper.continued = true;
            } else {
                clip_edge(&upper.cols, &mut upper.bottom, left..right);
                clip_edge(&lower.cols, &mut lower.top, left..right);
            }
        }
        if upper.cols.end <= lower.cols.end {
            a += 1;
        }
        if lower.cols.end <= upper.cols.end {
            b += 1;
        }
    }
}

fn clip_edge(run: &Range<usize>, edge: &mut [usize; 2], overlap: Range<usize>) {
    edge[0] = edge[0].min(overlap.start - run.start);
    edge[1] = edge[1].min(run.end - overlap.end);
}

fn clip_viewport_edge(runs: &mut [BackgroundRun], occupied: Option<&[Range<usize>]>, top: bool) {
    let Some(occupied) = occupied else {
        // No neighboring grid row. The border is square and does not join a block.
        for run in runs {
            *if top { &mut run.top } else { &mut run.bottom } = [0; 2];
        }
        return;
    };
    let mut i = 0;
    for run in runs {
        while let Some(other) = occupied.get(i).filter(|other| other.start < run.cols.end) {
            let left = run.cols.start.max(other.start);
            let right = run.cols.end.min(other.end);
            if left < right {
                run.joined = true;
                clip_edge(&run.cols, if top { &mut run.top } else { &mut run.bottom }, left..right);
            }
            if other.end > run.cols.end {
                break;
            }
            i += 1;
        }
    }
}

#[cfg_attr(test, derive(Debug))]
struct GlyphOp {
    origin: Point<Pixels>,
    font_id: FontId,
    id: GlyphId,
    color: Hsla,
    emoji: bool,
}

/// One row of the grid as last drawn.
#[derive(Default)]
#[cfg_attr(test, derive(Debug))]
struct Row {
    glyphs: Vec<GlyphOp>,
    shapes: Vec<(Prim, Hsla)>,
    lines: Vec<(Bounds<Pixels>, Hsla)>,
    wavy: Vec<(Point<Pixels>, Pixels, Hsla)>,
}

/// A pane's rows as its last frame drew them. A row whose cells are the same
/// at the same place is painted again as it is, not shaped again: a CLI's
/// spinner changes one, and another pane's output, which draws the whole board,
/// none.
#[derive(Default)]
pub struct Drawn {
    at: Option<(Point<Pixels>, Metrics)>,
    /// What the rows were made from.
    snap: Option<Snap>,
    rows: Vec<Row>,
    /// Another frame is asked for: until it has read the Term, there is
    /// nothing to compare.
    pub owed: bool,
    /// The target the link strip shows.
    #[cfg(test)]
    pub link: Option<String>,
    /// Rows shaped so far, for the tests that hold them to what changed.
    #[cfg(test)]
    pub shaped: usize,
}

impl Drawn {
    /// Whether the last frame shows the Term as it is now, so that another
    /// would draw the same: output can change nothing on screen (the window
    /// title a CLI animates, the cursor hidden and shown again). A link's
    /// target is not among what is compared.
    pub fn shows(&self, term: &Term<impl EventListener>, palette: &TermPalette, focused: bool) -> bool {
        self.snap.as_ref().is_some_and(|snap| *snap == Snap::read(term, palette, focused))
    }

    /// Each row's glyphs, shapes and lines, with their places and colors.
    #[cfg(test)]
    pub fn rows(&self) -> Vec<String> {
        self.rows.iter().map(|row| format!("{row:?}")).collect()
    }
}

pub struct PaintState {
    trace: u64,
    font_size: Pixels,
    default_bg: Hsla,
    backgrounds: Vec<gpui::PaintQuad>,
    quads: Vec<(Bounds<Pixels>, Hsla)>,
    link: Vec<(Hitbox, Bounds<Pixels>, Hsla)>,
    link_target: Option<AnyElement>,
    cursor: Vec<gpui::PaintQuad>,
    marked: Option<(gpui::ShapedLine, Point<Pixels>, Bounds<Pixels>)>,
    line_h: Pixels,
}

pub struct TermElement {
    pub view: Entity<TermPane>,
    pub term: Shared,
    pub io: Rc<Io>,
    pub geom: Rc<Cell<Geom>>,
    pub metrics: Rc<Cell<Option<Metrics>>>,
    pub focus: FocusHandle,
    pub marked: Option<String>,
    pub font_size: Pixels,
    pub palette: &'static TermPalette,
    pub drawn: Rc<RefCell<Drawn>>,
    #[cfg(feature = "shots")]
    pub bench: Option<Rc<RefCell<super::bench::FrameStats>>>,
}

impl IntoElement for TermElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

fn hsla(c: Rgb24) -> Hsla {
    colors::hsla(c)
}

fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

impl gpui::Element for TermElement {
    type RequestLayoutState = ();
    type PrepaintState = PaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> PaintState {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::PaintTerminal);
        let scale = window.scale_factor();
        let m = match self.metrics.get() {
            Some(m) if m.font_size == self.font_size && m.scale == scale => m,
            _ => {
                let m = metrics(window, self.font_size);
                self.metrics.set(Some(m));
                m
            }
        };
        let cols = ((bounds.size.width / m.cell_w).floor() as usize).max(2);
        let rows = ((bounds.size.height / m.line_h).floor() as usize).max(1);
        let focused = self.focus.is_focused(window);
        let seen = focused && window.is_window_active();
        let mut geom = Geom { origin: bounds.origin, cell_w: m.cell_w, line_h: m.line_h, cols, rows, cursor: None, scale };
        let pane = self.view.read(cx);
        let links = super::links::modifier(window.modifiers());
        let cell = links.then(|| geom.link_cell(window.mouse_position())).flatten();
        #[cfg(feature = "shots")]
        let copying = frames::part(frames::Part::Copy);
        let (snap_, link, trace) = self.snapshot(cols, rows, m, focused, cx.background_executor().now(), (pane, cell, seen));
        #[cfg(feature = "shots")]
        drop(copying);
        #[cfg(feature = "shots")]
        if focused {
            frames::cursor(snap_.cursor.map(|(col, _, _)| col));
        }
        let preview_offset = link.as_ref().map_or(0, |link| pane.link_preview_offset(link));
        geom.cursor = snap_.cursor.map(|(c, r, _)| (c, r));
        self.geom.set(geom);
        #[cfg(feature = "shots")]
        let building = frames::part(frames::Part::Build);
        let mut st = self.build(&snap_, bounds, m, focused, window);
        #[cfg(feature = "shots")]
        drop(building);
        st.trace = trace;
        #[cfg(test)]
        {
            self.drawn.borrow_mut().link = link.as_ref().map(super::links::Link::preview_text);
        }
        if let (Some(link), Some((_, row))) = (link, cell) {
            st.link = link_rows(&link, cols, bounds.origin, m, &snap_, window);
            let mut strip = link_target_strip(&link.preview_text(), geom.link_preview_size(row), preview_offset, bounds, m, &snap_);
            let size = strip.layout_as_root(bounds.size.into(), window, cx);
            let y = if row < rows / 2 { (bounds.bottom() - size.height).max(bounds.top()) } else { bounds.top() };
            strip.prepaint_at(point(bounds.left(), y), window, cx);
            st.link_target = Some(strip);
        }
        let mut drawn = self.drawn.borrow_mut();
        drawn.snap = Some(snap_);
        drawn.owed = false;
        drop(drawn);
        st
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        st: &mut PaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::PaintTerminal);
        #[cfg(feature = "shots")]
        let _part = frames::part(frames::Part::Paint);
        window.handle_input(&self.focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
        // A drop ends on the button's release, wherever it is: by position,
        // not by gpui's hover, which a drop from outside does not move.
        let view = self.view.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                let inside = cx.has_active_drag() && bounds.contains(&e.position);
                view.update(cx, |p, cx| p.drag_released(inside, window, cx));
            }
        });
        // On the way down, before whatever takes them for its own (the
        // board's divider stops them there): a copy key is granted a write
        // only straight after a selection. The pointer alone is on its way
        // anywhere, and takes nothing back: the CLIs keep their selection
        // under it.
        let view = self.view.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                view.update(cx, |p, _| p.gesture_in_window());
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                view.update(cx, |p, _| p.gesture_in_window());
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && e.pressed_button.is_some() {
                view.update(cx, |p, _| p.dragged_in_window());
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let drawn = self.drawn.borrow();
            let hovered = st.link.iter().any(|(hit, _, _)| hit.is_hovered(window));
            // A layer for the fills and one for the glyphs: outside one, gpui
            // looks up what each glyph overlaps and may give neighbors draw
            // calls of their own.
            window.paint_layer(bounds, |window| {
                window.paint_quad(fill(bounds, st.default_bg));
                for quad in st.backgrounds.drain(..) {
                    window.paint_quad(quad);
                }
                for (b, c) in st.quads.drain(..) {
                    window.paint_quad(fill(b, c));
                }
                for (b, c) in drawn.rows.iter().flat_map(|row| &row.lines) {
                    window.paint_quad(fill(*b, *c));
                }
                for (hit, underline, color) in st.link.drain(..) {
                    window.set_cursor_style(CursorStyle::PointingHand, &hit);
                    if hovered {
                        window.paint_quad(fill(underline, color));
                    }
                }
                for (prim, color) in drawn.rows.iter().flat_map(|row| &row.shapes) {
                    if let Prim::Rect(b, a) = prim {
                        window.paint_quad(fill(*b, color.opacity(*a)));
                    }
                }
            });
            // Not in a layer: gpui takes the paths of one for apart, and would
            // blend the soft edges of two that touch (a cross, a corner and
            // its line) twice.
            for (prim, color) in drawn.rows.iter().flat_map(|row| &row.shapes) {
                paint_stroke(prim, *color, window);
            }
            window.paint_layer(bounds, |window| {
                for g in drawn.rows.iter().flat_map(|row| &row.glyphs) {
                    let _ = if g.emoji {
                        window.paint_emoji(g.origin, g.font_id, g.id, st.font_size)
                    } else {
                        window.paint_glyph(g.origin, g.font_id, g.id, st.font_size, g.color)
                    };
                }
            });
            for (origin, width, color) in drawn.rows.iter().flat_map(|row| &row.wavy) {
                let style = UnderlineStyle { thickness: px(1.), color: Some(*color), wavy: true };
                window.paint_underline(*origin, *width, &style);
            }
            for q in st.cursor.drain(..) {
                window.paint_quad(q);
            }
            if let Some((line, origin, cover)) = st.marked.take() {
                window.paint_quad(fill(cover, st.default_bg));
                let _ = line.paint(origin, st.line_h, gpui::TextAlign::Left, None, window, cx);
            }
            if hovered && let Some(mut strip) = st.link_target.take() {
                strip.paint(window, cx);
            }
        });
        crate::diagnostics::keys::paint(st.trace);
        #[cfg(feature = "shots")]
        if let Some(b) = &self.bench {
            b.borrow_mut().paint_end(Instant::now());
        }
    }
}

fn paint_stroke(prim: &Prim, color: Hsla, window: &mut Window) {
    let (width, from) = match *prim {
        Prim::Rect(..) => return,
        Prim::Line(from, _, width) | Prim::Curve(from, _, _, width) => (width, from),
    };
    let mut path = PathBuilder::stroke(width);
    path.move_to(from);
    match *prim {
        Prim::Line(_, to, _) => path.line_to(to),
        Prim::Curve(_, ctrl, to, _) => path.curve_to(to, ctrl),
        Prim::Rect(..) => {}
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn link_preview_lines(text: &str, (cols, rows): (usize, usize), offset: usize) -> impl Iterator<Item = &str> {
    // The preview escapes every non-ASCII character before layout.
    let lines = text.len().div_ceil(cols);
    let offset = offset.min(lines.saturating_sub(rows));
    (offset..lines).take(rows).map(move |row| &text[row * cols..((row + 1) * cols).min(text.len())])
}

fn link_target_strip(text: &str, shape: (usize, usize), offset: usize, bounds: Bounds<Pixels>, m: Metrics, snap: &Snap) -> AnyElement {
    gpui::div()
        .selector(|| "terminal-link-target".into())
        .w(bounds.size.width)
        .px(px(4.))
        .py(px(2.))
        .border_1()
        .border_color(hsla(snap.default_fg).opacity(0.35))
        .bg(hsla(snap.default_bg))
        .text_color(hsla(snap.default_fg))
        .font_family(FAMILY)
        .text_size(m.font_size)
        .line_height(m.line_h)
        .whitespace_nowrap()
        .flex()
        .flex_col()
        .children(link_preview_lines(text, shape, offset).map(str::to_owned))
        .into_any_element()
}

fn link_rows(
    link: &super::links::Link,
    cols: usize,
    origin: Point<Pixels>,
    m: Metrics,
    snap_: &Snap,
    window: &mut Window,
) -> Vec<(Hitbox, Bounds<Pixels>, Hsla)> {
    let thin = 1. / m.scale;
    let x = |col| px(snap(origin.x.as_f32() + col as f32 * m.cell_w.as_f32(), m.scale));
    let y = |row| px(snap(origin.y.as_f32() + row as f32 * m.line_h.as_f32(), m.scale));
    let mut spans = Vec::new();
    let mut start = link.cells.start;
    while start < link.cells.end {
        let row = start / cols;
        let end = link.cells.end.min((row + 1) * cols);
        let bounds = Bounds::from_corners(point(x(start % cols), y(row)), point(x(end - row * cols), y(row + 1)));
        let underline = Bounds::new(point(bounds.left(), bounds.bottom() - px(thin)), size(bounds.size.width, px(thin)));
        spans.push((window.insert_hitbox(bounds, HitboxBehavior::Normal), underline, hsla(snap_.cells[start].fg)));
        start = end;
    }
    spans
}

impl TermElement {
    /// Resizes the Term (and has the PTY told) if the cells that fit changed,
    /// then copies the viewport out under the one lock of the frame.
    fn snapshot(
        &self,
        cols: usize,
        rows: usize,
        m: Metrics,
        focused: bool,
        now: Instant,
        (pane, cell, seen): (&TermPane, Option<(usize, usize)>, bool),
    ) -> (Snap, Option<super::links::Link>, u64) {
        #[cfg(feature = "shots")]
        let asked = Instant::now();
        let mut term = {
            let _waiting = crate::diagnostics::doing(crate::diagnostics::Activity::TerminalLock);
            self.term.lock()
        };
        #[cfg(feature = "shots")]
        let got = Instant::now();
        if term.columns() != cols || term.screen_lines() != rows {
            term.resize(TermSize::new(cols, rows));
            super::parser::note_history(&term, &pane.parser.history_truncated);
            #[cfg(feature = "shots")]
            if let Some(b) = &self.bench {
                b.borrow_mut().resized(cols, rows);
            }
        }
        // The cells or the cell's pixel size (a scale change) changed: the
        // session's PTY is told, once it runs.
        self.io.resize(pty_size(cols, rows, m.cell_w, m.line_h, m.scale), now);
        #[cfg(feature = "shots")]
        if let Some(b) = &self.bench {
            b.borrow_mut().copying(cols, rows);
        }

        let snapshot = Snap::read(&term, self.palette, focused);
        let trace = crate::diagnostics::keys::frame(pane.parser.route(), seen);
        let candidate = cell.and_then(|(col, row)| pane.file_in_grid(&term, col, row));
        drop(term);
        #[cfg(feature = "shots")]
        if let Some(b) = &self.bench {
            b.borrow_mut().lock(got - asked, got.elapsed());
        }
        (snapshot, candidate, trace)
    }
}

impl Snap {
    /// Row `r`'s cells and combining marks.
    fn row(&self, r: usize) -> (&[SCell], &[(usize, Vec<char>)]) {
        let cells = r * self.cols..(r + 1) * self.cols;
        let at = |cell| self.zerowidth.partition_point(|(i, _)| *i < cell);
        (&self.cells[cells.clone()], &self.zerowidth[at(cells.start)..at(cells.end)])
    }

    fn read(term: &Term<impl EventListener>, p: &TermPalette, focused: bool) -> Self {
        let cols = term.columns();
        let rows = term.screen_lines();
        let content = term.renderable_content();
        let offset = content.display_offset;
        let overrides = content.colors;
        let selection = content.selection;
        let cursor_shape = content.cursor.shape;
        let cursor_line = content.cursor.point.line.0 + offset as i32;
        let cursor_col = content.cursor.point.column.0;
        let cursor = (cursor_shape != CursorShape::Hidden && (0..rows as i32).contains(&cursor_line))
            .then(|| (cursor_col.min(cols - 1), cursor_line as usize, cursor_shape));
        let default_bg = p.resolve(Color::Named(NamedColor::Background), overrides);
        let default_fg = p.resolve(Color::Named(NamedColor::Foreground), overrides);
        let cursor_color = p.resolve(Color::Named(NamedColor::Cursor), overrides);
        let block_cursor = focused && matches!(cursor, Some((_, _, CursorShape::Block)));
        let round_backgrounds = !term.mode().contains(TermMode::ALT_SCREEN);

        let grid = term.grid();
        let edge = |line: i32| {
            if !round_backgrounds || line < -(grid.history_size() as i32) || line >= rows as i32 {
                return None;
            }
            let row = &grid[Line(line)];
            let mut occupied: Vec<Range<usize>> = Vec::new();
            for col in 0..cols {
                let cell = &row[Column(col)];
                let bg = if cell.flags.contains(Flags::INVERSE) {
                    resolved_fg(cell, p.resolve(cell.fg, overrides), p, overrides, default_bg)
                } else {
                    p.resolve(cell.bg, overrides)
                };
                if bg != default_bg {
                    if let Some(run) = occupied.last_mut().filter(|run| run.end == col) {
                        run.end += 1;
                    } else {
                        occupied.push(col..col + 1);
                    }
                }
            }
            Some(occupied)
        };
        let edge_above = edge(-(offset as i32) - 1);
        let edge_below = edge(rows as i32 - offset as i32);
        let mut cells = Vec::with_capacity(cols * rows);
        let mut overlays: Vec<(usize, Range<usize>, Rgb24)> = Vec::new();
        let mut zerowidth = Vec::new();
        let mut contrast = ForegroundContrast::new(p);
        for r in 0..rows {
            let line = Line(r as i32 - offset as i32);
            let row = &grid[line];
            for c in 0..cols {
                let cell = &row[Column(c)];
                let mut flags = cell.flags;
                let original_fg = p.resolve(cell.fg, overrides);
                let mut fg = resolved_fg(cell, original_fg, p, overrides, default_bg);
                let mut bg = p.resolve(cell.bg, overrides);
                let undimmed_fg = if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                    fg
                } else {
                    original_fg
                };
                let base_bg = bg;
                let selected = selection.as_ref().is_some_and(|s| s.contains(GridPoint::new(line, Column(c))));
                if selected {
                    (fg, bg) = (p.selection_fg, p.selection_bg);
                }
                let (ch, zw) = if flags.contains(Flags::HIDDEN) {
                    flags.remove(Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
                    (' ', None)
                } else {
                    (cell.c, cell.zerowidth().filter(|zw| !zw.is_empty()))
                };
                let under_cursor = block_cursor && cursor.is_some_and(|(cc, cr, _)| cc == c && cr == r);
                if under_cursor {
                    fg = bg;
                    bg = cursor_color;
                } else if !selected
                    && !boxdraw::is_block(ch)
                    && ((ch != ' ' && ch != '\0') || zw.is_some() || flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT))
                {
                    fg = contrast.apply(cell, fg, bg, undimmed_fg);
                }
                let ul = cell.underline_color().map(|u| p.resolve(u, overrides)).unwrap_or(fg);
                if let Some(zw) = zw {
                    zerowidth.push((cells.len(), zw.to_vec()));
                }
                if round_backgrounds && (selected || under_cursor) {
                    if let Some((last_row, run, color)) = overlays.last_mut()
                        && *last_row == r
                        && run.end == c
                        && *color == bg
                    {
                        run.end += 1;
                    } else {
                        overlays.push((r, c..c + 1, bg));
                    }
                }
                cells.push(SCell { c: ch, fg, bg, base_bg, ul, flags });
            }
        }
        Self {
            cols,
            rows,
            cells,
            zerowidth,
            cursor,
            cursor_color,
            default_bg,
            default_fg,
            round_backgrounds,
            edge_above,
            edge_below,
            overlays,
        }
    }
}

fn resolved_fg(cell: &TermCell, original: Rgb24, p: &TermPalette, overrides: &Colors, default_bg: Rgb24) -> Rgb24 {
    match (cell.flags.contains(Flags::DIM), cell.fg) {
        (true, Color::Named(n)) if (n as usize) < 8 => p.resolve(Color::Named(dim_named(n)), overrides),
        (true, _) => colors::dim(original, default_bg),
        (false, _) => original,
    }
}

impl TermElement {
    fn build(&self, s: &Snap, bounds: Bounds<Pixels>, m: Metrics, focused: bool, window: &mut Window) -> PaintState {
        let scale = m.scale;
        let ox = bounds.origin.x.as_f32();
        let oy = bounds.origin.y.as_f32();
        let cw = m.cell_w.as_f32();
        let lh = m.line_h.as_f32();
        let x_at = |col: usize| snap(ox + col as f32 * cw, scale);
        let y_at = |row: usize| snap(oy + row as f32 * lh, scale);
        let baseline = ((lh - (m.ascent + m.descent).as_f32()) / 2.0 + m.ascent.as_f32()).max(0.0);
        let thin = 1.0 / scale;
        let radius = px(6.) * (m.font_size / super::FONT_SIZE);

        let regular = font(FAMILY);
        let fonts = [
            regular.clone(),
            Font { weight: FontWeight::BOLD, ..regular.clone() },
            Font { style: FontStyle::Italic, ..regular.clone() },
            Font { weight: FontWeight::BOLD, style: FontStyle::Italic, ..regular.clone() },
        ];
        let black = gpui::black();

        let mut st = PaintState {
            trace: 0,
            font_size: m.font_size,
            default_bg: hsla(s.default_bg),
            backgrounds: Vec::new(),
            quads: Vec::new(),
            link: Vec::new(),
            link_target: None,
            cursor: Vec::new(),
            marked: None,
            line_h: m.line_h,
        };
        let mut drawn = self.drawn.borrow_mut();
        let at = Some((bounds.origin, m));
        let before = drawn.snap.take().filter(|b| drawn.at == at && (b.cols, b.rows) == (s.cols, s.rows));
        drawn.at = at;
        drawn.rows.resize_with(s.rows, Row::default);
        let Drawn {
            rows: kept,
            #[cfg(test)]
            shaped,
            ..
        } = &mut *drawn;
        let mut text = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        // (byte offset in `text`, column, color) of each shaped cell.
        let mut starts: Vec<(usize, usize, Hsla)> = Vec::new();
        let ts = window.text_system().clone();
        let mut above = Vec::new();
        let mut below = Vec::new();
        let cell_bounds =
            |r: usize, a: usize, b: usize| Bounds::from_corners(point(px(x_at(a)), px(y_at(r))), point(px(x_at(b)), px(y_at(r + 1))));
        st.quads.extend(s.overlays.iter().map(|(r, run, color)| (cell_bounds(*r, run.start, run.end), hsla(*color))));

        for r in 0..s.rows {
            let y0 = y_at(r);
            let y1 = y_at(r + 1);
            let (row, marks) = s.row(r);

            // Base colors merge across rows. The alternate screen keeps its
            // ordinary square runs, including selection and cursor.
            let color = |c: usize| if s.round_backgrounds { row[c].base_bg } else { row[c].bg };
            let mut c = 0;
            while c < s.cols {
                let bg = color(c);
                let mut e = c + 1;
                while e < s.cols && color(e) == bg {
                    e += 1;
                }
                if bg != s.default_bg {
                    if s.round_backgrounds {
                        let mut run = BackgroundRun::new(c..e, bg, r);
                        run.clip_sides([c > 0 && color(c - 1) != s.default_bg, e < s.cols && color(e) != s.default_bg]);
                        below.push(run);
                    } else {
                        st.backgrounds.push(fill(cell_bounds(r, c, e), hsla(bg)));
                    }
                }
                c = e;
            }
            if s.round_backgrounds {
                if r == 0 {
                    clip_viewport_edge(&mut below, s.edge_above.as_deref(), true);
                }
                join_backgrounds(&mut above, &mut below);
                st.backgrounds.extend(above.drain(..).filter(|run| !run.continued).map(|run| run.paint_quad(r, radius, x_at, y_at)));
                std::mem::swap(&mut above, &mut below);
            }

            // Glyphs, decorations, box drawing: as they were, if the cells are.
            if before.as_ref().is_some_and(|b| b.row(r) == (row, marks)) {
                continue;
            }
            let kept = &mut kept[r];
            #[cfg(test)]
            {
                *shaped += 1;
            }
            kept.glyphs.clear();
            kept.shapes.clear();
            kept.lines.clear();
            kept.wavy.clear();
            let mut zw_iter = marks.iter().peekable();
            text.clear();
            runs.clear();
            starts.clear();
            // (start col, end col, color, kind): 1 underline, 2 double, 3 curly, 4 strikeout.
            let mut deco: Option<(usize, usize, Rgb24, u8)> = None;
            let (lines, wavy) = (&mut kept.lines, &mut kept.wavy);
            let mut flush = |deco: &mut Option<(usize, usize, Rgb24, u8)>| {
                if let Some((a, b, color, kind)) = deco.take() {
                    let (x0, x1) = (x_at(a), x_at(b));
                    let under = snap(y0 + baseline + 2.0, scale).min(y1 - thin);
                    let line = |y: f32| (Bounds::new(point(px(x0), px(y)), size(px(x1 - x0), px(thin))), hsla(color));
                    match kind {
                        1 => lines.push(line(under)),
                        2 => {
                            lines.push(line(under - 2.0 * thin));
                            lines.push(line(under));
                        }
                        3 => wavy.push((point(px(x0), px(under - thin)), px(x1 - x0), hsla(color))),
                        _ => lines.push(line(snap(y0 + baseline - m.ascent.as_f32() * 0.3, scale))),
                    }
                }
            };
            for (col, cell) in row.iter().enumerate() {
                let idx = r * s.cols + col;
                let f = cell.flags;
                // Underline and strikethrough, merged per run of equal kind and color.
                let kind = if f.contains(Flags::UNDERCURL) {
                    3
                } else if f.contains(Flags::DOUBLE_UNDERLINE) {
                    2
                } else if f.intersects(Flags::ALL_UNDERLINES) {
                    1
                } else {
                    0
                };
                for (k, color) in [(kind, cell.ul), (if f.contains(Flags::STRIKEOUT) { 4 } else { 0 }, cell.fg)] {
                    if k == 0 {
                        continue;
                    }
                    let width = if f.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                    match &mut deco {
                        Some((_, end, dc, dk)) if *end == col && *dc == color && *dk == k => *end = col + width,
                        _ => {
                            flush(&mut deco);
                            deco = Some((col, col + width, color, k));
                        }
                    }
                }
                if f.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                let ch = cell.c;
                while zw_iter.peek().is_some_and(|(i, _)| *i < idx) {
                    zw_iter.next();
                }
                let zw = zw_iter.peek().filter(|(i, _)| *i == idx).map(|(_, z)| z.as_slice());
                if (ch == ' ' || ch == '\0') && zw.is_none() {
                    continue;
                }
                let span = if f.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                if boxdraw::handles(ch) {
                    let mut prims = Vec::new();
                    boxdraw::draw(ch, x_at(col), y0, x_at(col + span), y1, scale, &mut prims);
                    let color = hsla(cell.fg);
                    kept.shapes.extend(prims.into_iter().map(|p| (p, color)));
                    continue;
                }
                let style = f.contains(Flags::BOLD) as usize + 2 * f.contains(Flags::ITALIC) as usize;
                let start = text.len();
                text.push(if ch == '\0' { ' ' } else { ch });
                if let Some(zw) = zw {
                    text.extend(zw.iter());
                }
                let len = text.len() - start;
                match runs.last_mut() {
                    Some(run) if run.font == fonts[style] => run.len += len,
                    _ => runs.push(TextRun {
                        len,
                        font: fonts[style].clone(),
                        color: black,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }),
                }
                starts.push((start, col, hsla(cell.fg)));
            }
            flush(&mut deco);

            if !text.is_empty() {
                let layout = ts.layout_line(&text, m.font_size, &runs, None);
                let mut base_x: Vec<Option<f32>> = vec![None; starts.len()];
                for run in &layout.runs {
                    for g in &run.glyphs {
                        // The cell whose text this glyph comes from.
                        let k = match starts.binary_search_by(|(off, _, _)| off.cmp(&g.index)) {
                            Ok(k) => k,
                            Err(0) => 0,
                            Err(k) => k - 1,
                        };
                        let (_, col, color) = starts[k];
                        let gx = g.position.x.as_f32();
                        let dx = match base_x[k] {
                            Some(b) => gx - b,
                            None => {
                                base_x[k] = Some(gx);
                                0.0
                            }
                        };
                        kept.glyphs.push(GlyphOp {
                            origin: point(px(ox + col as f32 * cw + dx), px(y0 + baseline + g.position.y.as_f32())),
                            font_id: run.font_id,
                            id: g.id,
                            color,
                            emoji: g.is_emoji,
                        });
                    }
                }
            }
        }

        clip_viewport_edge(&mut above, s.edge_below.as_deref(), false);
        st.backgrounds.extend(above.into_iter().map(|run| run.paint_quad(s.rows, radius, x_at, y_at)));

        // The cursor: steady, never blinking. A focused block is drawn by the
        // cells' colors above; unfocused it is hollow; the rest are drawn over
        // the cell.
        if let Some((col, row, shape)) = s.cursor {
            let wide = s.cells[row * s.cols + col].flags.contains(Flags::WIDE_CHAR);
            let x0 = x_at(col);
            let x1 = x_at(col + if wide { 2 } else { 1 });
            let (y0, y1) = (y_at(row), y_at(row + 1));
            let color = hsla(s.cursor_color);
            let cell = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
            if self.marked.is_none() {
                match shape {
                    CursorShape::Block if focused => {}
                    CursorShape::Block | CursorShape::HollowBlock => st.cursor.push(outline(cell, color, BorderStyle::Solid)),
                    CursorShape::Beam => st.cursor.push(fill(Bounds::new(cell.origin, size(px(2.0 * thin), cell.size.height)), color)),
                    CursorShape::Underline => {
                        st.cursor.push(fill(Bounds::new(point(px(x0), px(y1 - 2.0 * thin)), size(px(x1 - x0), px(2.0 * thin))), color))
                    }
                    CursorShape::Hidden => {}
                }
            }
            // IME composition, inline at the cursor and underlined.
            if let Some(marked) = self.marked.as_ref().filter(|t| !t.is_empty()) {
                let fg = hsla(s.default_fg);
                let run = TextRun {
                    len: marked.len(),
                    font: font(FAMILY),
                    color: fg,
                    background_color: None,
                    underline: Some(UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false }),
                    strikethrough: None,
                };
                let line = ts.shape_line(marked.clone().into(), m.font_size, &[run], None);
                let cells = marked.width().max(1);
                let width = line.width.max(px(cells as f32 * cw));
                let cover = Bounds::new(point(px(x0), px(y0)), size(width, px(y1 - y0)));
                st.marked = Some((line, point(px(x0), px(y0)), cover));
            }
        }
        st
    }
}

fn dim_named(n: NamedColor) -> NamedColor {
    match n {
        NamedColor::Black => NamedColor::DimBlack,
        NamedColor::Red => NamedColor::DimRed,
        NamedColor::Green => NamedColor::DimGreen,
        NamedColor::Yellow => NamedColor::DimYellow,
        NamedColor::Blue => NamedColor::DimBlue,
        NamedColor::Magenta => NamedColor::DimMagenta,
        NamedColor::Cyan => NamedColor::DimCyan,
        _ => NamedColor::DimWhite,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::bench::replay;
    use crate::term::colors::{DARK, LIGHT, contrast_ratio};
    use alacritty_terminal::index::Side;
    use alacritty_terminal::selection::{Selection, SelectionType};

    fn run_quad(run: &BackgroundRun, row: usize) -> gpui::PaintQuad {
        run.paint_quad(row, px(6.), |c| c as f32 * 8., |r| r as f32 * 16.)
    }

    #[test]
    fn terminal_background_rounds_a_rectangle_as_one_quad() {
        let mut top = [BackgroundRun::new(1..9, 0xabcdef, 1)];
        let mut middle = [BackgroundRun::new(1..9, 0xabcdef, 2)];
        let mut bottom = [BackgroundRun::new(1..9, 0xabcdef, 3)];
        join_backgrounds(&mut top, &mut middle);
        join_backgrounds(&mut middle, &mut bottom);
        assert!(top[0].continued && middle[0].continued);
        let quad = run_quad(&bottom[0], 4);
        assert_eq!(quad.bounds, Bounds::new(point(px(8.), px(16.)), size(px(64.), px(48.))));
        assert_eq!(quad.corner_radii, Corners::all(px(6.)));
    }

    #[test]
    fn terminal_background_rounds_the_outer_corners_on_ragged_edges() {
        let mut top = [BackgroundRun::new(1..8, 0xabcdef, 0), BackgroundRun::new(12..14, 0x0000ff, 0)];
        let mut middle = [BackgroundRun::new(1..6, 0xabcdef, 1), BackgroundRun::new(12..14, 0xabcdef, 1)];
        let mut bottom = [BackgroundRun::new(1..9, 0xabcdef, 2)];
        join_backgrounds(&mut top, &mut middle);
        join_backgrounds(&mut middle, &mut bottom);
        assert_eq!(
            run_quad(&top[0], 1).corner_radii,
            Corners { top_left: px(6.), top_right: px(6.), bottom_left: px(0.), bottom_right: px(6.) }
        );
        assert_eq!(run_quad(&middle[0], 2).corner_radii, Corners::all(px(0.)));
        assert_eq!(
            run_quad(&bottom[0], 3).corner_radii,
            Corners { top_left: px(0.), top_right: px(6.), bottom_left: px(6.), bottom_right: px(6.) }
        );
        assert_eq!(
            run_quad(&top[1], 1).corner_radii,
            Corners { top_left: px(6.), top_right: px(6.), bottom_left: px(0.), bottom_right: px(0.) }
        );
        assert_eq!(
            run_quad(&middle[1], 2).corner_radii,
            Corners { top_left: px(0.), top_right: px(0.), bottom_left: px(6.), bottom_right: px(6.) }
        );
    }

    #[test]
    fn terminal_background_rounds_only_the_outer_outline_of_a_split_last_row() {
        let mut upper = [BackgroundRun::new(1..9, 0xabcdef, 0)];
        let mut lower = [BackgroundRun::new(1..5, 0xabcdef, 1), BackgroundRun::new(5..9, 0xcc0000, 1)];
        lower[0].clip_sides([false, true]);
        lower[1].clip_sides([true, false]);
        join_backgrounds(&mut upper, &mut lower);
        assert_eq!(upper[0].bottom, [0, 0]);
        assert_eq!(run_quad(&lower[0], 2).corner_radii, Corners { bottom_left: px(6.), ..Corners::default() });
        assert_eq!(run_quad(&lower[1], 2).corner_radii, Corners { bottom_right: px(6.), ..Corners::default() });
    }

    #[test]
    fn terminal_background_checks_grid_rows_beyond_the_scrolled_viewport() {
        use alacritty_terminal::grid::Scroll;
        let mut term = replay(b"a\r\n  \x1b[42mxx\x1b[0m\r\n  \x1b[41mxx\x1b[0m\r\nz", &[(0, 8, 2)]);
        let only = |ranges: &[Range<usize>], expected| matches!(ranges, [run] if *run == expected);
        let snap = Snap::read(&term, &LIGHT, false);
        assert!(only(snap.edge_above.as_deref().unwrap(), 2..4));
        assert!(snap.edge_below.is_none());
        let mut visible_tail = [BackgroundRun::new(2..4, snap.cells[2].base_bg, 0)];
        clip_viewport_edge(&mut visible_tail, snap.edge_above.as_deref(), true);
        assert_eq!(run_quad(&visible_tail[0], 1).corner_radii, Corners { bottom_left: px(6.), bottom_right: px(6.), ..Corners::default() });
        term.scroll_display(Scroll::Delta(1));
        let snap = Snap::read(&term, &LIGHT, false);
        assert_eq!(snap.edge_above, Some(vec![]));
        assert_eq!(snap.edge_below, Some(vec![]));
        term.scroll_display(Scroll::Top);
        let snap = Snap::read(&term, &LIGHT, false);
        assert!(snap.edge_above.is_none());
        assert!(only(snap.edge_below.as_deref().unwrap(), 2..4));
        let mut visible_head = [BackgroundRun::new(2..4, snap.cells[10].base_bg, 1)];
        clip_viewport_edge(&mut visible_head, snap.edge_below.as_deref(), false);
        assert_eq!(run_quad(&visible_head[0], 2).corner_radii, Corners { top_left: px(6.), top_right: px(6.), ..Corners::default() });
    }

    #[test]
    fn terminal_background_keeps_a_one_row_resize_square_and_counts_wide_spacers() {
        let mut term = replay("\x1b[1;5H\x1b[42m\u{754c}\x1b[2;5H  ".as_bytes(), &[(0, 6, 2)]);
        let snap = Snap::read(&term, &LIGHT, false);
        assert!(snap.cells[4].flags.contains(Flags::WIDE_CHAR));
        assert!(snap.cells[5].flags.contains(Flags::WIDE_CHAR_SPACER));
        assert_eq!(snap.cells[4].base_bg, snap.cells[5].base_bg);
        assert_ne!(snap.cells[5].base_bg, snap.default_bg);
        term.resize(TermSize::new(6usize, 1usize));
        let snap = Snap::read(&term, &LIGHT, false);
        assert_eq!(snap.rows, 1);
        let mut only_row = [BackgroundRun::new(4..6, snap.cells[5].base_bg, 0)];
        clip_viewport_edge(&mut only_row, snap.edge_above.as_deref(), true);
        clip_viewport_edge(&mut only_row, snap.edge_below.as_deref(), false);
        assert_eq!(run_quad(&only_row[0], 1).corner_radii, Corners::all(px(0.)));
        let mut standalone = [BackgroundRun::new(4..6, snap.cells[5].base_bg, 0)];
        clip_viewport_edge(&mut standalone, None, true);
        assert!(!standalone[0].joined);
        assert_eq!(run_quad(&standalone[0], 1).corner_radii, Corners::all(px(0.)));
    }

    #[test]
    fn terminal_background_stays_flat_on_the_alternate_screen() {
        let term = replay(b"\x1b[?1049h\x1b[42m    \r\n    ", &[]);
        let snap = Snap::read(&term, &LIGHT, true);
        assert!(!snap.round_backgrounds);
        assert!(snap.overlays.is_empty());
    }

    #[test]
    fn the_snapshot_repairs_theme_collisions_in_both_color_depths() {
        let term = replay(b"\x1b[38;5;231mA\x1b[38;2;248;248;248mB\x1b[0;7;38;5;231mC\x1b[0;38;5;16mD\x1b[38;2;7;7;7mE", &[]);
        let light = Snap::read(&term, &LIGHT, false);
        for cell in &light.cells[..2] {
            assert_eq!((cell.fg, cell.bg), (LIGHT.fg, LIGHT.bg));
        }
        // Reversed, white is the ground and the theme's paper the text: the
        // text is darkened against the white, not swapped for the theme's.
        let reversed = &light.cells[2];
        assert_eq!(reversed.bg, 0xffffff);
        assert!(contrast_ratio(reversed.fg, reversed.bg) >= 7.0);
        let dark = Snap::read(&term, &DARK, false);
        for cell in &dark.cells[3..5] {
            assert_eq!((cell.fg, cell.bg), (DARK.fg, DARK.bg));
        }
        assert_eq!(dark.cells[0].fg, 0xffffff, "white already reads on the dark ground");
    }

    #[test]
    fn the_snapshot_preserves_block_art_and_repairs_text_against_its_own_fill() {
        let term = replay(
            concat!(
                "\x1b[38;2;190;220;190;48;2;210;240;210m▀▄█░▒▓T",
                "\x1b[38;2;36;36;36;48;2;32;32;32mU",
                "\x1b[38;2;32;32;32mV",
                "\x1b[0;7;48;5;16mR",
            )
            .as_bytes(),
            &[],
        );
        let snap = Snap::read(&term, &LIGHT, false);
        for cell in &snap.cells[..6] {
            assert_eq!((cell.fg, cell.bg), (0xbedcbe, 0xd2f0d2));
        }
        let [text_on_light, text_on_dark, equal, reverse] = &snap.cells[6..10] else { unreachable!() };
        assert_eq!(text_on_light.bg, 0xd2f0d2);
        assert!(text_on_light.fg < 0xbedcbe);
        assert!(contrast_ratio(text_on_light.fg, text_on_light.bg) >= 7.0);
        assert_eq!(text_on_dark.bg, 0x202020);
        assert!(text_on_dark.fg > 0x242424);
        assert!(contrast_ratio(text_on_dark.fg, text_on_dark.bg) >= 7.0);
        assert_eq!((equal.fg, equal.bg), (0x202020, 0x202020));
        assert_eq!(reverse.bg, LIGHT.fg);
        assert!(contrast_ratio(reverse.fg, reverse.bg) >= 7.0);
    }

    #[test]
    fn the_snapshot_respects_selection_cursor_blanks_and_conceal() {
        let mut term = replay(
            concat!(
                "\x1b[38;2;255;255;255mSC \x1b[4m ",
                "\x1b[8;9;48;2;224;224;224;58;2;255;0;0mH\u{301}",
                "\x1b[0;4;38;2;255;255;255;58;2;255;0;0mU",
                "\x1b[2 q\x1b[1;2H",
            )
            .as_bytes(),
            &[],
        );
        let start = GridPoint::new(Line(0), Column(0));
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(start, Side::Right);
        term.selection = Some(selection);
        let snap = Snap::read(&term, &LIGHT, true);
        let [selected, cursor, blank, underlined_blank, hidden, underlined] = &snap.cells[..6] else { unreachable!() };
        assert_eq!((selected.fg, selected.bg), (LIGHT.selection_fg, LIGHT.selection_bg));
        assert_eq!(snap.cursor, Some((1, 0, CursorShape::Block)));
        assert_eq!((cursor.fg, cursor.bg), (LIGHT.bg, LIGHT.cursor));
        assert_eq!(selected.base_bg, LIGHT.bg);
        assert_eq!(cursor.base_bg, LIGHT.bg);
        assert_eq!(snap.overlays, vec![(0, 0..1, LIGHT.selection_bg), (0, 1..2, LIGHT.cursor)]);
        // A blank keeps the color it was written in: nothing to read.
        assert_eq!((blank.c, blank.fg), (' ', 0xffffff));
        assert!(underlined_blank.flags.contains(Flags::UNDERLINE));
        assert_eq!((underlined_blank.c, underlined_blank.ul), (' ', LIGHT.fg));
        assert_eq!(hidden.c, ' ');
        assert_eq!(hidden.bg, 0xe0e0e0);
        assert!(!hidden.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT));
        assert!(snap.zerowidth.is_empty(), "the concealed combining mark cannot paint");
        assert_eq!((underlined.fg, underlined.ul), (LIGHT.fg, 0xff0000));
    }

    #[test]
    fn the_snapshot_uses_a_lower_floor_after_dimming() {
        let term = replay(b"\x1b[38;2;224;224;224mN\x1b[2mD\x1b[0;38;5;231mN\x1b[2mD", &[]);
        let snap = Snap::read(&term, &LIGHT, false);
        let [normal, dimmed, fallback, dimmed_fallback] = &snap.cells[..4] else { unreachable!() };
        assert!(contrast_ratio(normal.fg, normal.bg) >= 7.0);
        assert!((4.5..7.0).contains(&contrast_ratio(dimmed.fg, dimmed.bg)));
        assert!(dimmed.fg > normal.fg, "dimmed text fades toward the white background");
        assert_eq!(fallback.fg, LIGHT.fg);
        assert_eq!(dimmed_fallback.fg, colors::dim(LIGHT.fg, LIGHT.bg));
    }
}

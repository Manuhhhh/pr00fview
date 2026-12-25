//! A draggable scrollbar over any scrolled area: press the track to jump, drag the thumb.
//! It shows only when the content overflows, over a faint track as long as the area. The wheel keeps working on the area itself.
use super::{editor::Pan, *};
use crate::ui::theme::ink;
use gpui::{
    Axis, Bounds, DispatchPhase, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollHandle, canvas, fill, point,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

/// Wide enough to hit without aiming.
pub(super) const WIDTH: f32 = 12.;
/// A thumb shorter than this is hard to grab.
const MIN_THUMB: f32 = 40.;

/// How thick a mark along the bar is, and the notch of the middle.
const TICK: f32 = 2.;
/// How far the notch of the middle stands out of the bar.
const NOTCH: f32 = 6.;

/// The corners of a thumb.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Apart from the edges of the bar.
    Rounded,
    /// As thick as the bar: that of a file, both upright and sideways.
    Square,
}

/// How long the notch takes to appear and to leave.
const FADE: Duration = Duration::from_millis(160);

/// How much the notch shows: it comes in while the bar is held and leaves when it is let go.
#[derive(Clone, Copy)]
struct Fade {
    shown: bool,
    /// The opacity it had when `shown` last changed, and when that was.
    from: f32,
    since: Instant,
}

impl Fade {
    fn hidden(now: Instant) -> Self {
        Self {
            shown: false,
            from: 0.,
            since: now,
        }
    }

    /// The opacity at `now`, moving steadily from the last one to all or nothing.
    fn opacity(&self, now: Instant) -> f32 {
        let moved = now.duration_since(self.since).as_secs_f32() / FADE.as_secs_f32();
        if self.shown {
            (self.from + moved).min(1.)
        } else {
            (self.from - moved).max(0.)
        }
    }

    /// A change halfway goes on from the opacity it had.
    fn turn(&mut self, shown: bool, now: Instant) {
        if self.shown != shown {
            (self.from, self.shown, self.since) = (self.opacity(now), shown, now);
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.opacity(now) != f32::from(u8::from(self.shown))
    }
}

/// The marks of a bar: the middle of each one on its track, in pixels, with its color. The
/// last ones are drawn over the others. It is given the height of what scrolls, in the unit of
/// [`Scrolled`], the length of the track and the least distance between two marks of a color,
/// both in pixels.
pub(super) type Ticks = Rc<dyn Fn(f32, f32, f32, &App) -> Vec<(u32, Vec<f32>)>>;

thread_local! {
    /// The arrow drawn over the end of a bar in this frame.
    static OVER: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// A new frame: nothing is over the bars yet.
pub(super) fn nothing_over() {
    OVER.set(None);
}

/// `bounds` are drawn over the bars, which end above them and leave them their clicks. Called
/// before the frame is painted.
pub(super) fn cover(bounds: Bounds<Pixels>) {
    OVER.set(Some(bounds));
}

/// The part of an upright `bar` that nothing covers: it ends above what is `over` it.
fn uncovered(bar: Bounds<Pixels>, over: Option<Bounds<Pixels>>) -> Bounds<Pixels> {
    match over.filter(|over| over.intersects(&bar)) {
        Some(over) if over.top() - bar.top() >= zpx(MIN_THUMB) => {
            Bounds::from_corners(bar.origin, point(bar.right(), over.top()))
        }
        _ => bar,
    }
}

/// Where on a `track` the middle of what is on screen falls, in the scale of the marks: one
/// level with it is of a line in the middle of the screen.
fn middle(track: f32, viewport: f32, max: f32, offset: f32) -> f32 {
    track * (offset + viewport / 2.) / (viewport + max)
}

/// Top and length of the thumb in a `track` showing `viewport` of `viewport + max`, scrolled
/// `offset` from the top. `None` when nothing overflows.
fn thumb(track: f32, viewport: f32, max: f32, offset: f32) -> Option<(f32, f32)> {
    if max <= 0.5 || viewport <= 0. || track <= 0. {
        return None;
    }
    let length = (track * viewport / (viewport + max)).clamp(zf(MIN_THUMB).min(track), track);
    Some(((track - length) * (offset / max).clamp(0., 1.), length))
}

/// The scroll offset that puts the thumb's top at `top`.
fn offset_at(top: f32, track: f32, length: f32, max: f32) -> f32 {
    if track <= length {
        return 0.;
    }
    (top / (track - length)).clamp(0., 1.) * max
}

/// What a bar scrolls, in whatever unit the area measures itself.
#[derive(Clone)]
pub(super) enum Scrolled {
    /// A scrolled element, in pixels.
    Area(ScrollHandle),
    /// A list that measures all its items, so its height in pixels is exact.
    List(ListState),
    /// A list that only measures what it shows: counted in rows of about `row` pixels.
    Rows { list: ListState, row: f32 },
    /// The sideways scroll of an editor, read when painted.
    Pan(Rc<Cell<Pan>>, Jump),
    /// Positions that only whoever owns them can move.
    Lines {
        position: usize,
        max: usize,
        visible: usize,
        jump: Jump,
    },
}

/// Moves the owner to a position.
pub(super) type Jump = Rc<dyn Fn(usize, &mut App)>;

impl Scrolled {
    /// Viewport, furthest offset and current offset.
    fn read(&self) -> (f32, f32, f32) {
        match self {
            Self::Area(handle) => (
                handle.bounds().size.height.into(),
                handle.max_offset().y.into(),
                -f32::from(handle.offset().y),
            ),
            Self::List(list) => (
                list.viewport_bounds().size.height.into(),
                list.max_offset_for_scrollbar().y.into(),
                -f32::from(list.scroll_px_offset_for_scrollbar().y),
            ),
            Self::Rows { list, row } => {
                let viewport = f32::from(list.viewport_bounds().size.height) / row;
                let top = list.logical_scroll_top();
                let at = top.item_ix as f32 + f32::from(top.offset_in_item) / row;
                (viewport, (list.item_count() as f32 - viewport).max(0.), at)
            }
            Self::Pan(pan, _) => {
                let pan = pan.get();
                (pan.view, pan.max, pan.offset)
            }
            Self::Lines {
                position,
                max,
                visible,
                ..
            } => (*visible as f32, *max as f32, *position as f32),
        }
    }

    fn scroll_to(&self, offset: f32, cx: &mut App) {
        match self {
            Self::Area(handle) => {
                handle.set_offset(point(handle.offset().x, px(-offset)));
            }
            Self::List(list) => list.set_offset_from_scrollbar(point(px(0.), px(-offset))),
            Self::Rows { list, .. } => {
                let (_, max, _) = self.read();
                // Past the last row the list fills itself from the bottom.
                let item_ix = if offset >= max - 0.5 {
                    list.item_count()
                } else {
                    offset as usize
                };
                list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
            }
            Self::Lines { jump, .. } | Self::Pan(_, jump) => jump(offset.round() as usize, cx),
        }
    }
}

/// The bar, to be placed in a `relative` parent of the scrolled area: it covers its right
/// edge.
pub(super) fn scrollbar(id: impl Into<ElementId>, scrolled: Scrolled) -> impl IntoElement {
    upright(id.into(), scrolled, None)
}

/// The square bar of a file, with `ticks` along it and a notch at the middle of the screen.
pub(super) fn marked(
    id: impl Into<ElementId>,
    scrolled: Scrolled,
    ticks: Ticks,
) -> impl IntoElement {
    upright(id.into(), scrolled, Some(ticks))
}

fn upright(id: ElementId, scrolled: Scrolled, ticks: Option<Ticks>) -> Div {
    div()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(zpx(WIDTH))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let bounds = uncovered(bounds, OVER.get());
                    let shape = match ticks {
                        Some(_) => Shape::Square,
                        None => Shape::Rounded,
                    };
                    let held = paint(&id, &scrolled, bounds, Axis::Vertical, shape, window, cx);
                    if let Some(ticks) = &ticks {
                        let notch = notch_opacity(&id, held, window, cx);
                        paint_ticks(&scrolled, ticks, bounds, notch, window, cx);
                    }
                },
            )
            .size_full(),
        )
}

/// A square horizontal bar over the bottom of its `relative` parent, or over the bottom of what of
/// it is on screen, so it stays at hand under a long file.
pub(super) fn sideways(id: impl Into<ElementId>, scrolled: Scrolled) -> impl IntoElement {
    let id = id.into();
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let bottom = bounds.bottom().min(window.content_mask().bounds.bottom());
                    let bar = Bounds::from_corners(
                        point(bounds.left(), bottom - zpx(WIDTH)),
                        point(bounds.right() - zpx(WIDTH), bottom),
                    );
                    let (axis, shape) = (Axis::Horizontal, Shape::Square);
                    paint(&id, &scrolled, bar, axis, shape, window, cx);
                },
            )
            .size_full(),
        )
}

/// How much the notch of the bar `id` shows now, asking for more frames while it changes.
fn notch_opacity(id: &ElementId, held: bool, window: &mut Window, cx: &mut App) -> f32 {
    if settings::reduced_motion() {
        return f32::from(u8::from(held));
    }
    let now = Instant::now();
    let key = ElementId::from((id.clone(), "notch"));
    let fade = window.use_keyed_state(key, cx, |_, _| Fade::hidden(now));
    let fade = fade.update(cx, |fade, _| {
        fade.turn(held, now);
        *fade
    });
    if fade.moving(now) {
        window.request_animation_frame();
    }
    fade.opacity(now)
}

fn paint_ticks(
    scrolled: &Scrolled,
    ticks: &Ticks,
    bounds: Bounds<Pixels>,
    notch: f32,
    window: &mut Window,
    cx: &App,
) {
    let (viewport, max, offset) = scrolled.read();
    let track = f32::from(bounds.size.height);
    if thumb(track, viewport, max, offset).is_none() {
        return;
    }
    let thick = zf(TICK);
    let line = |left: Pixels, right: Pixels, at: f32| {
        // Whole inside the track, also at its ends.
        let top = (at - thick / 2.).clamp(0., (track - thick).max(0.));
        Bounds::from_corners(
            point(left, bounds.top() + px(top)),
            point(right, bounds.top() + px(top + thick)),
        )
    };
    for (color, places) in ticks(viewport + max, track, thick, cx) {
        for at in places {
            window.paint_quad(fill(line(bounds.left(), bounds.right(), at), rgb(color)));
        }
    }
    // Beside the bar, so it never hides the mark it is level with.
    if notch > 0. {
        let at = middle(track, viewport, max, offset);
        let shape = line(bounds.left() - zpx(NOTCH), bounds.left(), at);
        let mut color = rgb(ink::white());
        color.a = notch;
        window.paint_quad(fill(shape, color));
    }
}

/// The track under a `thumb` of this RGBA color: the same one, fainter, so it follows any
/// palette.
fn track_color(thumb: u32) -> u32 {
    (thumb & !0xff) | ((thumb & 0xff) / 3)
}

/// Paints the track and the thumb and handles its presses. True while it is held.
fn paint(
    id: &ElementId,
    scrolled: &Scrolled,
    bounds: Bounds<Pixels>,
    axis: Axis,
    shape: Shape,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let across = axis == Axis::Horizontal;
    // Where in the thumb it was taken; survives the frames drawn while dragging.
    let held = window.use_keyed_state(id.clone(), cx, |_, _| None::<f32>);
    let (viewport, max, offset) = scrolled.read();
    // The coordinate the bar runs along.
    let along = move |position: gpui::Point<Pixels>| {
        f32::from(if across { position.x } else { position.y })
    };
    let top = along(bounds.origin);
    let track = f32::from(if across {
        bounds.size.width
    } else {
        bounds.size.height
    });
    let Some((at, length)) = thumb(track, viewport, max, offset) else {
        return false;
    };
    let is_held = held.read(cx).is_some();
    let color = if is_held {
        rgba(ink::thumb_held())
    } else {
        rgba(ink::thumb())
    };
    let (inset, round) = match shape {
        Shape::Square => (0., 0.),
        Shape::Rounded => (2., 4.),
    };
    let thumb = if across {
        Bounds::from_corners(
            point(px(top + at), bounds.origin.y + zpx(inset)),
            point(px(top + at + length), bounds.bottom() - zpx(inset)),
        )
    } else {
        Bounds::from_corners(
            point(bounds.origin.x + zpx(inset), px(top + at)),
            point(bounds.right() - zpx(inset), px(top + at + length)),
        )
    };
    // How far the scrolled area reaches, so it shows where the thumb can go.
    let track_fill = rgba(track_color(ink::thumb()));
    window.paint_quad(fill(bounds, track_fill).corner_radii(zpx(round)));
    window.paint_quad(fill(thumb, color).corner_radii(zpx(round)));

    let drag = {
        let scrolled = scrolled.clone();
        move |pointer: f32, grab: f32, cx: &mut App| {
            let (_, max, _) = scrolled.read();
            scrolled.scroll_to(offset_at(pointer - top - grab, track, length, max), cx);
        }
    };
    window.on_mouse_event({
        let (drag, held) = (drag.clone(), held.clone());
        move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture
                || e.button != MouseButton::Left
                || !bounds.contains(&e.position)
                || OVER.get().is_some_and(|over| over.contains(&e.position))
            {
                return;
            }
            let pointer = along(e.position);
            let on_thumb = pointer >= top + at && pointer <= top + at + length;
            // A press on the track brings the thumb's middle there.
            let grab = if on_thumb {
                pointer - top - at
            } else {
                length / 2.
            };
            held.update(cx, |held, _| *held = Some(grab));
            drag(pointer, grab, cx);
            // Nothing under the bar is selected or pressed.
            cx.stop_propagation();
            window.refresh();
        }
    });
    // The window reports the pointer outside the bar too, so a drag does not let go.
    window.on_mouse_event({
        let held = held.clone();
        move |e: &MouseMoveEvent, phase, window, cx| {
            let Some(grab) = *held.read(cx) else {
                return;
            };
            if phase != DispatchPhase::Capture {
                return;
            }
            if e.pressed_button == Some(MouseButton::Left) {
                drag(along(e.position), grab, cx);
                cx.stop_propagation();
            } else {
                held.update(cx, |held, _| *held = None);
            }
            window.refresh();
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && held.read(cx).is_some() {
            held.update(cx, |held, _| *held = None);
            window.refresh();
        }
    });
    is_held
}

// Only Linux opens windows without a screen.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_is_proportional_never_tiny_and_absent_without_overflow() {
        assert_eq!(thumb(400., 400., 0., 0.), None);
        assert_eq!(thumb(400., 400., 400., 0.), Some((0., 200.)));
        // A very long content still leaves something to grab.
        assert_eq!(thumb(400., 400., 1_000_000., 0.), Some((0., MIN_THUMB)));
        // A track shorter than the minimum is all thumb.
        assert_eq!(thumb(20., 20., 500., 0.), Some((0., 20.)));
    }

    #[test]
    fn the_track_is_a_fainter_thumb_that_still_shows() {
        // Whatever color a palette gives the thumb, light or dark.
        for color in [0xffffff48, 0x00000066] {
            let track = track_color(color);
            assert_eq!(track >> 8, color >> 8);
            assert!((1..color & 0xff).contains(&(track & 0xff)));
        }
    }

    #[test]
    fn a_bar_ends_above_the_arrow_that_covers_its_end() {
        let area = |left: f32, top: f32, right: f32, bottom: f32| {
            Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
        };
        let bar = area(88., 0., 100., 400.);
        assert_eq!(uncovered(bar, None), bar);
        let arrow = area(81., 312., 100., 384.);
        assert_eq!(uncovered(bar, Some(arrow)), area(88., 0., 100., 312.));
        // One beside it, and one that would leave nothing to take.
        assert_eq!(uncovered(bar, Some(area(60., 312., 88., 384.))), bar);
        assert_eq!(uncovered(bar, Some(area(81., 20., 100., 384.))), bar);
    }

    #[test]
    fn both_ends_are_reachable_and_dragging_reverses_the_position() {
        let (track, viewport, max) = (400., 300., 5000.);
        let (top, length) = thumb(track, viewport, max, max).unwrap();
        assert_eq!(top + length, track);
        assert_eq!(offset_at(top, track, length, max), max);
        assert_eq!(offset_at(0., track, length, max), 0.);
        // Past either end stays at that end.
        assert_eq!(offset_at(-50., track, length, max), 0.);
        assert_eq!(offset_at(999., track, length, max), max);
        let (top, _) = thumb(track, viewport, max, 1234.).unwrap();
        assert!((offset_at(top, track, length, max) - 1234.).abs() < 1.);
        assert_eq!(offset_at(10., 20., 20., max), 0.);
    }

    #[test]
    fn the_notch_is_level_with_the_mark_of_the_line_in_the_middle_of_the_screen() {
        // Rows of 10 in a screen of 300: row 114 is in the middle when scrolled to 995.
        let (track, viewport, max) = (400., 300., 9700.);
        let mark = track * (114.5 * 10.) / (viewport + max);
        assert!((middle(track, viewport, max, 995.) - mark).abs() < 0.01);
        // It stays on the thumb at both ends, also when the thumb is longer than its share.
        for offset in [0., max] {
            let (top, length) = thumb(track, viewport, max, offset).unwrap();
            let at = middle(track, viewport, max, offset);
            assert!(at > top && at < top + length, "{at}");
        }
    }

    #[test]
    fn the_notch_fades_in_while_held_and_out_from_where_it_was() {
        let start = Instant::now();
        let at = |share: f32| start + FADE.mul_f32(share);
        let mut fade = Fade::hidden(start);
        assert!(fade.opacity(at(5.)) == 0. && !fade.moving(at(5.)));
        fade.turn(true, start);
        assert!(fade.opacity(start) == 0. && fade.moving(start));
        assert!((fade.opacity(at(0.5)) - 0.5).abs() < 0.01);
        assert!(fade.opacity(at(1.5)) == 1. && !fade.moving(at(1.5)));
        // Holding on does not start it again.
        fade.turn(true, at(0.5));
        assert!((fade.opacity(at(0.75)) - 0.75).abs() < 0.01);
        // Let go before it was all in.
        fade.turn(false, at(0.75));
        assert!((fade.opacity(at(1.)) - 0.5).abs() < 0.01);
        assert!(fade.opacity(at(2.)) == 0. && !fade.moving(at(2.)));
    }

    struct Rows(ListState);

    impl gpui::Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            use gpui::{Styled, div};
            gpui::list(self.0.clone(), |_, _, _| {
                div().h(px(100.)).into_any_element()
            })
            .size_full()
        }
    }

    #[test]
    fn dragging_a_list_bar_moves_the_list() {
        use gpui::AppContext;
        gpui_platform::headless().run(|cx| {
            let list = ListState::new(100, gpui::ListAlignment::Top, px(0.)).measure_all();
            let view = list.clone();
            let size = gpui::size(px(200.), px(400.));
            let options = gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::centered(
                    None, size, cx,
                ))),
                ..Default::default()
            };
            let open = cx.open_window(options, |_, cx| cx.new(|_| Rows(view)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| {
                    let scrolled = Scrolled::List(list.clone());
                    assert_eq!(scrolled.read(), (400., 9600., 0.));
                    scrolled.scroll_to(250., cx);
                    assert_eq!(scrolled.read().2, 250.);
                    cx.quit();
                });
            })
            .detach();
        });
    }
}

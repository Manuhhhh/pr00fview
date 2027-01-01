use super::*;

#[test]
fn arrows_use_each_settings_step_and_stop_at_the_ends() {
    for slider in [
        Slider::Zoom,
        Slider::Size(Face::Text),
        Slider::Leading(Face::Text),
        Slider::Brightness(Face::Text),
        Slider::ColorOpacity(Face::Text),
        Slider::ImageOpacity(Face::Text),
    ] {
        let (min, max, step) = slider.range();
        for key in ["left", "down"] {
            assert_eq!(slider.stepped(key, min), Some(min));
            assert_eq!(slider.stepped(key, max), Some(max - step));
        }
        for key in ["right", "up"] {
            assert_eq!(slider.stepped(key, min), Some(min + step));
            assert_eq!(slider.stepped(key, max), Some(max));
        }
        assert_eq!(slider.stepped("enter", min), None);
        for value in [min, max] {
            assert_eq!(slider.typed(&slider.text(value)), Some(value));
        }
    }
}

#[test]
fn numeric_entry_rejects_malformed_values_instead_of_joining_digits() {
    for bad in ["1.5", "12x3", "1 2", "--4", "", "9px%", "10 px"] {
        assert_eq!(Slider::Zoom.typed(bad), None, "{bad}");
    }
    assert_eq!(Slider::Brightness(Face::Text).typed(" -3 % "), Some(-3));
    assert_eq!(Slider::Zoom.typed("125"), Some(130));
}
#[test]
fn a_pointer_past_either_end_keeps_the_value_at_that_end() {
    assert_eq!(
        Slider::Brightness(Face::Text).at(-3.),
        -i32::from(MAX_BRIGHTNESS)
    );
    assert_eq!(Slider::Brightness(Face::Text).at(0.5), 0);
    assert_eq!(Slider::Zoom.at(9.), i32::from(MAX_ZOOM));
    assert_eq!(Slider::Zoom.at(0.34) % 10, 0);
    assert_eq!(Slider::ColorOpacity(Face::Text).typed("37 %"), Some(37));
    assert_eq!(Slider::ColorOpacity(Face::Text).typed("999"), Some(100));
    assert_eq!(Slider::Zoom.typed("123"), Some(120));
    assert_eq!(Slider::Zoom.typed("abc"), None);
}

#[cfg(target_os = "linux")]
#[test]
fn wheel_reaches_the_page_and_only_a_focused_slider_steps() {
    use crate::ui::editor_regressions::plain_view;
    use gpui::{App, Entity, Keystroke, PlatformInput, ScrollDelta, ScrollEvent, point, px};
    use std::{cell::Cell, path::Path, rc::Rc};

    struct Page(Entity<ReviewView>, Rc<Cell<usize>>);
    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let count = self.1.clone();
            self.0.update(cx, |v, cx| {
                div()
                    .size_full()
                    .track_focus(&v.focus)
                    .on_scroll(move |_, _, _| count.set(count.get() + 1))
                    .child(v.slider(Slider::Zoom, cx))
            })
        }
    }

    fn press(key: &'static str, window: &mut Window, cx: &mut App) {
        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        window.draw(cx).clear(cx);
    }

    let completed = Rc::new(Cell::new(false));
    let ran = completed.clone();
    gpui_platform::headless().run(move |cx| {
        crate::ui::editor::bind_keys(cx);
        let count = Rc::new(Cell::new(0));
        let view = cx.new(|cx| plain_view(Path::new("demo"), "", cx));
        let page = Page(view.clone(), count.clone());
        let open = cx.open_window(Default::default(), move |window, cx| {
            page.0.update(cx, |v, cx| {
                v.show_settings_window(cx);
                v.nav.category = crate::ui::preferences_view::Category::Accessibility;
                window.focus(&v.focus, cx);
                let intercept = cx.listener(ReviewView::intercept);
                cx.intercept_keystrokes(intercept).detach();
            });
            cx.new(|_| page)
        });
        cx.spawn(async move |cx| {
            let handle: gpui::AnyWindowHandle = open.await.unwrap().into();
            let before = settings::zoom();
            handle
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let track = TRACKS.with_borrow(|all| all[&Slider::Zoom]);
                    for x in [track.center().x, track.right() + zpx(20.)] {
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: point(x, track.center().y),
                                delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
                                ..Default::default()
                            }),
                            cx,
                        );
                    }
                    assert_eq!(count.get(), 2);
                    press("right", window, cx);
                    assert_eq!(settings::zoom(), before);
                    press("tab", window, cx);
                    press("shift-right", window, cx);
                    assert_eq!(settings::zoom(), before);
                    press("right", window, cx);
                    assert_eq!(settings::zoom(), before + 10);
                    press("enter", window, cx);
                })
                .unwrap();
            handle
                .update(cx, |_, window, cx| {
                    let input = view.read(cx).nav.field(Field::SliderValue).clone();
                    assert!(input.focus_handle(cx).is_focused(window));
                    input.update(cx, |e, cx| e.reload("130".into(), cx));
                    press("escape", window, cx);
                    assert_eq!(settings::zoom(), before + 10);
                    press("enter", window, cx);
                    input.update(cx, |e, cx| e.reload(before.to_string(), cx));
                    press("enter", window, cx);
                    assert_eq!(settings::zoom(), before);
                    press("enter", window, cx);
                    press("tab", window, cx);
                    assert!(view.read(cx).nav.look.typing.is_none());
                    press("shift-tab", window, cx);
                    press("enter", window, cx);
                    assert_eq!(view.read(cx).nav.look.typing, Some(Slider::Zoom));
                })
                .unwrap();
            ran.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(completed.get());
}

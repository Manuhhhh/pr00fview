//! GPUI presentation of a review. Consumes `Review` data; performs no I/O and no parsing.
use gpui::{
    App, Application, Bounds, Context, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use proofview_core::application::review::{LineMark, Review};

struct ReviewView {
    review: Review,
}

impl ReviewView {
    fn marker(&self, line: usize) -> &'static str {
        match self.review.mark(line) {
            LineMark::NotAFunction => " ",
            LineMark::NoContract => "⬜",
            LineMark::HasSorry => "⚠",
            // Proof checking by Lean arrives in phase 1; this only reflects linking.
            LineMark::Linked => "●",
        }
    }
}

impl Render for ReviewView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let code = self.review.source.lines().enumerate().map(|(i, text)| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w(px(24.))
                        .text_color(rgb(0x6c7086))
                        .child(format!("{}", i + 1)),
                )
                .child(div().w(px(20.)).child(self.marker(i + 1)))
                .child(SharedString::from(text.to_string()))
        });
        let panel = self.review.linked.iter().map(|l| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_3()
                .child(
                    div()
                        .text_color(rgb(0x89b4fa))
                        .child(format!("fn {}", l.function.name)),
                )
                .children(if l.contracts.is_empty() {
                    vec![div().text_color(rgb(0xf9e2af)).child("sin contrato")]
                } else {
                    l.contracts
                        .iter()
                        .map(|c| {
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_color(rgb(0xa6e3a1)).child(c.name.clone()))
                                .child(div().text_color(rgb(0xbac2de)).child(c.statement.clone()))
                        })
                        .collect()
                })
        });
        div()
            .size_full()
            .flex()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .font_family("DejaVu Sans Mono")
            .text_size(px(14.))
            .child(
                div()
                    .id("code")
                    .flex_1()
                    .p_4()
                    .overflow_y_scroll()
                    .children(code),
            )
            .child(
                div()
                    .id("contracts")
                    .w(px(480.))
                    .p_4()
                    .bg(rgb(0x181825))
                    .overflow_y_scroll()
                    .child(div().pb_3().text_color(rgb(0x6c7086)).child("CONTRATOS"))
                    .children(panel),
            )
    }
}

/// Opens the review window and blocks until it closes.
pub fn run(review: Review) {
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("proofview".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| ReviewView { review }),
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}

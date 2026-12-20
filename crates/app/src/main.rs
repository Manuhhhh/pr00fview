//! Spike: read-only Rust source with a contract margin and a theorem panel.
use gpui::{
    App, Application, Bounds, Context, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use verify_core::{lean, link, link::Linked, rust};

struct Review {
    source: String,
    linked: Vec<Linked>,
}

impl Review {
    fn load(rust_path: &str, lean_path: &str, module: &str) -> std::io::Result<Self> {
        let source = std::fs::read_to_string(rust_path)?;
        let theorems = lean::parse_theorems(&std::fs::read_to_string(lean_path)?);
        let linked = link::link(module, &rust::parse_functions(&source), &theorems);
        Ok(Self { source, linked })
    }

    fn marker(&self, line: usize) -> &'static str {
        match self.linked.iter().find(|l| l.function.line == line) {
            None => " ",
            Some(l) if l.contracts.is_empty() => "⬜",
            Some(l) if l.contracts.iter().any(|c| c.has_sorry) => "⚠",
            // Proof checking by Lean arrives in phase 1; this only reflects linking.
            Some(_) => "●",
        }
    }
}

impl Render for Review {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let code = self.source.lines().enumerate().map(|(i, text)| {
            div()
                .flex()
                .gap_3()
                .child(div().w(px(24.)).text_color(rgb(0x6c7086)).child(format!("{}", i + 1)))
                .child(div().w(px(20.)).child(self.marker(i + 1)))
                .child(SharedString::from(text.to_string()))
        });
        let panel = self.linked.iter().map(|l| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_3()
                .child(div().text_color(rgb(0x89b4fa)).child(format!("fn {}", l.function.name)))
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
            .child(div().id("code").flex_1().p_4().overflow_y_scroll().children(code))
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rust_path, lean_path, module] = args.as_slice() else {
        eprintln!("usage: proofview <file.rs> <file.lean> <aeneas-module>");
        std::process::exit(2);
    };
    let review = Review::load(rust_path, lean_path, module).unwrap_or_else(|e| {
        eprintln!("cannot load inputs: {e}");
        std::process::exit(1);
    });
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
            |_, cx| cx.new(|_| review),
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}

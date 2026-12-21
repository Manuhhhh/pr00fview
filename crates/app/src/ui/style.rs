//! Shared drawing primitives for the review window.
use std::ops::Range;

use gpui::{
    Div, ElementId, FontStyle, FontWeight, HighlightStyle, PathBuilder, Stateful, canvas, div,
    point, prelude::*, px, rgb,
};
use proofview_core::domain::{
    highlight::LineSpans,
    standing::{FunctionState, Standing},
    statement::StatementState,
};

pub const PAGE: u32 = 0x090909;
pub const PANEL: u32 = 0x101010;
pub const LINE: u32 = 0x2a2a2a;
pub const SELECTED: u32 = 0x222222;
pub const TEXT: u32 = 0xd4d4d4;
pub const WHITE: u32 = 0xf6f6f6;
pub const MUTED: u32 = 0x999999;
// State colors. They only reinforce the glyph and label; each reads at >= 4.5:1 on PAGE and PANEL.
pub const GREEN: u32 = 0x4ade80;
pub const AMBER: u32 = 0xfbbf24;
pub const RED: u32 = 0xf87171;
pub const BLUE: u32 = 0x60a5fa;
pub const SLATE: u32 = 0x94a3b8;

/// Color of a theorem state. Exhaustive: a new state must pick a color.
pub fn standing_color(standing: Standing) -> u32 {
    match standing {
        Standing::Proved => GREEN,
        Standing::HasSorry => AMBER,
        Standing::Failed => RED,
        Standing::Stale => BLUE,
        Standing::Unverified => SLATE,
    }
}

pub fn function_state_color(state: FunctionState) -> u32 {
    match state {
        FunctionState::NoContract => MUTED,
        FunctionState::Contracts(standing) => standing_color(standing),
    }
}

/// Accepted statements are green; every other state is grey (told apart by glyph and label).
pub fn statement_color(state: StatementState) -> u32 {
    match state {
        StatementState::Unchanged => GREEN,
        StatementState::NoBaseline
        | StatementState::Changed
        | StatementState::New
        | StatementState::Ambiguous => MUTED,
    }
}

pub fn row() -> Div {
    div().flex().items_center()
}

pub fn separator() -> Div {
    div().w(px(1.)).h(px(16.)).bg(rgb(LINE)).flex_none()
}

/// Text glyph of a theorem state. Shape, not color, tells the states apart.
pub fn glyph_text(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => "✓",
        Standing::HasSorry => "!",
        Standing::Failed => "✕",
        Standing::Stale => "~",
        Standing::Unverified => "?",
    }
}

pub fn standing_label(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => "Probada",
        Standing::HasSorry => "Con sorry",
        Standing::Failed => "Fallida",
        Standing::Stale => "Desactualizada",
        Standing::Unverified => "Sin verificar",
    }
}

/// Glyph of a statement state; none equals a `glyph_text` one. Shape, not color.
pub fn statement_glyph(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => "∅",
        StatementState::Unchanged => "=",
        StatementState::Changed => "≠",
        StatementState::New => "+",
        StatementState::Ambiguous => "≈",
    }
}

pub fn statement_label(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => "Sin base",
        StatementState::Unchanged => "Sin cambios",
        StatementState::Changed => "Cambió",
        StatementState::New => "Nuevo",
        StatementState::Ambiguous => "Ambiguo",
    }
}

/// Badge next to a theorem name: what the accepted statements say, apart from its verdict.
pub fn statement_badge(state: StatementState) -> Div {
    row()
        .flex_none()
        .gap(px(6.))
        .text_size(px(12.))
        .child(
            row()
                .flex_none()
                .justify_center()
                .w(px(12.))
                .text_color(rgb(statement_color(state)))
                .font_weight(FontWeight::BOLD)
                .child(statement_glyph(state)),
        )
        .child(
            div()
                .text_color(rgb(statement_color(state)))
                .child(statement_label(state)),
        )
}

/// A small bordered button; the caller adds the click handler when `enabled`.
pub fn small_button(id: impl Into<ElementId>, label: String, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(8.))
        .line_height(px(20.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(LINE))
        .text_size(px(11.))
        .text_color(rgb(if enabled { WHITE } else { 0x606060 }))
        .when(enabled, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgb(SELECTED)))
        })
        .child(label)
}

pub fn function_label(state: FunctionState) -> &'static str {
    match state {
        FunctionState::NoContract => "Sin contrato",
        FunctionState::Contracts(standing) => standing_label(standing),
    }
}

pub fn standing_marker(standing: Standing) -> Div {
    row()
        .flex_none()
        .justify_center()
        .w(px(12.))
        .text_color(rgb(standing_color(standing)))
        .font_weight(FontWeight::BOLD)
        .child(glyph_text(standing))
}

/// Margin and list marker: a hollow ring when nothing is linked, a glyph otherwise.
pub fn marker(state: FunctionState) -> Div {
    match state {
        FunctionState::NoContract => row().flex_none().justify_center().w(px(12.)).child(
            div()
                .flex_none()
                .size(px(8.))
                .rounded_full()
                .border_1()
                .border_color(rgb(MUTED)),
        ),
        FunctionState::Contracts(standing) => standing_marker(standing),
    }
}

pub enum Icon {
    Logo,
    Source,
    Theorem,
    Previous,
    Next,
}

pub fn icon(icon: Icon, color: u32) -> impl IntoElement {
    // Each stroke uses a 16 px grid. The logo pairs two facing pages.
    let lines: &[&[(i8, i8)]] = match icon {
        Icon::Logo => &[
            &[(1, 2), (6, 2), (6, 14), (1, 14), (1, 2)],
            &[(10, 2), (15, 2), (15, 10), (10, 10), (10, 2)],
        ],
        Icon::Source => &[
            &[(5, 4), (1, 8), (5, 12)],
            &[(11, 4), (15, 8), (11, 12)],
            &[(10, 1), (6, 15)],
        ],
        Icon::Theorem => &[&[(3, 1), (3, 15)], &[(3, 8), (14, 8)]],
        Icon::Previous => &[&[(4, 10), (8, 6), (12, 10)]],
        Icon::Next => &[&[(4, 6), (8, 10), (12, 6)]],
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = if matches!(icon, Icon::Logo) {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(px(1.5))
            };
            let at = |(x, y): (i8, i8)| bounds.origin + point(px(x as f32), px(y as f32));
            for line in lines {
                path.move_to(at(line[0]));
                for &p in &line[1..] {
                    path.line_to(at(p));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(px(16.))
    .flex_none()
}

/// GPUI highlights for one line. Only color, bold and italic are used.
pub type Highlights = Vec<(Range<usize>, HighlightStyle)>;

pub fn line_highlights(spans: &LineSpans) -> Highlights {
    spans
        .iter()
        .map(|s| {
            let style = HighlightStyle {
                color: s.color.map(|c| rgb(c).into()),
                font_weight: s.bold.then_some(FontWeight::BOLD),
                font_style: s.italic.then_some(FontStyle::Italic),
                ..Default::default()
            };
            (s.start..s.end, style)
        })
        .collect()
}

/// GPUI highlights for a multi-line `text`, with offsets into the whole text.
pub fn text_highlights(text: &str, lines: &[LineSpans]) -> Highlights {
    let mut at = 0;
    let mut out = Vec::new();
    for (piece, spans) in text.split_inclusive('\n').zip(lines) {
        out.extend(
            line_highlights(spans)
                .into_iter()
                .map(|(r, style)| (r.start + at..r.end + at, style)),
        );
        at += piece.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proofview_core::domain::highlight::Span;

    fn span(start: usize, end: usize, color: Option<u32>, bold: bool, italic: bool) -> Span {
        Span {
            start,
            end,
            color,
            bold,
            italic,
        }
    }

    #[test]
    fn spans_become_color_bold_and_italic_only() {
        let got = line_highlights(&vec![
            span(0, 2, Some(0xff0000), true, false),
            span(3, 5, None, false, true),
        ]);
        assert_eq!(got[0].0, 0..2);
        assert_eq!(got[0].1.color, Some(rgb(0xff0000).into()));
        assert_eq!(got[0].1.font_weight, Some(FontWeight::BOLD));
        assert_eq!(got[0].1.font_style, None);
        assert_eq!(got[0].1.background_color, None);
        assert_eq!(got[1].0, 3..5);
        assert_eq!(got[1].1.color, None);
        assert_eq!(got[1].1.font_weight, None);
        assert_eq!(got[1].1.font_style, Some(FontStyle::Italic));
    }

    #[test]
    fn multi_line_offsets_count_the_terminators() {
        let text = "ab\r\ncd\n\nef";
        let lines = vec![
            vec![span(0, 2, Some(1), false, false)],
            vec![span(1, 2, Some(2), false, false)],
            vec![],
            vec![span(0, 1, Some(3), false, false)],
        ];
        let ranges: Vec<_> = text_highlights(text, &lines)
            .into_iter()
            .map(|h| h.0)
            .collect();
        assert_eq!(ranges, vec![0..2, 5..6, 8..9]);
        assert_eq!(&text[5..6], "d");
        assert_eq!(&text[8..9], "e");
    }

    #[test]
    fn no_spans_means_no_highlights() {
        assert!(line_highlights(&Vec::new()).is_empty());
        assert!(text_highlights("a\nb", &[]).is_empty());
    }

    const STATES: [StatementState; 5] = [
        StatementState::NoBaseline,
        StatementState::Unchanged,
        StatementState::Changed,
        StatementState::New,
        StatementState::Ambiguous,
    ];

    #[test]
    fn statement_badges_have_the_agreed_labels() {
        let labels: Vec<_> = STATES.iter().map(|s| statement_label(*s)).collect();
        assert_eq!(
            labels,
            ["Sin base", "Sin cambios", "Cambió", "Nuevo", "Ambiguo"]
        );
    }

    #[test]
    fn statement_glyphs_are_distinct_from_each_other_and_from_standing_glyphs() {
        let mut glyphs: Vec<_> = STATES.iter().map(|s| statement_glyph(*s)).collect();
        glyphs.extend(
            [
                Standing::Proved,
                Standing::HasSorry,
                Standing::Failed,
                Standing::Stale,
                Standing::Unverified,
            ]
            .map(glyph_text),
        );
        let mut unique = glyphs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), glyphs.len(), "{glyphs:?}");
        assert!(glyphs.iter().all(|g| !g.is_empty()));
    }

    const STANDINGS: [Standing; 5] = [
        Standing::Proved,
        Standing::HasSorry,
        Standing::Failed,
        Standing::Stale,
        Standing::Unverified,
    ];

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let c = ((color >> shift) & 0xff) as f64 / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_state_color_is_readable_on_page_and_panel() {
        let mut colors: Vec<u32> = STANDINGS.map(standing_color).to_vec();
        colors.push(function_state_color(FunctionState::NoContract));
        colors.extend(STATES.map(statement_color));
        for color in colors {
            for background in [PAGE, PANEL] {
                let ratio = contrast(color, background);
                assert!(ratio >= 4.5, "{color:06x} on {background:06x}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn standing_colors_follow_the_agreed_palette() {
        assert_eq!(standing_color(Standing::Proved), GREEN);
        assert_eq!(standing_color(Standing::HasSorry), AMBER);
        assert_eq!(standing_color(Standing::Failed), RED);
        assert_eq!(standing_color(Standing::Stale), BLUE);
        assert_eq!(standing_color(Standing::Unverified), SLATE);
        assert_eq!(function_state_color(FunctionState::NoContract), MUTED);
        for s in STANDINGS {
            assert_eq!(
                function_state_color(FunctionState::Contracts(s)),
                standing_color(s)
            );
        }
        let mut distinct: Vec<_> = STANDINGS.map(standing_color).to_vec();
        distinct.push(MUTED);
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 6);
    }

    #[test]
    fn only_accepted_statements_are_green_and_the_rest_are_grey() {
        assert_eq!(statement_color(StatementState::Unchanged), GREEN);
        assert_eq!(
            statement_color(StatementState::Unchanged),
            standing_color(Standing::Proved)
        );
        for s in [
            StatementState::NoBaseline,
            StatementState::Changed,
            StatementState::New,
            StatementState::Ambiguous,
        ] {
            assert_eq!(statement_color(s), MUTED, "{s:?}");
        }
    }

    #[test]
    fn every_state_keeps_its_glyph_and_label() {
        let glyphs: Vec<_> = STANDINGS.map(glyph_text).to_vec();
        assert_eq!(glyphs, ["✓", "!", "✕", "~", "?"]);
        let labels: Vec<_> = STANDINGS.map(standing_label).to_vec();
        assert_eq!(
            labels,
            [
                "Probada",
                "Con sorry",
                "Fallida",
                "Desactualizada",
                "Sin verificar"
            ]
        );
        let glyphs: Vec<_> = STATES.map(statement_glyph).to_vec();
        assert_eq!(glyphs, ["∅", "=", "≠", "+", "≈"]);
    }
}

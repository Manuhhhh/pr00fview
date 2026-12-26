//! What a Markdown document shows once parsed.
use pr00fview_core::domain::markdown::{Block, Prose};
use verify_core::markdown::parse;

fn plain(text: &str) -> Block {
    Block::Paragraph(Prose {
        text: text.into(),
        ..Prose::default()
    })
}

/// The pieces of a text that are not plain: `b`old, `i`talic, `s`truck, `c`ode, and the link.
fn runs(prose: &Prose) -> Vec<(&str, String, Option<&str>)> {
    prose
        .runs
        .iter()
        .map(|run| {
            let e = run.emphasis;
            let marks = [
                (e.bold, 'b'),
                (e.italic, 'i'),
                (e.struck, 's'),
                (e.code, 'c'),
            ];
            (
                &prose.text[run.range.clone()],
                marks.iter().filter(|m| m.0).map(|m| m.1).collect(),
                run.link.map(|at| prose.links[at].as_str()),
            )
        })
        .collect()
}

#[test]
fn marks_leave_the_text_and_become_runs() {
    let blocks = parse("# A `b`\n\nOne **two *three*** ~~four~~\n[a **b**](x.md) ñ\n");
    let [Block::Heading { level: 1, text }, Block::Paragraph(prose)] = &blocks[..] else {
        panic!("{blocks:?}");
    };
    assert_eq!(text.text, "A b");
    assert_eq!(runs(text), [("b", "c".into(), None)]);
    assert_eq!(prose.text, "One two three four a b ñ");
    assert_eq!(
        runs(prose),
        [
            ("two ", "b".into(), None),
            ("three", "bi".into(), None),
            ("four", "s".into(), None),
            ("a ", String::new(), Some("x.md")),
            ("b", "b".into(), Some("x.md")),
        ]
    );
}

#[test]
fn lists_keep_their_numbers_their_tasks_and_what_they_nest() {
    let blocks = parse("3. one\n   - [x] in\n   - [ ] out\n4. two\n\n   more\n");
    let [
        Block::List {
            first: Some(3),
            items,
        },
    ] = &blocks[..]
    else {
        panic!("{blocks:?}");
    };
    assert_eq!(items[0].checked, None);
    let [
        first,
        Block::List {
            first: None,
            items: tasks,
        },
    ] = &items[0].blocks[..]
    else {
        panic!("{items:?}");
    };
    assert_eq!(first, &plain("one"));
    assert_eq!(
        tasks.iter().map(|t| t.checked).collect::<Vec<_>>(),
        [Some(true), Some(false)]
    );
    assert_eq!(tasks[0].blocks, [plain("in")]);
    assert_eq!(items[1].blocks, [plain("two"), plain("more")]);
}

#[test]
fn code_tables_quotes_rules_and_front_matter_are_blocks() {
    let text = "---\nname: x\n---\n\n```rust,ignore\nfn a() {}\n\n```\n\n| a | b |\n|---|---|\n| 1 | `2` |\n\n---\n\n> [!NOTE]\n> hi\n";
    let blocks = parse(text);
    let code = |language: &str, text: &str| Block::Code {
        language: language.into(),
        text: text.into(),
    };
    assert_eq!(blocks[0], code("yaml", "name: x"));
    assert_eq!(blocks[1], code("rust", "fn a() {}\n"));
    let Block::Table(rows) = &blocks[2] else {
        panic!("{blocks:?}");
    };
    let cells: Vec<Vec<_>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| cell.text.as_str()).collect())
        .collect();
    assert_eq!(cells, [["a", "b"], ["1", "2"]]);
    assert_eq!(blocks[3], Block::Rule);
    let Block::Quote(quote) = &blocks[4] else {
        panic!("{blocks:?}");
    };
    assert!(matches!(&quote[0], Block::Paragraph(p) if p.text == "Note"));
    assert_eq!(quote[1], plain("hi"));
}

#[test]
fn only_images_of_the_workspace_on_their_own_are_shown() {
    let image = |alt: &str, source: &str| Block::Image {
        alt: alt.into(),
        source: source.into(),
    };
    assert_eq!(
        parse("![a](x.png)\n![](d/y.png)\n"),
        [image("a", "x.png"), image("y.png", "d/y.png")]
    );
    assert_eq!(parse("see ![a](x.png)\n"), [plain("see a")]);
    assert_eq!(parse("![a](https://h/x.png)\n"), [plain("a")]);
}

#[test]
fn html_leaves_its_text_and_its_images() {
    let html = "<!-- <p>hidden</p> -->\n<p align=\"center\">\n  <img width=3 alt='L' src=\"l.png\">\n  Hello <b>you</b>\n</p>\n";
    let image = Block::Image {
        alt: "L".into(),
        source: "l.png".into(),
    };
    assert_eq!(parse(html), [image, plain("Hello you")]);
    assert_eq!(parse("a<br>b <i>c</i>\n"), [plain("a\nb c")]);
    // Whatever is cut short neither fails nor shows its tag.
    for broken in ["<p", "<div>\n<img src=", "<div>\n<img src=\"é", "<!-- é"] {
        parse(broken);
    }
}

#[test]
fn deep_nesting_is_joined_instead_of_exhausting_the_stack() {
    fn depth(blocks: &[Block]) -> usize {
        let inner = |block: &Block| match block {
            Block::Quote(blocks) => 1 + depth(blocks),
            Block::List { items, .. } => {
                1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0)
            }
            _ => 0,
        };
        blocks.iter().map(inner).max().unwrap_or(0)
    }
    for mark in ["> ", "- "] {
        let blocks = parse(&format!("{}deep\n\nafter\n", mark.repeat(5_000)));
        assert!(depth(&blocks) <= 12);
        assert_eq!(blocks.last(), Some(&plain("after")));
    }
}

#[test]
fn formulas_read_as_unicode_and_prices_stay_as_written() {
    let text = |source: &str| match &parse(source)[..] {
        [Block::Paragraph(prose)] => prose.text.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(r"Sum $\sum_{i=0}^{n} i^2 \leq \alpha$ holds"),
        "Sum ∑ᵢ₌₀ⁿ i² ≤ α holds"
    );
    assert_eq!(text(r"$$\frac{a+1}{2} \in \mathbb{R}$$"), "(a+1)/2 ∈ ℝ");
    assert_eq!(text(r"$\sqrt{x} \unknown$"), r"√x \unknown");
    assert_eq!(text("It costs $5 and $10."), "It costs $5 and $10.");
    for shell in [
        "Run $HOME/$USER now",
        "Set $PATH:$HOME first",
        "Use $FOO-$BAR",
        "Name $PREFIX_$NAME",
        "Name $prefix_$name",
        "Join $MY_DIR$OTHER",
    ] {
        assert_eq!(text(shell), shell);
    }
}

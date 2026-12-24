//! JavaScript, TypeScript, React and Angular: what each piece of code is colored as.
use pr00fview_core::ports::highlight::Highlighter;
use std::sync::LazyLock;
use verify_core::highlight::SyntectHighlighter;

static COLORS: LazyLock<SyntectHighlighter> = LazyLock::new(|| SyntectHighlighter::new(None));

const KEYWORD: u32 = 0xcc99cc;
const STRING: u32 = 0x99cc99;
const FUNCTION: u32 = 0x6699cc;

/// The color of the first `piece` of `text`; the one of plain text is `None`.
fn color(name: &str, text: &str, piece: &str) -> Option<u32> {
    let spans = COLORS.highlight(name, text);
    let at = text.find(piece).unwrap_or_else(|| panic!("no {piece}"));
    let line = text[..at].matches('\n').count();
    let column = at - text[..at].rfind('\n').map_or(0, |n| n + 1);
    let found = spans[line]
        .iter()
        .find(|s| s.start <= column && column < s.end);
    found.and_then(|s| s.color).filter(|c| *c != 0xd3d0c8)
}

fn all(name: &str, text: &str, expected: &[(&str, Option<u32>)]) {
    for (piece, wanted) in expected {
        let found = color(name, text, piece);
        assert_eq!(found, *wanted, "{piece} in {name}: {found:x?}");
    }
}

#[test]
fn a_module_is_colored_whatever_its_suffix() {
    let code = "import { join } from 'node:path'\nconst a = /['\"]\\s/g.test(x)\nlet late = 1\n\
                m.get('k')\nconst b = `${late ? 'one' : { two: 2 }.two} text`\nawait b\n\
                const half = a / b / 2\nreturn done\n";
    for name in ["a.js", "a.mjs", "a.cjs", "a.ts", "a.mts"] {
        all(
            name,
            code,
            &[
                ("import", Some(KEYWORD)),
                ("'node:path'", Some(STRING)),
                ("let late", Some(KEYWORD)),
                ("get(", Some(FUNCTION)),
                ("late ?", None),
                ("'one'", Some(STRING)),
                (" text`", Some(STRING)),
                ("await b", Some(KEYWORD)),
                ("return done", Some(KEYWORD)),
            ],
        );
    }
}

#[test]
fn react_tells_tags_from_types_and_text_from_code() {
    let code = "type F = <T>(x: T) => T\nconst id = <T,>(x: T) => x\nif (a < b) call<string>(c)\n\
                export function App() {\n  return (\n    <Card.Body title=\"hi\" on={() => go('x')}>\n\
                      for each import, isn't it? &amp;\n      {items.map((i) => <li key={i}>new</li>)}\n\
                      <br /> <></>\n    </Card.Body>\n  )\n}\nconst after = 'end'\n";
    let tag = color("a.html", "<li>x</li>", "li");
    assert!(tag.is_some());
    for name in ["a.tsx", "a.jsx"] {
        all(
            name,
            code,
            &[
                ("(c)", None),
                ("export", Some(KEYWORD)),
                ("Card.Body title", tag),
                ("\"hi\"", Some(STRING)),
                ("go(", Some(FUNCTION)),
                ("'x'", Some(STRING)),
                ("for each", None),
                ("import,", None),
                ("map(", Some(FUNCTION)),
                ("li key", tag),
                ("new</", None),
                ("br />", tag),
                ("const after", Some(KEYWORD)),
                ("'end'", Some(STRING)),
            ],
        );
    }
}

#[test]
fn an_angular_template_colors_its_bindings_and_blocks() {
    let page = "<!-- if note -->\n<app-card *ngIf=\"ready && !gone\" [title]=\"name | upper\" \
                (click)=\"save('all')\" class=\"a {{ kind('b') }} c\" #ref>\n  if this is text\n  \
                {{ user.get('name') }}\n  @if (count() > 1) {\n    <b>many</b>\n  } @else {\n    \
                me@if.com\n  }\n  @let total = sum(1);\n</app-card>\n<script>const x = 'js'</script>\n\
                <style>p { color: red }</style>\n<i>end</i>\n";
    let tag = color("a.html", "<li>x</li>", "li");
    all(
        "component.html",
        page,
        &[
            ("app-card", tag),
            ("*ngIf", Some(FUNCTION)),
            ("[title]", Some(FUNCTION)),
            ("(click)", Some(FUNCTION)),
            ("save(", Some(FUNCTION)),
            ("'all'", Some(STRING)),
            ("a {{", Some(STRING)),
            ("kind(", Some(FUNCTION)),
            (" c\"", Some(STRING)),
            ("if this", None),
            ("get('name", Some(FUNCTION)),
            ("@if (", Some(KEYWORD)),
            ("count(", Some(FUNCTION)),
            ("many", None),
            ("@else", Some(KEYWORD)),
            ("me@if", None),
            ("@let", Some(KEYWORD)),
            ("sum(", Some(FUNCTION)),
            ("const x", Some(KEYWORD)),
            ("'js'", Some(STRING)),
            ("i>end", tag),
        ],
    );
}

//! LaTeX read as Unicode text: symbols, scripts, fractions and roots. It is not typesetting,
//! and what it does not know stays as it was written.

const SYMBOLS: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("varepsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("varphi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("sum", "∑"),
    ("prod", "∏"),
    ("int", "∫"),
    ("infty", "∞"),
    ("partial", "∂"),
    ("nabla", "∇"),
    ("forall", "∀"),
    ("exists", "∃"),
    ("neg", "¬"),
    ("land", "∧"),
    ("wedge", "∧"),
    ("lor", "∨"),
    ("vee", "∨"),
    ("in", "∈"),
    ("notin", "∉"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("supset", "⊃"),
    ("cup", "∪"),
    ("cap", "∩"),
    ("emptyset", "∅"),
    ("leq", "≤"),
    ("le", "≤"),
    ("geq", "≥"),
    ("ge", "≥"),
    ("neq", "≠"),
    ("ne", "≠"),
    ("approx", "≈"),
    ("equiv", "≡"),
    ("sim", "∼"),
    ("cdot", "·"),
    ("times", "×"),
    ("div", "÷"),
    ("pm", "±"),
    ("circ", "∘"),
    ("oplus", "⊕"),
    ("otimes", "⊗"),
    ("to", "→"),
    ("rightarrow", "→"),
    ("leftarrow", "←"),
    ("Rightarrow", "⇒"),
    ("Leftarrow", "⇐"),
    ("iff", "⇔"),
    ("implies", "⇒"),
    ("mapsto", "↦"),
    ("vdash", "⊢"),
    ("models", "⊨"),
    ("top", "⊤"),
    ("bot", "⊥"),
    ("langle", "⟨"),
    ("rangle", "⟩"),
    ("lfloor", "⌊"),
    ("rfloor", "⌋"),
    ("lceil", "⌈"),
    ("rceil", "⌉"),
    ("ldots", "…"),
    ("cdots", "⋯"),
    ("dots", "…"),
    ("quad", "  "),
    ("qquad", "    "),
    ("mathbb{N}", "ℕ"),
    ("mathbb{Z}", "ℤ"),
    ("mathbb{Q}", "ℚ"),
    ("mathbb{R}", "ℝ"),
    ("mathbb{C}", "ℂ"),
    ("left", ""),
    ("right", ""),
    ("log", "log"),
    ("ln", "ln"),
    ("max", "max"),
    ("min", "min"),
    ("sin", "sin"),
    ("cos", "cos"),
    ("lim", "lim"),
];

const SUPER: (&str, &str) = ("0123456789+-=()ni", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱ");
const SUB: (&str, &str) = ("0123456789+-=()aeijkmnx", "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑᵢⱼₖₘₙₓ");

/// How deep groups are read, so a formula of braces cannot exhaust the stack.
const DEEPEST: u8 = 16;

/// Whether what lies between two `$` is a formula, and not two variables of a shell such as
/// `$HOME/$USER`.
pub(super) fn is_formula(tex: &str) -> bool {
    // Names of variables, which hold runs of capitals that no formula without commands does.
    let named = !tex.contains('\\')
        && (tex.as_bytes().windows(2)).any(|two| two.iter().all(u8::is_ascii_uppercase));
    !named
        && !tex.ends_with(['/', ':', '-', '.', '=', ',', '(', '{', '_', '^'])
        && (tex.chars().count() <= 2 || tex.contains(['\\', '^', '_', '=', '<', '>', '+', '(']))
}

pub(super) fn unicode(tex: &str) -> String {
    read(tex, 0)
}

fn read(tex: &str, depth: u8) -> String {
    if depth > DEEPEST {
        return tex.to_owned();
    }
    let mut out = String::new();
    let mut rest = tex;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => command(&mut rest, &mut out, depth),
            '^' | '_' => {
                let (from, to) = if c == '^' { SUPER } else { SUB };
                let script = read(argument(&mut rest), depth + 1);
                let small: Option<String> = script
                    .chars()
                    .map(|c| from.chars().position(|f| f == c))
                    .map(|at| at.and_then(|at| to.chars().nth(at)))
                    .collect();
                match small {
                    Some(small) => out.push_str(&small),
                    None => {
                        out.push(c);
                        out.push_str(&grouped(script));
                    }
                }
            }
            '{' | '}' => {}
            '&' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn command(rest: &mut &str, out: &mut String, depth: u8) {
    let end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    if end == 0 {
        // `\\` ends a line; any other sign stands for itself, and the spacings for a space.
        let Some(sign) = rest.chars().next() else {
            return;
        };
        *rest = &rest[sign.len_utf8()..];
        out.push(match sign {
            '\\' => '\n',
            ',' | ';' | ':' | ' ' => ' ',
            sign => sign,
        });
        return;
    }
    let (name, after) = rest.split_at(end);
    *rest = after;
    match name {
        "frac" | "dfrac" | "tfrac" => {
            let above = grouped(read(argument(rest), depth + 1));
            let below = grouped(read(argument(rest), depth + 1));
            out.push_str(&format!("{above}/{below}"));
        }
        "sqrt" => {
            out.push('√');
            out.push_str(&grouped(read(argument(rest), depth + 1)));
        }
        "text" | "mathrm" | "mathit" | "mathbf" | "operatorname" => {
            out.push_str(argument(rest));
        }
        "mathbb" => {
            let letter = argument(rest);
            let whole = format!("mathbb{{{letter}}}");
            let known = SYMBOLS.iter().find(|s| s.0 == whole);
            out.push_str(known.map_or(letter, |s| s.1));
        }
        name => match SYMBOLS.iter().find(|s| s.0 == name) {
            Some(symbol) => out.push_str(symbol.1),
            None => {
                out.push('\\');
                out.push_str(name);
            }
        },
    }
}

/// What a command or a script applies to: a group in braces, a command or one character.
fn argument<'a>(rest: &mut &'a str) -> &'a str {
    *rest = rest.trim_start();
    let text = *rest;
    let Some(first) = text.chars().next() else {
        return "";
    };
    if first == '{' {
        let mut open = 0;
        for (at, c) in text.char_indices() {
            open += i32::from(c == '{') - i32::from(c == '}');
            if open == 0 {
                *rest = &text[at + 1..];
                return &text[1..at];
            }
        }
        *rest = "";
        return &text[1..];
    }
    let end = match first {
        '\\' => text[1..]
            .find(|c: char| !c.is_ascii_alphabetic())
            .map_or(text.len(), |at| at + 1),
        first => first.len_utf8(),
    };
    *rest = &text[end..];
    &text[..end]
}

/// In parentheses when it is more than one thing.
fn grouped(part: String) -> String {
    match part.chars().all(char::is_alphanumeric) {
        true => part,
        false => format!("({part})"),
    }
}

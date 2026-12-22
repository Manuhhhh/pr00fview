//! A small, deliberately partial grammar for presenting Lean propositions.
//! Never used by linking, baselines, or verification. No elaboration or evaluation.
use pr00fview_core::domain::{
    statement::normalize_statement,
    symbols::{contains_word, is_simple_name},
};

#[derive(Debug, PartialEq)]
pub struct Reading {
    pub parameters: Vec<(String, String)>,
    pub hypotheses: Vec<Formula>,
    pub call: Option<(String, String)>,
    pub conclusion: Formula,
}

#[derive(Debug, PartialEq)]
pub enum Formula {
    Compare(String, char, String),
    And(Vec<Formula>),
    Or(Vec<Formula>),
    Implies(Box<Formula>, Box<Formula>),
    Iff(Box<Formula>, Box<Formula>),
    Quantified(char, String, Box<Formula>),
    Literal(String),
}

/// Byte positions at the current precedence level. Reject unmatched parentheses.
fn top(text: &str, tokens: &str) -> Option<Vec<(usize, char)>> {
    let mut depth = 0usize;
    let mut positions = vec![];
    for (offset, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            _ if depth == 0 && tokens.contains(c) => positions.push((offset, c)),
            _ => {}
        }
    }
    (depth == 0).then_some(positions)
}

fn identifiers(names: &str) -> bool {
    !names.is_empty()
        && names
            .split_whitespace()
            .all(|n| n == "_" || is_simple_name(n))
}

fn formula(text: &str, depth: u8) -> Option<Formula> {
    let text = text.trim();
    if text.is_empty() || depth >= 32 {
        return None;
    }
    let recurse = |part: &str| formula(part, depth + 1);
    if let Some(q @ ('∀' | '∃')) = text.chars().next() {
        let (binder, body) = text[q.len_utf8()..].split_once(',')?;
        let binder = binder.trim();
        let names = binder
            .split_once(':')
            .map_or(binder, |(names, _)| names.trim());
        if !identifiers(names) || binder.contains(['∀', '∃', '→', '↔', '∧', '∨']) {
            return None;
        }
        return Some(Formula::Quantified(
            q,
            binder.into(),
            Box::new(recurse(body)?),
        ));
    }
    if !top(text, "∀∃,")?.is_empty() {
        return None;
    }
    for op in ['↔', '→', '∨', '∧'] {
        let positions = top(text, &op.to_string())?;
        let Some(&(first, _)) = positions.first() else {
            continue;
        };
        if matches!(op, '↔' | '→') {
            let left = Box::new(recurse(&text[..first])?);
            let right = Box::new(recurse(&text[first + op.len_utf8()..])?);
            return Some(if op == '→' {
                Formula::Implies(left, right)
            } else {
                Formula::Iff(left, right)
            });
        }
        let mut start = 0;
        let mut terms = vec![];
        for (at, _) in positions {
            terms.push(recurse(&text[start..at])?);
            start = at + op.len_utf8();
        }
        terms.push(recurse(&text[start..])?);
        return Some(if op == '∧' {
            Formula::And(terms)
        } else {
            Formula::Or(terms)
        });
    }
    let comparisons = top(text, "=≠<>≤≥∈∉")?;
    match comparisons.as_slice() {
        [(at, op)] => {
            let left = text[..*at].trim();
            let right = text[*at + op.len_utf8()..].trim();
            if left.is_empty() || right.is_empty() || left.starts_with('¬') {
                return None;
            }
            Some(Formula::Compare(left.into(), *op, right.into()))
        }
        [] => {
            if let Some(inner) = text.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
                && top(inner, "").is_some()
            {
                return recurse(inner);
            }
            Some(Formula::Literal(text.into()))
        }
        _ => None,
    }
}

// A result witness is useful only when the same name is bound by ∃ and ok.
// Keep the original quantified proposition intact for every other shape.
impl Reading {
    pub fn success_case(&self) -> Option<(&str, &str, &[Formula])> {
        let Formula::Quantified('∃', result, body) = &self.conclusion else {
            return None;
        };
        let Formula::And(items) = body.as_ref() else {
            return None;
        };
        let (Formula::Compare(call, '=', rhs), rest) = items.split_first()? else {
            return None;
        };
        if self.call.is_some()
            || result == "_"
            || !is_simple_name(result)
            || rhs.strip_prefix("ok ") != Some(result.as_str())
            || !is_simple_name(call.split_whitespace().next()?)
            || contains_word(call, result)
        {
            return None;
        }
        Some((call, result, rest))
    }
}

// Read one complete binder, allowing nested parentheses in hypotheses.
fn binder(text: &str) -> Option<(&str, &str, &str)> {
    let mut closers = Vec::new();
    for (at, c) in text.char_indices() {
        match c {
            '(' => closers.push(')'),
            '{' => closers.push('}'),
            '[' => closers.push(']'),
            ')' | '}' | ']' => {
                if closers.pop()? != c {
                    return None;
                }
                if closers.is_empty() {
                    let (names, ty) = text[1..at].split_once(':')?;
                    return Some((names.trim(), ty.trim(), text[at + 1..].trim_start()));
                }
            }
            _ => {}
        }
    }
    None
}

fn universe(ty: &str) -> bool {
    ty == "Type"
        || ty
            .strip_prefix("Type ")
            .is_some_and(|level| is_simple_name(level) || level.parse::<u32>().is_ok())
}

// An arrow between types introduces a function parameter. An arrow between
// propositions must remain an implication, even when the binder is implicit.
fn parameter_type(ty: &str, params: &[(String, String)]) -> bool {
    let type_name = |name: &str| {
        if !is_simple_name(name) || matches!(name, "True" | "False" | "_") {
            return false;
        }
        if let Some((_, kind)) = params
            .iter()
            .rev()
            .find(|(names, _)| names.split_whitespace().any(|n| n == name))
        {
            return universe(kind);
        }
        name.rsplit('.')
            .next()
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_uppercase)
    };
    ty.split('→')
        .map(str::trim)
        .all(|part| universe(part) || (!part.is_empty() && part.split_whitespace().all(type_name)))
}

pub fn parse_reading(statement: &str) -> Option<Reading> {
    if statement.len() > 16384 || statement.contains(['"', '«', '»', '`']) {
        return None;
    }
    let normalized = normalize_statement(statement);
    if normalized.contains("/-")
        || normalized
            .split_whitespace()
            .any(|s| matches!(s, "if" | "then" | "else" | "match" | "fun" | "let" | "by"))
    {
        return None;
    }
    let mut text = normalized.as_str();
    let mut parameters = vec![];
    let mut hypotheses = vec![];
    while text.starts_with(['(', '{', '[']) {
        let (names, ty, rest) = binder(text)?;
        if !identifiers(names) || ty.is_empty() {
            return None;
        }
        if parameter_type(ty, &parameters) {
            parameters.push((names.into(), ty.into()));
        } else {
            let condition = formula(ty, 0)?;
            if matches!(condition, Formula::Literal(_)) {
                return None;
            }
            hypotheses.push(condition);
        }
        text = rest;
    }
    let body = text.strip_prefix(':')?.trim();
    let (call, claim) = if let Some((function, post)) = body.split_once('⦃') {
        let (result, claim) = post.strip_suffix('⦄')?.split_once("=>")?;
        let result = result.trim();
        let function = function.trim();
        if function.is_empty()
            || !top(function, "∧∨→↔=⦃⦄")?.is_empty()
            || !(result == "_" || is_simple_name(result))
        {
            return None;
        }
        (Some((function.into(), result.into())), claim)
    } else {
        (None, body)
    };
    if claim.contains(['⦃', '⦄']) || claim.contains("=>") {
        return None;
    }
    let conclusion = formula(claim, 0)?;
    Some(Reading {
        parameters,
        hypotheses,
        call,
        conclusion,
    })
}

//! Compact bilingual readings of supported statements. No verification claims.
use std::ops::Range;

use crate::language::Language;
use verify_core::reading::{Formula, Reading};

pub struct Summary {
    es: Paragraph,
    en: Paragraph,
}

#[derive(Default)]
pub struct Sections {
    pub call: Option<Range<usize>>,
    pub description: Option<&'static str>,
    pub parameters: Vec<Parameter>,
    pub requirements: Vec<Range<usize>>,
    pub returns: Option<Range<usize>>,
    pub guarantees: Vec<Range<usize>>,
}

pub struct Parameter {
    pub name: Range<usize>,
    pub ty: String,
    pub role: Option<&'static str>,
}

#[derive(Default)]
struct Paragraph {
    sections: Sections,
    text: String,
    variables: Vec<(Range<usize>, usize)>,
}

impl Summary {
    fn paragraph(&self, language: Language) -> &Paragraph {
        match language {
            Language::Spanish => &self.es,
            Language::English => &self.en,
        }
    }

    pub fn sections(&self, language: Language) -> &Sections {
        &self.paragraph(language).sections
    }

    pub fn text(&self, language: Language) -> &str {
        &self.paragraph(language).text
    }

    pub fn variables(&self, language: Language) -> &[(Range<usize>, usize)] {
        &self.paragraph(language).variables
    }
}

pub fn describe(reading: Reading) -> Summary {
    Summary {
        es: render(&reading, Language::Spanish),
        en: render(&reading, Language::English),
    }
}

fn separator(c: char) -> bool {
    !(c.is_alphanumeric() || matches!(c, '_' | '.' | '\''))
}

// In arithmetic, show the value of a scalar by its short name. Leave qualified
// names, projections inside other names and the original Lean source intact.
fn operand(text: &str) -> String {
    text.replace(" * ", " × ")
        .split_inclusive(separator)
        .map(|part| {
            let value = part.trim_end_matches(separator);
            if let Some(base) = value.strip_suffix(".val")
                && !base.is_empty()
                && !base.contains('.')
            {
                format!("{base}{}", &part[value.len()..])
            } else {
                part.to_owned()
            }
        })
        .collect()
}

struct Writer<'a> {
    lang: Language,
    bindings: Vec<&'a str>,
    out: Paragraph,
}

impl<'a> Writer<'a> {
    fn push(&mut self, s: &str) {
        self.out.text.push_str(s);
    }

    // Only Lean fragments can contain variable references. A Spanish "y" inserted
    // between clauses must never inherit the color of the coordinate named y.
    fn expression(&mut self, s: &str) {
        for part in s.split_inclusive(separator) {
            let token = part.trim_end_matches(separator);
            let base = token.split_once('.').map_or(token, |(name, _)| name);
            if let Some(id) = self.bindings.iter().rposition(|&name| name == base) {
                let start = self.out.text.len();
                self.out.variables.push((start..start + base.len(), id));
            }
            self.push(part);
        }
    }

    fn bind(&mut self, names: &'a str, sep: &str) {
        for (i, name) in names.split_whitespace().enumerate() {
            if i > 0 {
                self.push(sep);
            }
            if name != "_" {
                self.bindings.push(name);
            }
            self.expression(name);
        }
    }

    fn join(&mut self, first: bool, last: bool) {
        if !first {
            self.push(if last {
                self.lang.pick(" y ", " and ")
            } else {
                ", "
            });
        }
    }

    fn clause(&mut self, formula: &'a Formula) {
        use Formula::*;
        let lang = self.lang;
        match formula {
            Compare(a, op, b) => {
                self.expression(&operand(a));
                self.push(&format!(" {op} "));
                self.expression(&operand(b));
            }
            And(items) => self.conjunction(items, |_, _| {}),
            Or(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push(lang.pick(" o ", " or "));
                    }
                    self.group(item, !matches!(item, Literal(_) | Compare(..)));
                }
            }
            Implies(a, b) => {
                self.push(lang.pick("si ", "if "));
                self.group(a, !matches!(**a, Compare(..) | Literal(_)));
                let mut consequent = b.as_ref();
                while let Implies(next, rest) = consequent {
                    self.push(lang.pick(" y ", " and "));
                    self.group(next, !matches!(**next, Compare(..) | Literal(_)));
                    consequent = rest;
                }
                self.push(lang.pick(", entonces ", ", then "));
                self.clause(consequent);
            }
            Iff(a, b) => {
                self.group(a, true);
                self.push(lang.pick(" si y solo si ", " if and only if "));
                self.group(b, true);
            }
            Quantified(q, binder, body) => {
                let scope = self.bindings.len();
                let universal = *q == '∀';
                self.push(if universal {
                    lang.pick("para todo ", "for every ")
                } else {
                    lang.pick("existe ", "there is ")
                });
                if let Some((names, ty)) = binder.split_once(':') {
                    self.bind(names, " ");
                    self.push(&format!(" ({})", ty.trim()));
                } else {
                    self.bind(binder, " ");
                }
                self.push(if universal {
                    ", "
                } else {
                    lang.pick(" tal que ", " such that ")
                });
                self.clause(body);
                self.bindings.truncate(scope);
            }
            Literal(s) => self.expression(s),
        }
    }

    // Record the span of each independent condition while writing it. Nested
    // conjunctions under a quantifier, implication or disjunction remain one unit.
    fn conjunction(
        &mut self,
        items: &'a [Formula],
        mut record: impl FnMut(&Formula, Range<usize>),
    ) {
        use Formula::*;
        let mut rest = items;
        while let Some((first, tail)) = rest.split_first() {
            let initial = rest.len() == items.len();
            if let Compare(low, left @ ('≤' | '<'), x) = first
                && let Some(Compare(y, right @ ('≤' | '<'), high)) = tail.first()
                && x == y
            {
                self.join(initial, tail.len() == 1);
                let start = self.out.text.len();
                self.expression(&operand(low));
                self.push(&format!(" {left} "));
                self.expression(&operand(x));
                self.push(&format!(" {right} "));
                self.expression(&operand(high));
                record(first, start..self.out.text.len());
                rest = &tail[1..];
            } else {
                self.join(initial, tail.is_empty());
                let start = self.out.text.len();
                self.group(first, !matches!(first, Literal(_) | Compare(..)));
                record(first, start..self.out.text.len());
                rest = tail;
            }
        }
    }

    fn conditions(
        &mut self,
        f: &'a Formula,
        hypothesis: bool,
        mut record: impl FnMut(&Formula, Range<usize>),
    ) {
        if let Formula::And(items) = f {
            self.conjunction(items, record);
        } else {
            let start = self.out.text.len();
            self.group(f, hypothesis && !matches!(f, Formula::Compare(..)));
            record(f, start..self.out.text.len());
        }
    }

    fn group(&mut self, f: &'a Formula, parentheses: bool) {
        if parentheses {
            self.push("(");
        }
        self.clause(f);
        if parentheses {
            self.push(")");
        }
    }
}

fn render(reading: &Reading, lang: Language) -> Paragraph {
    let mut w = Writer {
        lang,
        bindings: Vec::new(),
        out: Paragraph::default(),
    };
    if !reading.parameters.is_empty() {
        w.push(lang.pick("Para ", "For "));
        for (i, (names, ty)) in reading.parameters.iter().enumerate() {
            w.join(i == 0, i + 1 == reading.parameters.len());
            for (j, name) in names.split_whitespace().enumerate() {
                if j > 0 {
                    w.push(", ");
                }
                let start = w.out.text.len();
                w.bind(name, "");
                w.out.sections.parameters.push(Parameter {
                    name: start..w.out.text.len(),
                    ty: ty.clone(),
                    role: None,
                });
            }
            w.push(&format!(" ({ty})"));
        }
        w.push(", ");
    }
    if !reading.hypotheses.is_empty() {
        w.push(if w.out.text.is_empty() {
            lang.pick("Supongamos ", "Assume ")
        } else {
            lang.pick("supongamos ", "assume ")
        });
        let mut requirements = vec![];
        for (i, h) in reading.hypotheses.iter().enumerate() {
            w.join(i == 0, i + 1 == reading.hypotheses.len());
            w.conditions(h, true, |_, range| requirements.push(range));
        }
        w.out.sections.requirements = requirements;
        w.push(".\n");
    }
    let success = reading.success_case();
    let invocation = reading
        .call
        .as_ref()
        .map(|(call, result)| (call.as_str(), result.as_str()))
        .or_else(|| success.map(|(call, result, _)| (call, result)));
    if let Some((call, result)) = invocation {
        let start = w.out.text.len();
        w.expression(call);
        w.out.sections.call = Some(start..w.out.text.len());
        w.push(lang.pick(" debe devolver ", " must return "));
        if result == "_" {
            w.push(lang.pick("un valor", "a value"));
        } else {
            let start = w.out.text.len();
            if success.is_some() {
                w.push("ok ");
            }
            w.bind(result, " ");
            w.out.sections.returns = Some(start..w.out.text.len());
        }
        w.push(lang.pick(" tal que ", " such that "));
    } else {
        w.push(if w.out.text.ends_with(", ") {
            lang.pick("se cumple que ", "it follows that ")
        } else {
            lang.pick("Se cumple que ", "It follows that ")
        });
    }
    let mut guarantees = vec![];
    let mut definition = None;
    if let Some((_, _, conditions)) = success {
        w.conjunction(conditions, |_, range| guarantees.push(range));
    } else {
        w.conditions(&reading.conclusion, false, |formula, range| {
            if definition.is_none()
                && let Some((_, result)) = &reading.call
                && result != "_"
                && let Formula::Compare(lhs, '=', _) = formula
                && operand(lhs) == *result
            {
                definition = Some(range);
            } else {
                guarantees.push(range);
            }
        });
    }
    w.push(".");
    w.out.sections.guarantees = guarantees;
    if let Some(range) = definition {
        w.out.sections.returns = Some(range);
        describe_index(&mut w.out, lang);
    }
    w.out
}

// Recognize the row-major pattern from its arithmetic and zero-based bounds,
// independent of the module, function and variable names.
fn describe_index(paragraph: &mut Paragraph, lang: Language) {
    let parts = &mut paragraph.sections;
    let text = &paragraph.text;
    let Some(result) = &parts.returns else { return };
    let tokens: Vec<_> = text[result.clone()].split_whitespace().collect();
    let [_, "=", row, "×", columns, "+", column] = tokens.as_slice() else {
        return;
    };
    let bound = |name: &str| {
        let prefix = format!("0 ≤ {name} < ");
        parts
            .requirements
            .iter()
            .find_map(|range| text[range.clone()].strip_prefix(&prefix))
    };
    let Some(rows) = bound(row) else { return };
    if bound(column) != Some(*columns) {
        return;
    }
    let roles = [
        (*column, lang.pick("columna", "column")),
        (*row, lang.pick("fila", "row")),
        (*columns, lang.pick("total de columnas", "column count")),
        (rows, lang.pick("total de filas", "row count")),
    ];
    if !roles.iter().enumerate().all(|(i, (name, _))| {
        !roles[..i].iter().any(|(prev, _)| prev == name)
            && parts
                .parameters
                .iter()
                .any(|p| &text[p.name.clone()] == *name)
    }) {
        return;
    }
    parts.description = Some(lang.pick(
        "Calcula el índice de una celda contando por filas desde 0.",
        "Calculates the zero-based index of a cell in row-major order.",
    ));
    for parameter in &mut parts.parameters {
        parameter.role = roles
            .iter()
            .find(|(name, _)| *name == &text[parameter.name.clone()])
            .map(|(_, role)| *role);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use verify_core::reading::parse_reading;

    #[test]
    fn variable_colors_follow_expressions_and_skip_the_spanish_conjunction() {
        let summary = describe(parse_reading(
            "(x y : I32) (h : 0 ≤ x.val ∧ x.val < y.val) : m.x x y ⦃ i => i.val = y.val + x.val ∧ i.val < y.val ⦄"
        ).unwrap());
        for lang in [Language::Spanish, Language::English] {
            let text = summary.text(lang);
            let marked = summary
                .variables(lang)
                .iter()
                .map(|(range, id)| (&text[range.clone()], *id))
                .collect::<Vec<_>>();
            assert_eq!(
                marked,
                [
                    ("x", 0),
                    ("y", 1),
                    ("x", 0),
                    ("y", 1),
                    ("x", 0),
                    ("y", 1),
                    ("i", 2),
                    ("i", 2),
                    ("y", 1),
                    ("x", 0),
                    ("i", 2),
                    ("y", 1)
                ]
            );
        }
    }

    #[test]
    fn quantified_unicode_variables_do_not_match_parts_of_other_names() {
        let summary = describe(parse_reading(": ∀ α : Nat, α > 0 → α ≠ α1").unwrap());
        let lang = Language::English;
        let spans = summary.variables(lang);
        assert_eq!(spans.len(), 3);
        for (range, id) in spans {
            assert_eq!(&summary.text(lang)[range.clone()], "α");
            assert_eq!(*id, 0);
        }
    }

    #[test]
    fn bounds_are_inclusive_below_and_exclusive_above() {
        let summary = describe(
            parse_reading(
                "(x : I32) (h : 0 ≤ x.val ∧ x.val < 3) : m.f x ⦃ i => i.val = x.val + 1 ⦄",
            )
            .unwrap(),
        );
        assert_eq!(
            summary.text(Language::English),
            "For x (I32), assume 0 ≤ x < 3.\nm.f x must return i such that i = x + 1."
        );
        assert_eq!(
            summary.text(Language::Spanish),
            "Para x (I32), supongamos 0 ≤ x < 3.\nm.f x debe devolver i tal que i = x + 1."
        );
    }
    #[test]
    fn an_implication_keeps_its_scope() {
        let chain = describe(parse_reading(": (P ∨ Q) → R → S").unwrap());
        assert!(
            chain
                .text(Language::English)
                .contains("if (P or Q) and R, then S")
        );
        let summary = describe(parse_reading(": ∀ x : Nat, x > 0 → x ≠ 0 ∧ x ≥ 1").unwrap());
        assert!(
            summary
                .text(Language::English)
                .contains("for every x (Nat), if x > 0, then x ≠ 0 and x ≥ 1")
        );
        assert!(
            summary
                .text(Language::Spanish)
                .contains("para todo x (Nat), si x > 0, entonces x ≠ 0 y x ≥ 1")
        );
    }
    #[test]
    fn qualified_names_are_preserved() {
        assert_eq!(
            operand("x.val + a.valve + M.x.val + I32.max"),
            "x + a.valve + M.x.val + I32.max"
        );
    }

    #[test]
    fn grid_summary_separates_result_from_both_bounds() {
        let summary = describe(parse_reading(
            "(x y cols rows : I32) (hx : 0 ≤ x.val ∧ x.val < cols.val) (hy : 0 ≤ y.val ∧ y.val < rows.val) (hs : rows.val * cols.val + 1 ≤ I32.max) : grid_index.cell_index x y cols ⦃ i => i.val = y.val * cols.val + x.val ∧ 0 ≤ i.val ∧ i.val < rows.val * cols.val ∧ i.val + 1 < rows.val * cols.val + 1 ⦄"
        ).unwrap());
        for lang in [Language::Spanish, Language::English] {
            let parts = summary.sections(lang);
            let read = |range: &Range<usize>| &summary.text(lang)[range.clone()];
            assert_eq!(parts.parameters.len(), 4);
            assert_eq!(
                parts.parameters[0].role,
                Some(lang.pick("columna", "column"))
            );
            assert_eq!(
                parts.requirements.iter().map(read).collect::<Vec<_>>(),
                ["0 ≤ x < cols", "0 ≤ y < rows", "rows × cols + 1 ≤ I32.max"]
            );
            assert_eq!(parts.returns.as_ref().map(read), Some("i = y × cols + x"));
            assert_eq!(
                parts.guarantees.iter().map(read).collect::<Vec<_>>(),
                ["0 ≤ i < rows × cols", "i + 1 < rows × cols + 1"]
            );
        }
    }

    #[test]
    fn conditional_equalities_stay_inside_the_guarantee() {
        let summary =
            describe(parse_reading("(x : Nat) : f x ⦃ i => x > 0 → i = x ∧ i > 0 ⦄").unwrap());
        let parts = summary.sections(Language::English);
        assert_eq!(parts.parameters[0].role, None);
        assert_eq!(parts.guarantees.len(), 1);
        assert_eq!(
            &summary.text(Language::English)[parts.guarantees[0].clone()],
            "if x > 0, then i = x and i > 0"
        );
        assert_eq!(
            parts
                .returns
                .as_ref()
                .map(|r| &summary.text(Language::English)[r.clone()]),
            Some("i")
        );
    }
    #[test]
    fn success_witness_has_a_bilingual_preview_with_conditional_identity() {
        let source = include_str!("../../adapters/tests/fixtures/WallBounds.lean");
        let theorem = &verify_core::lean::parse_theorems(source)[0];
        let summary = describe(parse_reading(&theorem.statement).expect("wall summary"));
        for lang in [Language::Spanish, Language::English] {
            let s = summary.sections(lang);
            let text = summary.text(lang);
            let show = |r: &Range<usize>| &text[r.clone()];
            assert_eq!(s.parameters.len(), 6);
            assert_eq!(s.requirements.len(), 4);
            assert_eq!(s.call.as_ref().map(show), Some("wall.clamp_axis inst v hs"));
            assert_eq!(s.returns.as_ref().map(show), Some("ok r"));
            assert_eq!(s.guarantees.len(), 3);
            assert_eq!(show(&s.guarantees[0]), "L r (N hs) = false");
            assert_eq!(show(&s.guarantees[1]), "L hs r = false");
            let conditional = show(&s.guarantees[2]);
            assert!(conditional.contains("L v (N hs) = false"));
            assert!(conditional.contains("L hs v = false"));
            assert!(conditional.contains(lang.pick("entonces r = v", "then r = v")));
            let ids: Vec<_> = summary
                .variables(lang)
                .iter()
                .filter(|(r, _)| show(r) == "r")
                .map(|(_, id)| *id)
                .collect();
            assert_eq!(ids, [6; 4]);
        }
    }
}

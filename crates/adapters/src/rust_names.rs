//! Scopes for the names the built-in Rust grammar leaves bare: modules, types, traits,
//! variables, qualified calls and macros. Names are told apart by their spelling and by what follows them.
use syntect::parsing::{Scope, ScopeStack, ScopeStackOp, SyntaxReference};

pub(crate) struct RustNames {
    /// Scopes that say where a name is, not what it is.
    bare: [Scope; 9],
    ty: Scope,
    function: Scope,
    constant: Scope,
    macro_call: Scope,
    keyword: Scope,
    operator: Scope,
    root: Scope,
    variable: Scope,
}

impl RustNames {
    /// `None` unless `syntax` is a Rust grammar.
    pub(crate) fn for_syntax(syntax: &SyntaxReference) -> Option<Self> {
        let scope = |name| Scope::new(name).ok();
        if syntax.scope != scope("source.rust")? {
            return None;
        }
        Some(Self {
            bare: [
                scope("source.rust")?,
                scope("meta")?,
                scope("entity.name.impl")?,
                scope("entity.name.struct")?,
                scope("entity.name.enum")?,
                scope("entity.name.trait")?,
                scope("entity.name.type")?,
                scope("entity.name.module")?,
                // `Vec`, `Some`: themes seldom color this scope.
                scope("support.type")?,
            ],
            ty: scope("support.class.rust")?,
            function: scope("support.function.rust")?,
            constant: scope("constant.other.rust")?,
            macro_call: scope("support.macro.rust")?,
            keyword: scope("keyword.other.rust")?,
            operator: scope("keyword.operator")?,
            root: scope("variable.language.rust")?,
            variable: scope("variable.other.rust")?,
        })
    }

    /// `ops` with a scope around each bare name of `line`. `stack` holds the scopes open at
    /// its start. `None` if the operations do not fit the stack.
    pub(crate) fn mark(
        &self,
        line: &str,
        ops: Vec<(usize, ScopeStackOp)>,
        mut stack: ScopeStack,
    ) -> Option<Vec<(usize, ScopeStackOp)>> {
        let mut marked = Vec::with_capacity(ops.len());
        let mut at = 0;
        for (end, op) in ops {
            self.mark_text(line, at, end, &stack, &mut marked);
            stack.apply(&op).ok()?;
            marked.push((end, op));
            at = end;
        }
        self.mark_text(line, at, line.len(), &stack, &mut marked);
        Some(marked)
    }

    fn mark_text(
        &self,
        line: &str,
        mut at: usize,
        end: usize,
        stack: &ScopeStack,
        marked: &mut Vec<(usize, ScopeStackOp)>,
    ) {
        let is_bare = |scope: &Scope| self.bare.iter().any(|bare| bare.is_prefix_of(*scope));
        let in_name = |c: char| c == '_' || c.is_alphanumeric();
        // The grammar takes `_`, `as`, `in`, and the `!` of a macro after a path, for operators.
        let operator = match &line[at..end] {
            "_" => Some(self.variable),
            "as" | "in" => Some(self.keyword),
            "!" if is_macro_bang(&line[at..]) && line[..at].ends_with(in_name) => {
                Some(self.macro_call)
            }
            _ => None,
        };
        if let Some(scope) = operator
            && stack
                .scopes
                .last()
                .is_some_and(|scope| self.operator.is_prefix_of(*scope))
        {
            marked.push((at, ScopeStackOp::Push(scope)));
            marked.push((end, ScopeStackOp::Pop(1)));
            return;
        }
        if at >= end || !stack.scopes.iter().all(is_bare) {
            return;
        }
        while let Some(skipped) = line[at..end].find(in_name) {
            let start = at + skipped;
            let length = line[start..end].find(|c| !in_name(c));
            at = length.map_or(end, |length| start + length);
            if is_macro_bang(&line[at..]) {
                // The `!` belongs to the macro's name, as in the grammar's own scope.
                at = end.min(at + 1);
                marked.push((start, ScopeStackOp::Push(self.macro_call)));
                marked.push((at, ScopeStackOp::Pop(1)));
            } else if let Some(scope) = self.scope_of(&line[..start], &line[start..at], &line[at..])
            {
                marked.push((start, ScopeStackOp::Push(scope)));
                marked.push((at, ScopeStackOp::Pop(1)));
            }
        }
    }

    /// What `name` is, given the text around it. `None` for a number, a label and the end of
    /// an imported path, which may be a module or a function.
    fn scope_of(&self, before: &str, name: &str, after: &str) -> Option<Scope> {
        let after = after.trim_start();
        match name {
            "as" | "async" | "await" | "break" | "const" | "continue" | "dyn" | "else" | "enum"
            | "extern" | "fn" | "for" | "if" | "impl" | "in" | "let" | "loop" | "match" | "mod"
            | "move" | "mut" | "pub" | "ref" | "return" | "static" | "struct" | "trait"
            | "type" | "unsafe" | "use" | "where" | "while" => return Some(self.keyword),
            "true" | "false" => return Some(self.constant),
            "crate" | "super" | "self" => return Some(self.root),
            _ => {}
        }
        if name.trim_start_matches('_').starts_with(char::is_uppercase) {
            let constant = name.len() > 1 && !name.contains(char::is_lowercase);
            return Some(if constant { self.constant } else { self.ty });
        }
        if after.starts_with('(') || after.starts_with("::<") {
            Some(self.function)
        } else if after.starts_with("::") || before.ends_with("mod ") {
            Some(self.ty)
        } else if before.ends_with("::") {
            // A function passed by name, as in `map(str::len)`.
            let imported = before.trim_start().starts_with("use ") || before.contains(" use ");
            (!imported).then_some(self.function)
        } else if name.starts_with(char::is_numeric) || before.ends_with('\'') {
            None
        } else {
            Some(self.variable)
        }
    }
}

/// Whether `after`, the text that follows a name, makes it a macro: `!`, but not `!=`.
fn is_macro_bang(after: &str) -> bool {
    after.starts_with('!') && !after.starts_with("!=")
}

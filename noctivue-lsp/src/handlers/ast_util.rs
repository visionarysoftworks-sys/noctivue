//! Small read-only AST visitors shared by the context-sensitive handlers.
//!
//! The compiler AST is protocol-neutral but large; completion and signature
//! help only need "every expression" / "every statement" walks. Keeping the
//! recursion here (instead of in each handler) means a new expression node is
//! handled once. The walkers are best-effort by design: they visit what the
//! resolved tree contains and never fail.

use compiler::ast::{Block, Expr, FunctionBody, Item, MatchBody, Program, Stmt, StructField};

/// Callbacks invoked for every node the walkers reach. Default methods do
/// nothing, so a visitor only overrides what it needs.
pub(crate) trait AstVisitor {
    fn expr(&mut self, _expr: &Expr) {}
    fn stmt(&mut self, _stmt: &Stmt) {}
}

/// Visit every expression and statement of `program`, including function
/// bodies, match arms, closures, interpolated strings and trailing blocks.
pub(crate) fn visit_program(program: &Program, visitor: &mut impl AstVisitor) {
    for item in &program.items {
        visit_item(item, visitor);
    }
}

fn visit_item(item: &Item, visitor: &mut impl AstVisitor) {
    match item {
        Item::BareDecl(decl) => {
            if let Some(params) = &decl.params {
                visit_param_defaults(params, visitor);
            }
            visit_block(&decl.body, visitor);
        }
        Item::UiModel(decl) => visit_block(&decl.body, visitor),
        Item::UiPulse(decl) => visit_function(decl, visitor),
        Item::UiSurface(decl) => {
            visit_param_defaults(&decl.params, visitor);
            visit_block(&decl.body, visitor);
        }
        Item::UiBind(decl) => {
            visit_expr(&decl.target, visitor);
            visit_block(&decl.body, visitor);
        }
        Item::Function(decl) => visit_function(decl, visitor),
        Item::Task(decl) => visit_block(&decl.body, visitor),
        Item::Trait(_) | Item::Struct(_) | Item::Enum(_) | Item::Alias(_) | Item::Derive(_) => {}
        Item::Impl(block) => {
            for method in &block.methods {
                visit_function(method, visitor);
            }
        }
        Item::Const(decl) => visit_expr(&decl.value, visitor),
        Item::Static(decl) => visit_expr(&decl.value, visitor),
        Item::Mod(decl) => {
            for stmt in &decl.items {
                visit_stmt(stmt, visitor);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            visit_item(inner, visitor)
        }
        Item::ReExport(_) | Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
    }
}

fn visit_function(function: &compiler::ast::FunctionDecl, visitor: &mut impl AstVisitor) {
    visit_param_defaults(&function.params, visitor);
    match &function.body {
        FunctionBody::Block(block) => visit_block(block, visitor),
        FunctionBody::Expr(expr) => visit_expr(expr, visitor),
    }
}

fn visit_param_defaults(params: &[compiler::ast::Param], visitor: &mut impl AstVisitor) {
    for param in params {
        if let Some(default) = &param.default {
            visit_expr(default, visitor);
        }
    }
}

fn visit_block(block: &Block, visitor: &mut impl AstVisitor) {
    for stmt in &block.stmts {
        visit_stmt(stmt, visitor);
    }
}

fn visit_stmt(stmt: &Stmt, visitor: &mut impl AstVisitor) {
    visitor.stmt(stmt);
    match stmt {
        Stmt::Let(decl) => visit_expr(&decl.value, visitor),
        Stmt::Var(decl) => visit_expr(&decl.value, visitor),
        Stmt::State(decl) => visit_expr(&decl.value, visitor),
        Stmt::Assign(decl) => {
            visit_expr(&decl.target, visitor);
            visit_expr(&decl.value, visitor);
        }
        Stmt::Expr(expr) => visit_expr(expr, visitor),
        Stmt::Return(decl) => {
            if let Some(value) = &decl.value {
                visit_expr(value, visitor);
            }
        }
        Stmt::Break(decl) => {
            if let Some(value) = &decl.value {
                visit_expr(value, visitor);
            }
        }
        Stmt::Continue(_) => {}
        Stmt::Defer(decl) => visit_expr(&decl.value, visitor),
        Stmt::If(decl) => {
            visit_expr(&decl.condition, visitor);
            visit_block(&decl.then_block, visitor);
            for (condition, block) in &decl.else_if_clauses {
                visit_expr(condition, visitor);
                visit_block(block, visitor);
            }
            if let Some(block) = &decl.else_block {
                visit_block(block, visitor);
            }
        }
        Stmt::While(decl) => {
            visit_expr(&decl.condition, visitor);
            visit_block(&decl.body, visitor);
        }
        Stmt::Loop(decl) => visit_block(&decl.body, visitor),
        Stmt::For(decl) => {
            visit_expr(&decl.iterable, visitor);
            visit_block(&decl.body, visitor);
        }
        Stmt::UiFor(decl) => {
            visit_expr(&decl.iterable, visitor);
            visit_expr(&decl.key, visitor);
            visit_block(&decl.body, visitor);
        }
        Stmt::UiField(field) => visit_expr(&field.value, visitor),
        Stmt::Match(decl) => {
            visit_expr(&decl.scrutinee, visitor);
            for arm in &decl.arms {
                if let Some(guard) = &arm.guard {
                    visit_expr(guard, visitor);
                }
                match &arm.body {
                    MatchBody::Block(block) => visit_block(block, visitor),
                    MatchBody::Expr(expr) => visit_expr(expr, visitor),
                }
            }
        }
        Stmt::Unsafe(block) | Stmt::TaskGroup(block) => visit_block(block, visitor),
        Stmt::Function(function) => visit_function(function, visitor),
        Stmt::Task(task) => visit_block(&task.body, visitor),
        Stmt::UiEvent(handler) => {
            for capture in &handler.copy_captures {
                visit_expr(&capture.expression, visitor);
            }
            visit_block(&handler.body, visitor);
        }
        Stmt::Struct(_) | Stmt::BareField(_) => {}
        Stmt::Decl(decl) => visit_expr(&decl.value, visitor),
    }
}

fn visit_expr(expr: &Expr, visitor: &mut impl AstVisitor) {
    visitor.expr(expr);
    match expr {
        Expr::Call(call) => {
            visit_expr(&call.callee, visitor);
            for arg in &call.args {
                visit_expr(&arg.value, visitor);
            }
            if let Some(block) = &call.trailing_block {
                visit_block(block, visitor);
            }
        }
        Expr::Member(member) => visit_expr(&member.object, visitor),
        Expr::Index(index) => {
            visit_expr(&index.object, visitor);
            visit_expr(&index.index, visitor);
        }
        Expr::BinOp(binop) => {
            visit_expr(&binop.left, visitor);
            visit_expr(&binop.right, visitor);
        }
        Expr::UnaryOp(unary) => visit_expr(&unary.operand, visitor),
        Expr::Cast(cast) => visit_expr(&cast.expression, visitor),
        Expr::Try(try_expr) => visit_expr(&try_expr.expr, visitor),
        Expr::Range(range) => {
            visit_expr(&range.start, visitor);
            visit_expr(&range.end, visitor);
        }
        Expr::StringInterp(interp) => {
            for part in &interp.parts {
                if let compiler::ast::InterpPart::Expr(expr) = part {
                    visit_expr(expr, visitor);
                }
            }
        }
        Expr::StructLit(lit) => {
            for field in &lit.fields {
                match field {
                    StructField::Named(_, value) => visit_expr(value, visitor),
                    StructField::Spread(value) => visit_expr(value, visitor),
                }
            }
        }
        Expr::ListLit(list) => {
            for element in &list.elements {
                visit_expr(element, visitor);
            }
        }
        Expr::Tuple(elements, _) => {
            for element in elements {
                visit_expr(element, visitor);
            }
        }
        Expr::Closure(closure) => visit_expr(&closure.body, visitor),
        Expr::If(if_expr) => {
            visit_expr(&if_expr.condition, visitor);
            visit_block(&if_expr.then_block, visitor);
            for (condition, block) in &if_expr.else_if_clauses {
                visit_expr(condition, visitor);
                visit_block(block, visitor);
            }
            if let Some(block) = &if_expr.else_block {
                visit_block(block, visitor);
            }
        }
        Expr::Route(route) => {
            visit_expr(&route.scrutinee, visitor);
            for arm in &route.arms {
                if let Some(guard) = &arm.guard {
                    visit_expr(guard, visitor);
                }
                match &arm.body {
                    MatchBody::Block(block) => visit_block(block, visitor),
                    MatchBody::Expr(expr) => visit_expr(expr, visitor),
                }
            }
        }
        Expr::Spread(spread) => visit_expr(&spread.expr, visitor),
        Expr::Literal(_, _) | Expr::Ident(_, _) => {}
    }
}

/// Split `text` on `separator` occurrences at bracket depth zero: commas
/// nested in `()`, `[]`, `{}` or `<>` (and inside string/char literals) do
/// not split. Used for parameter and enum-payload lists.
pub(crate) fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut chars = text.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = (depth - 1).max(0),
            '"' | '\'' => {
                let quote = ch;
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        c if c == quote => break,
                        _ => {}
                    }
                }
            }
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_top_level_ignores_nested_separators() {
        assert_eq!(
            split_top_level("Int, Option<String>, (A, B)", ','),
            vec!["Int", " Option<String>", " (A, B)"]
        );
        assert_eq!(split_top_level("", ','), vec![""]);
        assert_eq!(
            split_top_level("Pair(Int, String)", ','),
            vec!["Pair(Int, String)"]
        );
    }

    /// The walker reaches statements nested in route arms and task blocks.
    #[test]
    fn visitor_reaches_nested_statements() {
        struct Counter {
            routes: usize,
            lets: usize,
            task_groups: usize,
        }
        impl AstVisitor for Counter {
            fn expr(&mut self, expr: &Expr) {
                if matches!(expr, Expr::Route(_)) {
                    self.routes += 1;
                }
            }

            fn stmt(&mut self, stmt: &Stmt) {
                match stmt {
                    Stmt::Let(_) => self.lets += 1,
                    Stmt::TaskGroup(_) => self.task_groups += 1,
                    _ => {}
                }
            }
        }
        let program = compiler::analysis::parse_resolved(
            "shift main():\n    let x: Int <- 1\n    task_group:\n        let inside: Int <- 4\n    route x:\n        1:\n            let y: Int <- 2\n        otherwise:\n            let z: Int <- 3\n",
        );
        let mut counter = Counter {
            routes: 0,
            lets: 0,
            task_groups: 0,
        };
        visit_program(&program, &mut counter);
        assert_eq!(counter.routes, 1);
        assert_eq!(counter.lets, 4);
        assert_eq!(counter.task_groups, 1);
    }
}

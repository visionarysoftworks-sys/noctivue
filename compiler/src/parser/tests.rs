//! Parser unit tests — fixture parsing and BareDecl node emission.

use crate::ast::*;
use crate::diagnostics::DiagnosticSink;
use crate::lexer;
use crate::parser::parse;

// ─── helpers ────────────────────────────────────────────────────────────────

fn parse_clean(src: &str) -> Program {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    assert!(!sink.has_errors(), "lex errors: {:?}", sink.diagnostics());
    let prog = parse(&tokens, &mut sink);
    assert!(!sink.has_errors(), "parse errors: {:?}", sink.diagnostics());
    prog
}

fn parse_with_errors(src: &str) -> (Program, DiagnosticSink) {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let prog = parse(&tokens, &mut sink);
    (prog, sink)
}

fn visibility_inner(item: &Item) -> &Item {
    match item {
        Item::Public(inner) | Item::Private(inner) => visibility_inner(inner),
        other => other,
    }
}

#[test]
fn redesign_core_forms_parse() {
    let prog = parse_clean(
        r#"
archetype Point:
    x: Int
    y: Int

state Region:
    Empty
    Disk(center: Point, radius: Float)

derive twice(value: Int) -> Int: value * 2

derive describe(region: Region) -> String:
    route region:
        Region.Empty: "empty"
        otherwise: "other"

derive incremented(values: List[Int]) -> List[Int]:
    let count: 0
    var age: Int <- 36
    age: age + 1
    values |> map(transform: \value => value + 1)
"#,
    );
    assert_eq!(prog.items.len(), 5);
    assert!(matches!(visibility_inner(&prog.items[0]), Item::Struct(_)));
    assert!(matches!(visibility_inner(&prog.items[1]), Item::Enum(_)));
    assert!(matches!(
        visibility_inner(&prog.items[2]),
        Item::Function(function) if function.effect == FunctionEffect::Pure
    ));
    assert!(matches!(
        visibility_inner(&prog.items[4]),
        Item::Function(function) if function.effect == FunctionEffect::Pure
    ));
    let function = match visibility_inner(&prog.items[4]) {
        Item::Function(function) => function,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &function.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    assert!(matches!(body.stmts[2], Stmt::Assign(_)), "{:?}", body.stmts);
}

#[test]
fn legacy_declarations_are_rejected_with_migration_guidance() {
    for (source, keyword, replacement) in [
        ("fn old() -> Int: 1\n", "fn", "derive or shift"),
        ("struct Point:\n    x: Int\n", "struct", "archetype"),
        ("enum Zone:\n    North\n", "enum", "state"),
        ("trait Show:\n    show(self)\n", "trait", "contract"),
        ("impl Point:\n    fn show(self): 1\n", "impl", "extend"),
        (
            "export derive visible() -> Int: 1\n",
            "export",
            "public by default",
        ),
    ] {
        let (_, sink) = parse_with_errors(source);
        assert!(
            sink.diagnostics().iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("E0103")
                    && diagnostic.message.contains(keyword)
                    && diagnostic.message.contains(replacement)
            }),
            "expected migration guidance for `{keyword}`: {:?}",
            sink.diagnostics()
        );
    }

    let (program, sink) =
        parse_with_errors("fn old():\n    1\narchetype Current:\n    value: Int\n");
    assert_eq!(
        sink.diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E0103"))
            .count(),
        1,
        "one legacy declaration should produce one focused error"
    );
    assert!(matches!(
        program.items.first(),
        Some(Item::Public(inner)) if matches!(inner.as_ref(), Item::Struct(declaration) if declaration.name == "Current")
    ));
}

#[test]
fn derive_trait_syntax_is_selected_by_shape() {
    let (program, sink) = parse_with_errors("derive Clone for S:\n");
    assert!(!sink.has_errors(), "parse errors: {:?}", sink.diagnostics());
    assert!(matches!(
        program.items.first(),
        Some(Item::Derive(derive)) if derive.trait_name == "Clone" && derive.target == "S"
    ));
}

#[test]
fn redesign_assignment_inside_control_flow_parses_as_update() {
    let prog = parse_clean(
        r#"
shift update():
    var value: Int <- 0
    let source: 1
    if true:
        value: source
    value
"#,
    );
    let function = match visibility_inner(&prog.items[0]) {
        Item::Function(function) => function,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &function.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    let condition = match &body.stmts[2] {
        Stmt::If(condition) => condition,
        other => panic!("expected if statement, got {other:?}"),
    };
    match &condition.then_block.stmts[0] {
        Stmt::Assign(assignment) => {
            assert!(matches!(&assignment.target, Expr::Ident(name, _) if name == "value"));
            assert!(matches!(&assignment.value, Expr::Ident(name, _) if name == "source"));
        }
        other => panic!("expected assignment, got {other:?}"),
    }
}

#[test]
fn archetype_layout_directive_is_validated_and_retained() {
    let prog = parse_clean("archetype CPoint:\n    layout: C\n    x: Int\n    y: Int\n");
    match visibility_inner(&prog.items[0]) {
        Item::Struct(archetype) => {
            assert!(archetype.repr_c);
            assert_eq!(archetype.fields.len(), 2);
            assert_eq!(archetype.fields[0].name, "x");
        }
        other => panic!("expected archetype, got {other:?}"),
    }

    for (source, expected) in [
        (
            "archetype Point:\n    x: Int\n    layout: C\n",
            "`layout: C` must be the first item",
        ),
        (
            "archetype Point:\n    layout: Rust\n    x: Int\n",
            "layout directive must be `layout: C`",
        ),
        ("archetype Empty:\n", "archetype body cannot be empty"),
    ] {
        let (_, sink) = parse_with_errors(source);
        assert!(
            sink.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.message.contains(expected)),
            "expected diagnostic containing {expected:?}: {:?}",
            sink.diagnostics()
        );
    }
}

#[test]
fn redesign_shift_is_marked_effectful() {
    let prog = parse_clean("shift load() -> Int: 1\n");
    assert!(matches!(
        visibility_inner(&prog.items[0]),
        Item::Function(function) if function.effect == FunctionEffect::Effectful
    ));
}

#[test]
fn async_modifier_is_preserved_only_for_shift_declarations() {
    let program = parse_clean("async shift synchronize():\n    1\n");
    assert!(matches!(
        visibility_inner(&program.items[0]),
        Item::Function(function) if function.effect == FunctionEffect::Effectful && function.is_async
    ));

    let (program, sink) = parse_with_errors("async derive calculate() -> Int: 1\n");
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0100")),
        "async derive must be rejected: {:?}",
        sink.diagnostics()
    );
    assert!(matches!(
        visibility_inner(&program.items[0]),
        Item::Function(function) if !function.is_async
    ));
}

#[test]
fn async_task_group_and_spawn_parse_as_structured_concurrency_syntax() {
    let program = parse_clean(
        "async shift synchronize():\n    task_group:\n        let upload: spawn upload_batch()\n        await upload?\n",
    );
    let Item::Function(function) = visibility_inner(&program.items[0]) else {
        panic!("expected async function declaration");
    };
    let FunctionBody::Block(body) = &function.body else {
        panic!("expected block body");
    };
    let [Stmt::TaskGroup(group)] = body.stmts.as_slice() else {
        panic!("expected one task_group statement");
    };
    let [Stmt::Let(binding), Stmt::Expr(Expr::Try(awaited))] = group.stmts.as_slice() else {
        panic!("expected spawn binding and propagated awaited task");
    };
    assert!(matches!(
        &binding.value,
        Expr::UnaryOp(UnaryOpExpr {
            op: UnaryOp::Spawn,
            ..
        })
    ));
    assert!(matches!(
        &*awaited.expr,
        Expr::UnaryOp(UnaryOpExpr {
            op: UnaryOp::Await,
            ..
        })
    ));
}

#[test]
fn ui_provider_forms_parse_as_distinct_roles_and_nested_events() {
    let source = r#"import @ui
model Counter:
    value: 0
pulse doubled(counter: Counter) -> Int:
    counter.value * 2
surface CounterView(counter: Counter):
    button(label: "Add"):
        on tap [&mut counter](_event):
            counter.value: counter.value + 1
bind CounterView(Counter):
    window(title: "Counter")
"#;
    let (program, sink) = parse_with_errors(source);
    assert!(
        !sink.has_errors(),
        "parse errors: {:?}\npartial AST: {:#?}",
        sink.diagnostics(),
        program
    );
    assert_eq!(program.items.len(), 4);
    assert!(matches!(
        visibility_inner(&program.items[0]),
        Item::UiModel(model) if model.name == "Counter" && model.body.stmts.len() == 1
    ));
    assert!(matches!(
        visibility_inner(&program.items[1]),
        Item::UiPulse(pulse) if pulse.name == "doubled" && pulse.effect == FunctionEffect::Pure
    ));
    let surface = match visibility_inner(&program.items[2]) {
        Item::UiSurface(surface) => surface,
        other => panic!("expected UI surface, got {other:?}"),
    };
    let Stmt::Expr(Expr::Call(button)) = &surface.body.stmts[0] else {
        panic!("expected button call");
    };
    let button_body = button.trailing_block.as_ref().expect("button children");
    assert!(matches!(
        button_body.stmts.first(),
        Some(Stmt::UiEvent(handler))
            if handler.event == "tap"
                && handler.captures.len() == 1
                && handler.captures[0].mode == CaptureMode::Mutable
                && handler.params[0].name == "_event"
    ));
    assert!(matches!(
        visibility_inner(&program.items[3]),
        Item::UiBind(binding) if matches!(&binding.target, Expr::Call(_))
    ));
}

#[test]
fn ui_provider_event_names_are_checked() {
    let (_, sink) = parse_with_errors(
        "import @ui\nsurface View:\n    button():\n        on hover []():\n            1\n",
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unsupported UI event `hover`")),
        "expected unsupported event diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_provider_parses_keyed_rows_and_copy_captures() {
    let source = r#"import @ui
archetype Task:
    id: Int
model Tasks:
    selected_id: Int <- 0
    items: List[Task] <- []
surface TaskView(tasks: Tasks):
    lazy_column():
        for item in tasks.items key item.id:
            row():
                button(label: "Select"):
                    on tap [&mut tasks, copy item.id as id](_event):
                        tasks.selected_id: id
bind TaskView(Tasks):
    window(title: "Tasks")
"#;
    let (program, sink) = parse_with_errors(source);
    assert!(
        !sink.has_errors(),
        "parse errors: {:?}\npartial AST: {:#?}",
        sink.diagnostics(),
        program
    );
    let surface = match visibility_inner(&program.items[2]) {
        Item::UiSurface(surface) => surface,
        other => panic!("expected UI surface, got {other:?}"),
    };
    let Stmt::Expr(Expr::Call(lazy_column)) = &surface.body.stmts[0] else {
        panic!("expected lazy_column call");
    };
    let builder = match &lazy_column
        .trailing_block
        .as_ref()
        .expect("lazy_column row block")
        .stmts[0]
    {
        Stmt::UiFor(builder) => builder,
        other => panic!("expected keyed UI row builder, got {other:?}"),
    };
    assert_eq!(builder.binding, "item");
    assert!(matches!(
        &builder.key,
        Expr::Member(member) if member.field == "id"
    ));
    let Stmt::Expr(Expr::Call(row)) = &builder.body.stmts[0] else {
        panic!("expected row component");
    };
    let Stmt::Expr(Expr::Call(button)) =
        &row.trailing_block.as_ref().expect("row children").stmts[0]
    else {
        panic!("expected button component");
    };
    let Some(Stmt::UiEvent(handler)) = button
        .trailing_block
        .as_ref()
        .expect("button event block")
        .stmts
        .first()
    else {
        panic!("expected UI event handler");
    };
    assert_eq!(handler.captures.len(), 1);
    assert_eq!(handler.copy_captures.len(), 1);
    assert_eq!(handler.copy_captures[0].name, "id");
    assert!(matches!(
        &handler.copy_captures[0].expression,
        Expr::Member(member) if member.field == "id"
    ));
}

#[test]
fn ui_copy_identifier_remains_captureable_by_name() {
    let (_, sink) = parse_with_errors(
        "import @ui\nsurface View(copy: Int):\n    button():\n        on tap [copy]():\n            copy\n",
    );
    assert!(!sink.has_errors(), "parse errors: {:?}", sink.diagnostics());
}

#[test]
fn aliases_preserve_target_and_generic_parameters() {
    let prog = parse_clean(
        "alias UserId: Int\nalias Batch[T: Copy]: List[T]\nderive first(value: Int <- 0) -> Int: value\n",
    );
    match visibility_inner(&prog.items[0]) {
        Item::Alias(alias) => {
            assert_eq!(alias.name, "UserId");
            assert!(alias.generic_params.is_empty());
            assert!(matches!(
                &alias.target,
                TypeExpr::Named(name, args, _) if name == "Int" && args.is_empty()
            ));
        }
        other => panic!("expected alias, got {other:?}"),
    }
    match visibility_inner(&prog.items[1]) {
        Item::Alias(alias) => {
            assert_eq!(alias.name, "Batch");
            assert_eq!(alias.generic_params.len(), 1);
            assert_eq!(alias.generic_params[0].name, "T");
            assert_eq!(alias.generic_params[0].bounds, vec!["Copy"]);
            assert!(matches!(
                &alias.target,
                TypeExpr::Named(name, args, _) if name == "List" && args.len() == 1
            ));
        }
        other => panic!("expected generic alias, got {other:?}"),
    }
    match visibility_inner(&prog.items[2]) {
        Item::Function(function) => {
            assert!(matches!(
                &function.params[0].default,
                Some(Expr::Literal(Literal::Int(0), _))
            ));
        }
        other => panic!("expected function, got {other:?}"),
    }
}

#[test]
fn redesigned_declarations_are_public_unless_marked_private() {
    let program = parse_clean("derive visible() -> Int: 1\nprivate derive hidden() -> Int: 2\n");
    assert!(matches!(
        &program.items[0],
        Item::Public(inner) if matches!(inner.as_ref(), Item::Function(function) if function.name == "visible")
    ));
    assert!(matches!(
        &program.items[1],
        Item::Private(inner) if matches!(inner.as_ref(), Item::Function(function) if function.name == "hidden")
    ));
}
#[test]
fn contract_extensions_parse_explicit_methods_without_fn() {
    let prog = parse_clean(
        r#"
contract Show:
    show(self: &Self) -> String

extend Point with Show:
    show(self: &Point) -> String:
        "point"
"#,
    );
    let implementation = match visibility_inner(&prog.items[1]) {
        Item::Impl(implementation) => implementation,
        other => panic!("expected extension, got {other:?}"),
    };
    assert_eq!(implementation.methods.len(), 1);
    assert_eq!(implementation.methods[0].name, "show");
    assert_eq!(implementation.methods[0].params[0].name, "self");
    assert_eq!(
        implementation.methods[0].effect,
        FunctionEffect::Unspecified
    );

    let braced = parse_clean(
        "contract Show: { show(self: &Self) -> String }\nextend Point with Show: { show(self: &Point) -> String: \"point\" }\n",
    );
    assert!(
        matches!(visibility_inner(&braced.items[1]), Item::Impl(implementation) if implementation.methods.len() == 1)
    );
}

#[test]
fn route_is_a_value_expression_with_contextual_final_otherwise() {
    let prog = parse_clean(
        r#"
derive classify(value: Bool) -> Int:
    route value:
        true: 1
        otherwise: 0

derive classify_number(value: Int) -> String:
    route value: { 0: "zero"; otherwise: "other" }
"#,
    );
    let function = match visibility_inner(&prog.items[0]) {
        Item::Function(function) => function,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &function.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    let route = match &body.stmts[0] {
        Stmt::Expr(Expr::Route(route)) => route,
        other => panic!("expected route expression, got {other:?}"),
    };
    assert!(route.arms.last().unwrap().is_otherwise);

    let function = match visibility_inner(&prog.items[1]) {
        Item::Function(function) => function,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &function.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    assert!(matches!(
        &body.stmts[0],
        Stmt::Expr(Expr::Route(route)) if route.arms.len() == 2
    ));

    let identifier = parse_clean(
        "derive route_variable() -> String:\n    route route:\n        otherwise: route\n",
    );
    let Item::Function(function) = visibility_inner(&identifier.items[0]) else {
        panic!("expected function");
    };
    let FunctionBody::Block(body) = &function.body else {
        panic!("expected route block");
    };
    let Stmt::Expr(Expr::Route(route)) = &body.stmts[0] else {
        panic!("expected route expression");
    };
    assert!(matches!(
        &route.scrutinee,
        Expr::Ident(name, _) if name == "route"
    ));
    assert!(matches!(
        &route.arms[0].body,
        MatchBody::Expr(Expr::Ident(name, _)) if name == "route"
    ));
}

#[test]
fn inline_control_flow_headers_do_not_consume_body_colon_as_call_sugar() {
    let prog = parse_clean(
        r#"
fn f(n: Int, limit: Int, items: [Int]) -> Int:
    if n < limit: return n
    while n < limit: n += 1
    for item in items: print(item)
    match items:
        _: print("done")
    n
"#,
    );
    let f = match &prog.items[0] {
        Item::Function(f) => f,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &f.body {
        FunctionBody::Block(block) => block,
        FunctionBody::Expr(expr) => panic!("expected block body, got expr {expr:?}"),
    };
    assert!(matches!(body.stmts[0], Stmt::If(_)));
    match &body.stmts[1] {
        Stmt::While(w) => assert!(matches!(w.body.stmts[0], Stmt::Assign(_))),
        other => panic!("expected While, got {other:?}"),
    }
    match &body.stmts[2] {
        Stmt::For(f) => assert_eq!(f.binding, "item"),
        other => panic!("expected For, got {other:?}"),
    }
}

#[test]
fn compound_bitwise_and_shift_assignment_operators_parse() {
    let prog = parse_clean(
        r#"
fn f() -> Int:
    var x = 1
    x &= 3
    x |= 4
    x ^= 5
    x <<= 1
    x >>= 2
    x
"#,
    );
    let f = match &prog.items[0] {
        Item::Function(f) => f,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &f.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    let ops: Vec<AssignOp> = body
        .stmts
        .iter()
        .filter_map(|s| match s {
            Stmt::Assign(a) => Some(a.op.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            AssignOp::AmpEq,
            AssignOp::PipeEq,
            AssignOp::CaretEq,
            AssignOp::ShlEq,
            AssignOp::ShrEq,
        ]
    );
}

#[test]
fn zero_arg_and_typed_closures_parse() {
    let prog = parse_clean(
        r#"
fn f() -> Int:
    let zero = || 42
    let typed = |x: Int, y: String| x
    0
"#,
    );
    let f = match &prog.items[0] {
        Item::Function(f) => f,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &f.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    let zero = match &body.stmts[0] {
        Stmt::Let(l) => &l.value,
        other => panic!("expected Let, got {other:?}"),
    };
    match zero {
        Expr::Closure(c) => {
            assert!(c.params.is_empty());
            assert!(c.param_types.is_empty());
            assert!(c.legacy_implicit_captures);
        }
        other => panic!("expected Closure, got {other:?}"),
    }
    let typed = match &body.stmts[1] {
        Stmt::Let(l) => &l.value,
        other => panic!("expected Let, got {other:?}"),
    };
    match typed {
        Expr::Closure(c) => {
            assert_eq!(c.params, vec!["x".to_string(), "y".to_string()]);
            assert!(c.param_types[0].is_some());
            assert!(c.param_types[1].is_some());
        }
        other => panic!("expected Closure, got {other:?}"),
    }
}

#[test]
fn redesigned_closures_preserve_explicit_capture_modes() {
    let prog = parse_clean(
        r#"
fn f(base: Int, shared: Int) -> Int:
    var mutable = 0
    let callback = \[base, &shared, &mut mutable](value: Int, var other: Int,) => value + other
    0
"#,
    );
    let f = match &prog.items[0] {
        Item::Function(f) => f,
        other => panic!("expected Function, got {other:?}"),
    };
    let body = match &f.body {
        FunctionBody::Block(block) => block,
        other => panic!("expected block body, got {other:?}"),
    };
    let callback = match &body.stmts[1] {
        Stmt::Let(let_stmt) => &let_stmt.value,
        other => panic!("expected Let, got {other:?}"),
    };
    match callback {
        Expr::Closure(closure) => {
            assert!(!closure.legacy_implicit_captures);
            assert_eq!(closure.params, vec!["value", "other"]);
            assert_eq!(closure.param_mutability, vec![false, true]);
            assert!(closure.param_types[0].is_some());
            assert!(closure.param_types[1].is_some());
            assert_eq!(
                closure
                    .captures
                    .iter()
                    .map(|capture| (&*capture.name, capture.mode))
                    .collect::<Vec<_>>(),
                vec![
                    ("base", CaptureMode::Value),
                    ("shared", CaptureMode::Shared),
                    ("mutable", CaptureMode::Mutable),
                ]
            );
        }
        other => panic!("expected Closure, got {other:?}"),
    }
}

#[test]
fn export_extern_c_both_orders_parse() {
    let prog = parse_clean(
        r#"
export extern "C" fn exported_first(value: Int) -> Int:
    value + 1

extern "C" export fn exported_second(value: Int) -> Int:
    value + 1

export extern "C" fn declaration_only(value: Int) -> Int
"#,
    );
    assert_eq!(prog.items.len(), 3);
    for (index, expected) in ["exported_first", "exported_second", "declaration_only"]
        .iter()
        .enumerate()
    {
        match &prog.items[index] {
            Item::Function(f) => {
                assert_eq!(f.name, *expected);
                assert!(f.is_c_abi_export);
                assert!(f.extern_abi.is_none());
            }
            other => panic!("expected Function, got {other:?}"),
        }
    }
}

#[test]
fn missing_closing_delimiter_suggests_a_single_insertion() {
    let (_, sink) = parse_with_errors("fn main():\n    let value = (1 + 2\n");
    let errors: Vec<_> = sink
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .collect();

    assert_eq!(errors.len(), 1, "unexpected parser cascades: {errors:#?}");
    let diagnostic = errors[0];
    assert_eq!(diagnostic.code.as_deref(), Some("E0100"));
    let fix = diagnostic
        .suggested_fix
        .as_ref()
        .expect("missing closing parenthesis should suggest an insertion");
    assert_eq!(fix.replacement, ")");
    assert_eq!(fix.span.start, fix.span.end);
}

fn item_count(prog: &Program) -> usize {
    prog.items.len()
}

fn is_bare_decl(item: &Item) -> bool {
    matches!(item, Item::BareDecl(_))
}

fn bare_decl(item: &Item) -> &BareDecl {
    match item {
        Item::BareDecl(b) => b,
        other => panic!("expected BareDecl, got {:?}", other),
    }
}

// ─── 1. Bare declarations (Rule 3 — the core Phase 0/1 feature) ─────────────

#[test]
fn bare_decl_struct_shaped() {
    // A bare colon-block with only field declarations → BareDecl (not classified yet).
    let prog = parse_clean("User:\n    id: Int\n    name: String\n");
    assert_eq!(item_count(&prog), 1);
    assert!(is_bare_decl(&prog.items[0]), "expected BareDecl");
    let bd = bare_decl(&prog.items[0]);
    assert_eq!(bd.name, "User");
    assert!(bd.params.is_none());
    assert!(bd.return_ty.is_none());
    assert_eq!(bd.body.stmts.len(), 2, "expected 2 field stmts");
}

#[test]
fn bare_decl_function_shaped_with_return_type() {
    // Return type present → still BareDecl at parse time (resolver classifies).
    let prog = parse_clean("calculate(x: Int) -> Int:\n    x * 2\n");
    assert_eq!(item_count(&prog), 1);
    assert!(is_bare_decl(&prog.items[0]));
    let bd = bare_decl(&prog.items[0]);
    assert_eq!(bd.name, "calculate");
    assert!(bd.params.is_some());
    assert!(bd.return_ty.is_some());
}

#[test]
fn bare_decl_zero_params_no_return() {
    // No params, no return type — still BareDecl.
    let prog = parse_clean("Splash:\n    loading_screen()\n");
    assert_eq!(item_count(&prog), 1);
    assert!(is_bare_decl(&prog.items[0]));
    let bd = bare_decl(&prog.items[0]);
    assert_eq!(bd.name, "Splash");
    assert!(bd.params.is_none());
}

#[test]
fn bare_decl_empty_body() {
    // Empty body — valid; will classify as struct in resolver.
    let prog = parse_clean("Empty:\n    // nothing\n");
    assert_eq!(item_count(&prog), 1);
    assert!(is_bare_decl(&prog.items[0]));
}

#[test]
fn bare_decl_compact_form() {
    // Compact single-line body: `double(x: Int) -> Int: x * 2`
    let prog = parse_clean("double(x: Int) -> Int: x * 2\n");
    assert_eq!(item_count(&prog), 1);
    assert!(is_bare_decl(&prog.items[0]));
    let bd = bare_decl(&prog.items[0]);
    assert_eq!(bd.name, "double");
}

// ─── 2. Explicit declarations (Rule 2) ──────────────────────────────────────

#[test]
fn explicit_fn_keyword() {
    let prog = parse_clean("fn add(a: Int, b: Int) -> Int:\n    a + b\n");
    assert_eq!(item_count(&prog), 1);
    assert!(matches!(prog.items[0], Item::Function(_)));
    if let Item::Function(f) = &prog.items[0] {
        assert_eq!(f.name, "add");
        assert_eq!(f.params.len(), 2);
    }
}

#[test]
fn explicit_struct_keyword() {
    let prog = parse_clean("struct Point:\n    x: Float\n    y: Float\n");
    assert_eq!(item_count(&prog), 1);
    assert!(matches!(prog.items[0], Item::Struct(_)));
    if let Item::Struct(s) = &prog.items[0] {
        assert_eq!(s.name, "Point");
        assert_eq!(s.fields.len(), 2);
    }
}

#[test]
fn explicit_enum_keyword() {
    let prog = parse_clean("enum Direction:\n    North\n    South\n    East\n    West\n");
    assert_eq!(item_count(&prog), 1);
    assert!(matches!(prog.items[0], Item::Enum(_)));
    if let Item::Enum(e) = &prog.items[0] {
        assert_eq!(e.name, "Direction");
        assert_eq!(e.variants.len(), 4);
    }
}

#[test]
fn enum_with_payload() {
    let prog = parse_clean(
        "enum Shape:\n    Circle(radius: Float)\n    Rectangle(width: Float, height: Float)\n",
    );
    assert!(matches!(prog.items[0], Item::Enum(_)));
    if let Item::Enum(e) = &prog.items[0] {
        assert_eq!(e.variants.len(), 2);
        assert_eq!(e.variants[0].name, "Circle");
        assert_eq!(e.variants[0].fields.len(), 1);
        assert_eq!(e.variants[1].name, "Rectangle");
        assert_eq!(e.variants[1].fields.len(), 2);
    }
}

#[test]
fn const_decl() {
    let prog = parse_clean("const THEME_BG: String = \"#0b0c10\"\n");
    assert_eq!(item_count(&prog), 1);
    assert!(matches!(visibility_inner(&prog.items[0]), Item::Const(_)));
    if let Item::Const(c) = visibility_inner(&prog.items[0]) {
        assert_eq!(c.name, "THEME_BG");
    }
}

#[test]
fn redesigned_constants_keep_optional_type_annotations() {
    let prog = parse_clean("const ANSWER: Int <- 42\nconst VERSION: \"1.0\"\n");
    assert!(matches!(
        visibility_inner(&prog.items[0]),
        Item::Const(c) if c.ty.is_some()
    ));
    assert!(matches!(
        visibility_inner(&prog.items[1]),
        Item::Const(c) if c.ty.is_none()
    ));
}

// ─── 3. Import declarations ──────────────────────────────────────────────────

#[test]
fn import_simple() {
    let prog = parse_clean("import http\n");
    assert_eq!(prog.imports.len(), 1);
    assert_eq!(prog.imports[0].path, vec!["http"]);
}

#[test]
fn import_with_alias() {
    let prog = parse_clean("import std::io as io\n");
    assert_eq!(prog.imports[0].path, vec!["std", "io"]);
    assert_eq!(prog.imports[0].alias, Some("io".into()));
}

#[test]
fn import_builtin_package() {
    let prog = parse_clean("import @ui\n");
    assert_eq!(prog.imports[0].path, vec!["@ui"]);
    assert_eq!(prog.imports[0].alias, None);
}

#[test]
fn import_builtin_package_module() {
    let prog = parse_clean("import @ui::widget\n");
    assert_eq!(prog.imports[0].path, vec!["@ui", "widget"]);
}

// ─── 4. Statements inside blocks ────────────────────────────────────────────

#[test]
fn let_stmt_in_function() {
    let prog =
        parse_clean("fn greet(name: String) -> String:\n    let msg = \"Hello!\"\n    msg\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::Let(_)));
        }
    }
}

#[test]
fn var_stmt() {
    let prog = parse_clean("fn count():\n    var n = 0\n    n\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::Var(_)));
        }
    }
}

#[test]
fn return_stmt() {
    let prog = parse_clean("fn zero() -> Int:\n    return 0\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::Return(_)));
        }
    }
}

#[test]
fn if_else_stmt() {
    let prog = parse_clean(
        "fn abs(x: Int) -> Int:\n    if x < 0:\n        return 0 - x\n    else:\n        return x\n",
    );
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::If(_)));
        }
    }
}

#[test]
fn for_stmt() {
    let prog = parse_clean("fn sum(items: [Int]):\n    for item in items:\n        item\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::For(_)));
        }
    }
}

#[test]
fn match_stmt() {
    let prog = parse_clean("fn f(x: Int) -> Int:\n    match x:\n        0: 1\n        _: x\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            assert!(matches!(&b.stmts[0], Stmt::Match(_)));
            if let Stmt::Match(m) = &b.stmts[0] {
                assert_eq!(m.arms.len(), 2);
            }
        }
    }
}

// ─── 5. Expressions ─────────────────────────────────────────────────────────

#[test]
fn binary_arithmetic() {
    let prog = parse_clean("fn f() -> Int: 1 + 2 * 3\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Expr(e) = &f.body {
            assert!(matches!(e, Expr::BinOp(_)));
        }
    }
}

#[test]
fn try_operator() {
    let prog = parse_clean("fn f() -> Result<Int, String>:\n    let x = parse(s)?\n    x\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Block(b) = &f.body {
            if let Stmt::Let(l) = &b.stmts[0] {
                assert!(matches!(l.value, Expr::Try(_)));
            }
        }
    }
}

#[test]
fn member_access() {
    let prog = parse_clean("fn f() -> String: user.name\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Expr(e) = &f.body {
            assert!(matches!(e, Expr::Member(_)));
        }
    }
}

#[test]
fn call_result_member_access_inside_call_arguments() {
    let prog = parse_clean(
        "fn f(): assert(navigate(route).current == \"home\", \"navigation should restore route\")\n",
    );
    let Item::Function(function) = &prog.items[0] else {
        panic!("expected function");
    };
    let FunctionBody::Expr(Expr::Call(assertion)) = &function.body else {
        panic!("expected assert call");
    };
    let Expr::BinOp(comparison) = &assertion.args[0].value else {
        panic!("expected field comparison");
    };
    assert!(matches!(
        comparison.left.as_ref(),
        Expr::Member(member)
            if matches!(member.object.as_ref(), Expr::Call(_)) && member.field == "current"
    ));
}

#[test]
fn call_with_named_arg() {
    let prog = parse_clean("fn f(): greet(name: \"Alice\")\n");
    if let Item::Function(f) = &prog.items[0] {
        if let FunctionBody::Expr(e) = &f.body {
            if let Expr::Call(c) = e {
                assert_eq!(c.args[0].label, Some("name".into()));
            }
        }
    }
}

// ─── 6. Parsing fixture files ────────────────────────────────────────────────

#[test]
fn parse_structs_fixture() {
    let src = include_str!("../../../tests/fixtures/structs/basic.nv");
    let prog = parse_clean(src);
    // All top-level items in this file are bare-decl structs or explicit structs.
    assert!(!prog.items.is_empty(), "expected items");
}

#[test]
fn parse_functions_fixture() {
    let src = include_str!("../../../tests/fixtures/functions/basic.nv");
    let prog = parse_clean(src);
    assert!(!prog.items.is_empty(), "expected items");
}

#[test]
fn parse_enums_fixture() {
    let src = include_str!("../../../tests/fixtures/enums_match/basic.nv");
    let prog = parse_clean(src);
    assert!(!prog.items.is_empty(), "expected items");
}

#[test]
fn parse_result_option_fixture() {
    let src = include_str!("../../../tests/fixtures/result_option/basic.nv");
    let prog = parse_clean(src);
    assert!(!prog.items.is_empty(), "expected items");
}

// ─── 7. Ambiguous_decls fixtures — BareDecl emitted correctly ───────────────

#[test]
fn ambiguous_struct_minimal_is_bare_decl() {
    let src = include_str!("../../../tests/fixtures/ambiguous_decls/struct_minimal.nv");
    let prog = parse_clean(src);
    let bare: Vec<_> = prog.items.iter().filter(|i| is_bare_decl(i)).collect();
    assert!(!bare.is_empty(), "expected at least one BareDecl");
    // The BareDecl for Item should have no params and no return type.
    let bd = bare_decl(bare[0]);
    assert_eq!(bd.name, "Item");
    assert!(bd.params.is_none());
    assert!(bd.return_ty.is_none());
}

#[test]
fn ambiguous_function_minimal_is_bare_decl() {
    let src = include_str!("../../../tests/fixtures/ambiguous_decls/function_minimal.nv");
    let prog = parse_clean(src);
    let bare: Vec<_> = prog.items.iter().filter(|i| is_bare_decl(i)).collect();
    assert!(!bare.is_empty(), "expected BareDecl");
    // `identity` has a return type — still BareDecl at parse time.
    let bd = bare_decl(bare[0]);
    assert_eq!(bd.name, "identity");
    assert!(bd.return_ty.is_some(), "expected return type in BareDecl");
}

#[test]
fn ambiguous_cycle_fixtures_parse_without_errors() {
    // The classification cycle is a resolver-level error, not a parse-level error.
    // All three cycle fixtures must parse cleanly (producing BareDecls).
    for (name, src) in [
        (
            "cycle_self",
            include_str!("../../../tests/fixtures/ambiguous_decls/cycle_self.nv"),
        ),
        (
            "cycle_direct",
            include_str!("../../../tests/fixtures/ambiguous_decls/cycle_direct.nv"),
        ),
        (
            "cycle_indirect",
            include_str!("../../../tests/fixtures/ambiguous_decls/cycle_indirect.nv"),
        ),
    ] {
        let (prog, sink) = parse_with_errors(src);
        assert!(
            !sink.has_errors(),
            "fixture `{name}` should parse without errors (cycles are resolver errors): {:?}",
            sink.diagnostics()
        );
        let bare: Vec<_> = prog.items.iter().filter(|i| is_bare_decl(i)).collect();
        assert!(!bare.is_empty(), "fixture `{name}` expected BareDecl items");
    }
}

// ─── 8. Targeted: inline if-else ────────────────────────────────────────────

#[test]
fn inline_if_else_single_line() {
    let src = "fn f(x: String) -> String:\n    if x.starts_with(\"+\"): \"up\" else: \"down\"\n";
    let prog = parse_clean(src);
    assert_eq!(item_count(&prog), 1);
}

#[test]
fn minimal_if_else() {
    // Bare if-else in a function body, indented
    let src = "fn f() -> Int:\n    if true: 1 else: 2\n";
    let (prog, sink) = parse_with_errors(src);
    assert!(!sink.has_errors(), "errors: {:?}", sink.diagnostics());
    let _ = prog;
}

#[test]
fn if_else_call_condition() {
    let src = "fn f(s: String) -> String:\n    if s.starts_with(\"+\"): \"up\" else: \"down\"\n";
    let (prog, sink) = parse_with_errors(src);
    assert!(!sink.has_errors(), "errors: {:?}", sink.diagnostics());
    let _ = prog;
}

#[test]
fn parse_dashboard_nonui_fixture() {
    let src = include_str!("../../../tests/fixtures/dashboard_nonui.nv");
    let prog = parse_clean(src);
    assert!(!prog.items.is_empty(), "expected items");
}

#[test]
fn task_decl_top_level() {
    // Explicit `task` form parses to Item::Task (never BareDecl).
    let prog = parse_clean("task fetch(url: String):\n    sleep_builtin(50)\n");
    assert_eq!(item_count(&prog), 1);
    match &prog.items[0] {
        Item::Task(t) => {
            assert_eq!(t.name, "fetch");
            assert_eq!(t.params.len(), 1);
            assert_eq!(t.params[0].name, "url");
            assert_eq!(t.body.stmts.len(), 1);
        }
        other => panic!("expected Task, got {:?}", other),
    }
}

#[test]
fn task_decl_no_parens_and_local() {
    // Parens are optional; `task` also parses at statement level.
    let prog = parse_clean("task w:\n    1\n");
    match &prog.items[0] {
        Item::Task(t) => assert!(t.params.is_empty()),
        other => panic!("expected Task, got {:?}", other),
    }
    let prog = parse_clean("fn main():\n    task inner():\n        1\n    inner()\n");
    assert_eq!(item_count(&prog), 1);
}

#[test]
fn nested_list_field_vs_list_value() {
    // `headers: [[String]]` is a struct field (known type behind the
    // inner `[`); `matrix: [[1, 2]]` is a Decl with a list value.
    let prog = parse_clean("S:\n    headers: [[String]]\n");
    match &prog.items[0] {
        Item::BareDecl(b) => assert_eq!(b.body.stmts.len(), 1),
        other => panic!("expected BareDecl, got {:?}", other),
    }
    let prog = parse_clean("fn main():\n    matrix: [[1, 2]]\n");
    assert_eq!(item_count(&prog), 1);
}

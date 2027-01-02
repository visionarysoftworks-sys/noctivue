//! Type-checker unit tests.
//!
//! Tests cover all fixture files referenced in the Phase 1 spec:
//! - `structs/basic.nv`          — struct lowering, field types
//! - `functions/basic.nv`        — function checking, return types, bindings
//! - `enums_match/basic.nv`      — enum lowering, match statements
//! - `result_option/basic.nv`    — Option/Result, `?`, coalescing

use std::path::Path;

use crate::diagnostics::DiagnosticSink;
use crate::hir::{self, Ty};
use crate::lexer;
use crate::parser::parse;
use crate::resolver::resolve;
use crate::typeck::typecheck;

// ─── helpers ─────────────────────────────────────────────────────────────────

/// Lex → parse → resolve → typecheck a fixture file.
/// Returns `(hir::Module, DiagnosticSink)`.
fn typecheck_fixture(relative_path: &str) -> (hir::Module, DiagnosticSink) {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent().expect("workspace root");
    let full_path = workspace_root.join(relative_path);

    let source = std::fs::read_to_string(&full_path)
        .unwrap_or_else(|e| panic!("could not read fixture {relative_path}: {e}"));

    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(&source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    (module, sink)
}

fn has_errors(sink: &DiagnosticSink) -> bool {
    sink.has_errors()
}

fn error_codes(sink: &DiagnosticSink) -> Vec<String> {
    sink.diagnostics()
        .iter()
        .filter_map(|d| d.code.clone())
        .collect()
}

fn typecheck_source(source: &str) -> DiagnosticSink {
    let (_, sink) = typecheck_source_module(source);
    sink
}

fn typecheck_source_module(source: &str) -> (hir::Module, DiagnosticSink) {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    (module, sink)
}

#[test]
fn ui_binds_fail_explicitly_until_a_render_host_is_connected() {
    let source = r#"import @ui
model Counter:
    value: 0
pulse doubled(counter: Counter) -> Int:
    counter.value * 2
surface CounterView(counter: Counter):
    button(label: "Add"):
        on tap [&mut counter](_event):
            counter.value += 1
bind CounterView(Counter):
    window("Counter")
"#;
    let sink = typecheck_source(source);
    let ui_errors: Vec<_> = sink
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E0210"))
        .collect();
    assert_eq!(ui_errors.len(), 1, "diagnostics: {:?}", sink.diagnostics());
    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
        "valid UI source should have no component or event type errors: {:?}",
        sink.diagnostics()
    );
    assert!(
        ui_errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("no executable render host")),
        "expected explicit render-host diagnostic"
    );
}

#[test]
fn unbound_ui_surface_is_typechecked_without_a_runtime_lowering_error() {
    let (module, sink) = typecheck_source_module(
        r#"import @ui
surface Status:
    text(value: "Ready")
"#,
    );
    assert!(
        sink.diagnostics().is_empty(),
        "an unbound declarative surface should typecheck without requiring runtime lowering: {:?}",
        sink.diagnostics()
    );
    assert_eq!(module.ui_surfaces.len(), 1);
    assert_eq!(module.ui_surfaces[0].name, "Status");
}

#[test]
fn ui_runtime_gate_does_not_mask_component_type_errors() {
    let sink = typecheck_source(
        r#"import @ui
model Counter:
    value: Int <- 0
surface CounterView(counter: Counter):
    button(label: 42)
bind CounterView(Counter):
    window(title: "Counter")
"#,
    );
    let codes = sink
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| diagnostic.code.as_deref())
        .collect::<Vec<_>>();

    assert_eq!(
        codes.iter().filter(|code| **code == "E0200").count(),
        1,
        "the invalid button label must remain a type error: {:?}",
        sink.diagnostics()
    );
    assert_eq!(
        codes.iter().filter(|code| **code == "E0210").count(),
        1,
        "the bind must remain blocked until executable lowering exists: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn async_shift_and_await_fail_closed_until_task_groups_are_lowered() {
    let async_source = typecheck_source("async shift synchronize():\n    1\n");
    assert!(
        async_source
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0212")),
        "async shifts must not silently compile synchronously: {:?}",
        async_source.diagnostics()
    );

    let sync_await = typecheck_source("shift synchronize():\n    await 1\n");
    assert!(
        sync_await
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0213")),
        "await outside async execution must be rejected: {:?}",
        sync_await.diagnostics()
    );

    let async_closure = typecheck_source(
        "async shift launch():\n    let callback = \\[]() => await 1\n    1\n",
    );
    assert!(
        async_closure
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0213")),
        "a non-async closure must not inherit its enclosing async context: {:?}",
        async_closure.diagnostics()
    );
}

#[test]
fn task_group_and_spawn_require_async_task_scope() {
    let invalid = typecheck_source(
        "async shift work() -> Int: 1\nshift run():\n    task_group:\n        let child: spawn work()\n",
    );
    assert!(
        invalid
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E0214"))
            .count()
            == 1,
        "task groups and spawn outside async execution must be rejected: {:?}",
        invalid.diagnostics()
    );

    let (module, valid_scope_but_unlowered) = typecheck_source_module(
        "async shift work() -> Result<Int, String>: Ok(1)\nasync shift run():\n    task_group:\n        let child: spawn work()\n        await child?\n",
    );
    assert!(
        valid_scope_but_unlowered
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0212")),
        "async task groups must remain blocked until runtime lowering exists: {:?}",
        valid_scope_but_unlowered.diagnostics()
    );
    assert!(
        valid_scope_but_unlowered
            .diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("E0214")),
        "well-scoped async task groups must not be misdiagnosed: {:?}",
        valid_scope_but_unlowered.diagnostics()
    );
    let run = module
        .functions
        .iter()
        .find(|function| function.name == "run")
        .expect("async run function");
    assert!(run.is_async);
    let [hir::items::TypedStmt {
        kind: hir::items::TypedStmtKind::TaskGroup(group),
        ..
    }] = run.body.as_slice()
    else {
        panic!("expected task-group HIR");
    };
    assert!(matches!(
        &group[0].kind,
        hir::items::TypedStmtKind::Let {
            ty: Ty::TaskHandle(inner),
            ..
        } if matches!(inner.as_ref(), Ty::Result(ok, err)
            if **ok == Ty::Int && **err == Ty::String)
    ));
    assert!(matches!(
        &group[1].kind,
        hir::items::TypedStmtKind::Expr(value)
            if value.ty == Ty::Int
                && matches!(&value.kind, hir::items::TypedExprKind::Try(inner)
                    if matches!(&inner.kind, hir::items::TypedExprKind::UnaryOp {
                        op: crate::ast::UnaryOp::Await,
                        operand,
                    } if matches!(&operand.ty, Ty::TaskHandle(_))))
    ));
}

#[test]
fn async_calls_must_be_the_spawn_target() {
    let direct = typecheck_source(
        "async shift work() -> Int: 1\nshift run():\n    work()\n",
    );
    assert!(
        direct
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0215")),
        "direct async call must require spawn: {:?}",
        direct.diagnostics()
    );

    let nested = typecheck_source(
        "async shift value() -> Int: 1\n\
         async shift work(input: Int) -> Int: input\n\
         async shift run():\n\
             task_group:\n\
                 let child: spawn work(value())\n",
    );
    assert!(
        nested
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0215")),
        "nested async call must not inherit spawn permission: {:?}",
        nested.diagnostics()
    );
}

#[test]
fn ui_declarations_require_an_explicit_provider_import() {
    let sink = typecheck_source(
        r#"model Counter:
    value: Int <- 0
surface CounterView(counter: Counter):
    text(value: "Counter")
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0211")),
        "expected only the missing provider-import diagnostic: {:?}",
        sink.diagnostics()
    );
    assert_eq!(sink.diagnostics().len(), 2);
}

#[test]
fn ui_model_fields_and_pulses_typecheck_against_model_types() {
    let source = r#"import @ui
model Counter:
    value: Int <- 1
pulse doubled(counter: Counter) -> Int:
    counter.value * 2
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        sink.diagnostics().is_empty(),
        "unexpected model or pulse diagnostic: {:?}",
        sink.diagnostics()
    );
    let pulse = module
        .functions
        .iter()
        .find(|function| function.name == "doubled")
        .expect("pulse should be lowered as a typed pure function");
    assert_eq!(pulse.return_ty, Ty::Int);
    assert_eq!(
        module.ui_pulses[0].dependencies,
        vec![hir::items::UiPulseDependency {
            model: "counter".into(),
            field: "value".into(),
        }]
    );
}

#[test]
fn ui_pulse_dependencies_include_called_pulses_and_reject_cycles() {
    let source = r#"import @ui
model Counter:
    value: Int <- 1
pulse doubled(counter: Counter) -> Int:
    counter.value * 2
pulse displayed(counter: Counter) -> Int:
    doubled(counter) + 1
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    let displayed = module
        .ui_pulses
        .iter()
        .find(|pulse| pulse.name == "displayed")
        .expect("called pulse metadata");
    assert_eq!(
        displayed.dependencies,
        vec![hir::items::UiPulseDependency {
            model: "counter".into(),
            field: "value".into(),
        }]
    );

    let cyclic = typecheck_source(
        r#"import @ui
model Counter:
    value: Int <- 1
pulse first(counter: Counter) -> Int:
    second(counter)
pulse second(counter: Counter) -> Int:
    first(counter)
"#,
    );
    assert!(
        cyclic
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("UI pulse dependency cycle") }),
        "expected pulse cycle diagnostic: {:?}",
        cyclic.diagnostics()
    );
}

#[test]
fn ui_models_are_registered_as_runtime_structs() {
    let source = r#"import @ui
model Counter:
    value: Int <- 1
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    let nir = crate::nir::lowering::lower(module);

    assert_eq!(
        nir.struct_fields.get("Counter"),
        Some(&vec![("value".to_string(), Ty::Int)])
    );
    assert!(sink.diagnostics().is_empty(), "diagnostics: {:?}", sink.diagnostics());
}

#[test]
fn ui_model_field_initializers_are_checked_and_fields_must_be_unique() {
    let sink = typecheck_source(
        r#"import @ui
model Counter:
    value: Int <- "not an integer"
    value: Int <- 1
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("UI model field initializer")),
        "expected initializer type mismatch: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("declares field `value` more than once")),
        "expected duplicate field diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_components_enforce_properties_and_child_contracts() {
    let sink = typecheck_source(
        r#"import @ui
surface View:
    button(label: 4)
    scroll():
        text(value: "one")
        text(value: "two")
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("UI component property")),
        "expected property type diagnostic: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("requires exactly one child")),
        "expected child cardinality diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_icon_and_asset_strings_coerce_to_validated_hir_values() {
    let source = r#"import @ui
model Assets:
    logo_path: String <- "assets/logo.png"
surface View(assets: Assets):
    icon(name: "search")
    image(source: assets.logo_path, alt: "Brand mark")
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
        "unexpected icon or asset validation error: {:?}",
        sink.diagnostics()
    );
    let hir::items::UiNode::Component {
        properties: icon_properties,
        ..
    } = &module.ui_surfaces[0].body[0]
    else {
        panic!("expected icon component");
    };
    assert_eq!(icon_properties[0].ty, Ty::Named("IconName".into(), Vec::new()));
    assert_eq!(
        icon_properties[0].coercion,
        Some(hir::items::UiValueCoercion::IconName)
    );
    let hir::items::UiNode::Component {
        properties: image_properties,
        ..
    } = &module.ui_surfaces[0].body[1]
    else {
        panic!("expected image component");
    };
    assert_eq!(image_properties[0].ty, Ty::Named("AssetRef".into(), Vec::new()));
    assert_eq!(
        image_properties[0].coercion,
        Some(hir::items::UiValueCoercion::AssetRef)
    );

    let invalid = typecheck_source(
        r#"import @ui
surface Invalid:
    icon(name: "Uppercase")
    image(source: "../private/logo.png", alt: "Logo")
"#,
    );
    assert!(
        invalid
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("icon name is invalid")),
        "expected invalid icon name diagnostic: {:?}",
        invalid.diagnostics()
    );
    assert!(
        invalid
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("must be relative")),
        "expected invalid asset path diagnostic: {:?}",
        invalid.diagnostics()
    );
}

#[test]
fn ui_components_accept_typed_projection_requests() {
    let source = r#"import @ui
surface View:
    button(label: "Open", projection: Projection.Custom)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
        "unexpected projection property diagnostic: {:?}",
        sink.diagnostics()
    );
    let hir::items::UiNode::Component { properties, .. } = &module.ui_surfaces[0].body[0] else {
        panic!("expected button component");
    };
    let projection = properties
        .iter()
        .find(|property| property.name == "projection")
        .expect("projection property should be preserved in HIR");
    assert_eq!(projection.ty, Ty::Named("Projection".into(), Vec::new()));
    assert!(matches!(
        &projection.value.kind,
        hir::items::TypedExprKind::UiToken {
            family,
            name
        } if family == "Projection" && name == "Custom"
    ));

    let invalid = typecheck_source(
        r#"import @ui
surface View:
    button(label: "Open", projection: Projection.Web)
"#,
    );
    assert!(
        invalid
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("has no UI token `Web`")),
        "expected unknown projection member diagnostic: {:?}",
        invalid.diagnostics()
    );
}

#[test]
fn ui_select_requires_unique_choice_ids() {
    let sink = typecheck_source(
        r#"import @ui
surface View:
    select(
        value: "same",
        options: [
            Choice(id: "same", label: "First"),
            Choice(id: "same", label: "Second")
        ],
        label: "Choose"
    )
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("choice IDs must be unique")),
        "expected duplicate choice ID diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_event_handlers_reject_await_and_wrong_payload_annotations() {
    let sink = typecheck_source(
        r#"import @ui
model Form:
    value: String <- ""
surface View(form: Form):
    text_field(value: form.value, label: "Value"):
        on change [&mut form](change: TapEvent):
            let later = await 1
            form.value: change.value
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("UI event parameter")),
        "expected event payload type diagnostic: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("cannot contain `await`")),
        "expected synchronous handler diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_event_handlers_record_unit_and_fallible_result_types() {
    let (module, sink) = typecheck_source_module(
        r#"import @ui
enum UiError:
    Failed
surface View:
    button(label: "Unit"):
        on tap [](_event):
            let ignored = 1
    button(label: "Fallible"):
        on tap [](_event):
            return Ok(no_op())
    button(label: "Failure"):
        on tap [](_event):
            return Err(UiError.Failed)
fn no_op() -> Unit:
    let ignored = 1
"#,
    );
    assert!(
        sink.diagnostics().is_empty(),
        "valid UI event results should typecheck: {:?}",
        sink.diagnostics()
    );
    let event_types: Vec<_> = module.ui_surfaces[0]
        .body
        .iter()
        .filter_map(|node| match node {
            hir::items::UiNode::Component { events, .. } => {
                events.first().map(|event| event.result_ty.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        event_types,
        vec![
            Ty::Unit,
            Ty::Result(
                Box::new(Ty::Unit),
                Box::new(Ty::Named("UiError".into(), Vec::new()))
            ),
            Ty::Result(
                Box::new(Ty::Unit),
                Box::new(Ty::Named("UiError".into(), Vec::new()))
            ),
        ]
    );
}

#[test]
fn ui_event_handlers_reject_results_outside_the_ui_error_contract() {
    let invalid_ok = typecheck_source(
        r#"import @ui
surface View:
    button(label: "Invalid"):
        on tap [](_event):
            return Ok("not unit")
"#,
    );
    let invalid_error = typecheck_source(
        r#"import @ui
enum OtherError:
    Failed
surface View:
    button(label: "Invalid"):
        on tap [](_event):
            return Err(OtherError.Failed)
"#,
    );
    assert!(
        invalid_ok.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic
                    .message
                    .contains("`Unit` or `Result[Unit, UiError]`")
        }),
        "expected the UI event result contract diagnostic: {:?}",
        invalid_ok.diagnostics()
    );
    assert!(
        invalid_error.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic
                    .message
                    .contains("`Unit` or `Result[Unit, UiError]`")
        }),
        "expected the UI event error type contract diagnostic: {:?}",
        invalid_error.diagnostics()
    );
}

#[test]
fn ui_event_handlers_reject_mixed_fallthrough_and_result_paths() {
    let sink = typecheck_source(
        r#"import @ui
enum UiError:
    Failed
surface View:
    button(label: "Mixed"):
        on tap [](_event):
            if true:
                return Err(UiError.Failed)
"#,
    );
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("same result type")
        }),
        "expected the handler's implicit Unit path to be checked: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_event_handlers_only_access_explicitly_captured_values() {
    let sink = typecheck_source(
        r#"import @ui
model Counter:
    value: 0
surface View(counter: Counter):
    button(label: "Read"):
        on tap [](_event):
            counter.value
"#,
    );
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0201")
                && diagnostic.message.contains("unknown identifier `counter`")
        }),
        "handler access without a capture must be rejected: {:?}",
        sink.diagnostics()
    );

    let sink = typecheck_source(
        r#"import @ui
model Counter:
    value: 0
surface View(counter: Counter):
    button(label: "Read"):
        on tap [&mut counter](_event):
            counter.value
"#,
    );
    assert!(
        sink.diagnostics().is_empty(),
        "an explicitly captured model should be available to its handler: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_keyed_rows_typecheck_the_iterable_item_and_key() {
    let source = r#"import @ui
archetype Entry:
    id: Int
model Catalog:
    entries: List[Entry] <- [Entry(id: 1)]
surface View(catalog: Catalog):
    lazy_column():
        for entry in catalog.entries key true:
            row():
                text(value: "entry")
"#;
    let sink = typecheck_source(source);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("require an `Int` or `String` key")),
        "expected keyed row type diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_reference_row_and_control_events_have_typed_payloads() {
    let source = r#"import @ui
archetype Entry:
    id: Int
    label: String
model Catalog:
    entries: List[Entry] <- [Entry(id: 1, label: "first")]
    selected_id: Int <- 0
    query: String <- ""
surface View(catalog: Catalog):
    lazy_column(gap: Space.Small):
        for entry in catalog.entries key entry.id:
            row():
                text(value: entry.label)
                button(label: "Select"):
                    on tap [&mut catalog, copy entry.id as id](_event):
                        catalog.selected_id: id
    text_field(value: catalog.query, label: "Query"):
        on change [&mut catalog](change):
            catalog.query: change.value
bind View(Catalog):
    window(title: "Catalog", width: 800.0, height: 600.0)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
        "expected the valid reference UI tree to pass semantic checks: {:?}",
        sink.diagnostics()
    );

    assert_eq!(module.ui_models.len(), 1);
    assert_eq!(module.ui_models[0].name, "Catalog");
    assert_eq!(module.ui_models[0].fields.len(), 3);
    assert_eq!(module.ui_surfaces.len(), 1);
    assert_eq!(module.ui_surfaces[0].name, "View");
    assert_eq!(module.ui_surfaces[0].body.len(), 2);
    let hir::items::UiNode::Component { name, children, .. } = &module.ui_surfaces[0].body[0]
    else {
        panic!("expected lazy_column component in typed surface");
    };
    assert_eq!(name, "lazy_column");
    let hir::items::UiNode::For {
        binding,
        item_ty,
        key,
        body,
        ..
    } = &children[0]
    else {
        panic!("expected keyed row in lazy_column");
    };
    assert_eq!(binding, "entry");
    assert_eq!(item_ty, &Ty::Named("Entry".into(), Vec::new()));
    assert_eq!(key.ty, Ty::Int);
    assert_eq!(body.len(), 1);
    let hir::items::UiNode::Component {
        children: row_children,
        ..
    } = &body[0]
    else {
        panic!("expected row component");
    };
    let hir::items::UiNode::Component {
        events: button_events,
        ..
    } = &row_children[1]
    else {
        panic!("expected button in row");
    };
    assert_eq!(button_events.len(), 1);
    assert_eq!(button_events[0].name, "tap");
    assert_eq!(button_events[0].captures.len(), 2);
    assert_eq!(button_events[0].captures[1].name, "id");
    assert_eq!(button_events[0].captures[1].ty, Ty::Int);

    let hir::items::UiNode::Component {
        events: field_events,
        ..
    } = &module.ui_surfaces[0].body[1]
    else {
        panic!("expected text_field component");
    };
    assert_eq!(field_events.len(), 1);
    assert_eq!(field_events[0].name, "change");
    assert_eq!(
        field_events[0].parameter.as_ref().map(|(_, ty)| ty),
        Some(&Ty::Named("ChangeEvent".into(), vec![Ty::String]))
    );

    assert_eq!(module.ui_binds.len(), 1);
    let bind = &module.ui_binds[0];
    assert_eq!(bind.model.as_deref(), Some("Catalog"));
    assert!(
        bind.theme.is_none(),
        "omitting `theme` selects Theme.Noctivue"
    );
    assert!(matches!(
        bind.title.as_ref().map(|title| &title.ty),
        Some(Ty::String)
    ));
    assert!(matches!(
        bind.width.as_ref().map(|width| &width.ty),
        Some(Ty::Float)
    ));
    assert!(matches!(
        bind.height.as_ref().map(|height| &height.ty),
        Some(Ty::Float)
    ));
}

#[test]
fn ui_bind_can_select_a_registered_theme() {
    let source = r#"import @ui
model Counter:
    value: Int <- 0
surface CounterView(counter: Counter):
    text(value: "Counter")
bind CounterView(Counter, theme: Theme.Native):
    window("Counter")
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        sink.diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
        "unexpected theme selection error: {:?}",
        sink.diagnostics()
    );
    assert!(matches!(
        module.ui_binds[0].theme.as_ref().map(|theme| &theme.kind),
        Some(hir::items::TypedExprKind::UiToken { family, name })
            if family == "Theme" && name == "Native"
    ));
}

#[test]
fn ui_theme_tokens_are_typed_provider_references() {
    let source = r#"import @ui
fn spacing() -> Space:
    Space.Large
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    let spacing = module
        .functions
        .iter()
        .find(|function| function.name == "spacing")
        .expect("spacing function");
    assert_eq!(spacing.return_ty, Ty::Named("Space".into(), Vec::new()));
    assert!(matches!(
        &spacing.body[0].kind,
        hir::items::TypedStmtKind::Expr(expression)
            if matches!(
                &expression.kind,
                hir::items::TypedExprKind::UiToken { family, name }
                    if family == "Space" && name == "Large"
            )
    ));
}

#[test]
fn ui_theme_tokens_require_the_ui_provider_import() {
    let sink = typecheck_source(
        r#"fn spacing() -> Space:
    Space.Large
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unknown identifier `Space`")),
        "expected missing-provider diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_theme_token_members_are_validated() {
    let sink = typecheck_source(
        r#"import @ui
fn spacing() -> Space:
    Space.Huge
"#,
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("has no UI token `Huge`")),
        "expected unknown token diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_string_index_is_char() {
    let source = r#"
fn first_char(value: String) -> Char:
    value[0]

main():
    let first = first_char("é")
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    let first_char = module
        .functions
        .iter()
        .find(|function| function.name == "first_char")
        .expect("first_char function");
    assert_eq!(first_char.return_ty, Ty::Char);
}

#[test]
fn type_aliases_expand_and_substitute_generic_arguments() {
    let source = r#"
alias UserId: Int
alias Batch[T]: List[T]

derive identity(value: UserId) -> UserId:
    value

derive preserve_batch(values: Batch[String]) -> Batch[String]:
    values
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !sink.has_errors(),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    let identity = module
        .functions
        .iter()
        .find(|function| function.name == "identity")
        .expect("identity function");
    assert_eq!(identity.params[0].1, Ty::Int);
    assert_eq!(identity.return_ty, Ty::Int);
    let preserve_batch = module
        .functions
        .iter()
        .find(|function| function.name == "preserve_batch")
        .expect("preserve_batch function");
    assert_eq!(preserve_batch.params[0].1, Ty::List(Box::new(Ty::String)));
    assert_eq!(
        preserve_batch.return_ty,
        Ty::List(Box::new(Ty::String))
    );
}

#[test]
fn recursive_and_misapplied_type_aliases_are_diagnosed() {
    for (source, expected) in [
        (
            "alias First: Second\nalias Second: First\nderive id(value: First) -> First: value\n",
            "recursive cycle",
        ),
        (
            "alias Wrapped[T]: T\nderive id(value: Wrapped) -> Int: 1\n",
            "expects 1 type argument",
        ),
    ] {
        let sink = typecheck_source(source);
        assert!(
            sink.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.message.contains(expected)),
            "expected {expected:?}: {:?}",
            sink.diagnostics()
        );
    }
}

#[test]
fn inferred_and_typed_constants_have_their_declared_types() {
    let source = "const ANSWER: Int <- 42\nconst VERSION: \"1.0\"\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !sink.has_errors(),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    assert_eq!(module.constants.len(), 2);
    assert_eq!(module.constants[0].ty, Ty::Int);
    assert_eq!(module.constants[1].ty, Ty::String);
}

#[test]
fn typeck_allows_numeric_and_character_casts() {
    let source = r#"
fn conversions(value: Int) -> Char:
    let narrow = value as UInt8
    let as_float = narrow as Float32
    let back_to_int = as_float as Int
    back_to_int as Char

main():
    let scalar = 'é' as Int
    let converted = scalar as Char
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected cast diagnostics: {:?}",
        sink.diagnostics()
    );
    let conversions = module
        .functions
        .iter()
        .find(|function| function.name == "conversions")
        .expect("conversions function");
    assert_eq!(conversions.return_ty, Ty::Char);
}

#[test]
fn typeck_rejects_non_numeric_casts() {
    let source = "main():\n    let invalid = true as Int\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);

    assert!(has_errors(&sink), "Bool casts must remain unsupported");
}

#[test]
fn typeck_resolves_trait_methods_for_concrete_receivers() {
    let source = r#"
trait ReadValue:
    fn read() -> Int
    fn identity(other: Self) -> Self

struct Counter:
    value: Int

impl ReadValue for Counter:
    fn read() -> Int:
        self.value
    fn identity(other: Counter) -> Counter:
        other

fn read_counter(counter: Counter) -> Int:
    counter.identity(counter).read()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected trait dispatch diagnostics: {:?}",
        sink.diagnostics()
    );
    assert_eq!(
        module
            .functions
            .iter()
            .filter(|function| function.name.starts_with("__noct_trait_method_"))
            .count(),
        2,
        "trait impl methods should be emitted as direct-callable functions"
    );
}

#[test]
fn redesign_contract_methods_use_explicit_self_references() {
    let source = r#"
contract Show:
    show(self: &Self) -> String

archetype Point:
    x: Int

extend Point with Show:
    show(self: &Point) -> String:
        "point"

derive describe(point: Point) -> String:
    point.show()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected explicit-self diagnostics: {:?}",
        sink.diagnostics()
    );
    assert!(
        module
            .functions
            .iter()
            .any(|function| function.name == "describe"),
        "the derive should resolve the pure contract method"
    );
}

#[test]
fn redesign_if_expression_typechecks() {
    let source = r#"
derive label(value: Int) -> String:
    let label: if value > 0: "positive" else: "non-positive"
    label
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "if expression should type-check: {:?}", sink.diagnostics());
}

#[test]
fn redesign_ffi_block_registers_foreign_functions() {
    let source = r#"
ffi:
    GetStdHandle(kind: Int) -> Int
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "ffi block should type-check: {:?}", sink.diagnostics());
}

#[test]
fn redesign_ffi_block_exports_implemented_functions_to_c() {
    let source = r#"
ffi:
    derive add(a: Int, b: Int) -> Int:
        a + b

derive call_export() -> Int:
    add(2, 3)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "ffi export should type-check: {:?}", sink.diagnostics());

    let add = module
        .functions
        .iter()
        .find(|function| function.name == "add")
        .expect("ffi export retained in HIR");
    assert!(add.is_exported);
}

#[test]
fn redesign_archetype_named_constructor_calls() {
    let source = r#"
archetype Item:
    name: String
    price: Int

derive total(item: Item) -> Int:
    item.price

shift main():
    let tea: Item(name: "tea", price: 3)
    println("{total(tea)}")
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "named archetype constructor should type-check: {:?}",
        sink.diagnostics()
    );
    assert!(
        module
            .functions
            .iter()
            .any(|function| function.name == "main"),
        "the redesigned entry point should be retained"
    );
}

#[test]
fn contract_method_effects_are_inferred_from_implementations() {
    let source = r#"
contract Value:
    value(self: &Self) -> Int

archetype Item:
    amount: Int

shift perform() -> Int:
    1

extend Item with Value:
    value(self: &Item) -> Int:
        perform()

derive invalid(item: Item) -> Int:
    item.value()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0208") && diagnostic.message.contains("value")
        }),
        "an inferred-effectful contract method must not be callable from derive: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_rejects_trait_method_signature_and_call_mismatches() {
    let source = r#"
trait ReadValue:
    fn read(value: Int) -> Int

struct Counter:
    value: Int

impl ReadValue for Counter:
    fn read(value: Bool) -> Int:
        self.value

fn read_counter(counter: Counter) -> Int:
    counter.read(true)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);

    assert!(
        error_codes(&sink).contains(&"E0302".to_string()),
        "expected impl signature mismatch: {:?}",
        sink.diagnostics()
    );
    assert!(
        error_codes(&sink).contains(&"E0200".to_string()),
        "expected trait call argument mismatch: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_collects_native_link_libraries_from_extern_declarations() {
    let source = r#"
#[link(name = "m")]
extern "C" fn fabs(value: Float) -> Float

fn main():
    unsafe:
        let magnitude = fabs(-3.5)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected link attribute diagnostics: {:?}",
        sink.diagnostics()
    );
    assert_eq!(module.native_link_libraries, vec!["m"]);
    assert!(
        module
            .functions
            .iter()
            .any(|function| function.name == "fabs" && function.is_extern),
        "the attributed foreign declaration should remain an extern function"
    );
}

#[test]
fn link_attribute_rejects_non_plain_library_names() {
    let source = "#[link(name = \"../malicious\")]\nextern \"C\" fn foreign()\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let _program = parse(&tokens, &mut sink);

    assert!(
        has_errors(&sink),
        "link names must not allow paths or linker arguments"
    );
}

#[test]
fn link_attribute_requires_an_imported_extern_function() {
    let source = "#[link(name = \"m\")]\nfn ordinary():\n    return\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let _program = parse(&tokens, &mut sink);

    assert!(
        has_errors(&sink),
        "link attributes must not decorate source-defined functions"
    );
}

// ─── structs/basic.nv ────────────────────────────────────────────────────────

#[test]
fn typeck_structs_basic_no_errors() {
    let (module, sink) = typecheck_fixture("tests/fixtures/structs/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    // Should have at least the structs we declared.
    assert!(!module.structs.is_empty(), "expected structs in HIR module");
}

#[test]
fn typeck_structs_basic_user_fields() {
    let (module, sink) = typecheck_fixture("tests/fixtures/structs/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let user = module.structs.iter().find(|s| s.name == "User");
    assert!(user.is_some(), "expected struct `User` in module");
    let user = user.unwrap();

    let id_field = user.fields.iter().find(|(n, _)| n == "id");
    assert!(id_field.is_some(), "expected field `id`");
    assert_eq!(id_field.unwrap().1, Ty::Int);

    let name_field = user.fields.iter().find(|(n, _)| n == "name");
    assert!(name_field.is_some(), "expected field `name`");
    assert_eq!(name_field.unwrap().1, Ty::String);
}

#[test]
fn typeck_structs_basic_point_fields() {
    let (module, sink) = typecheck_fixture("tests/fixtures/structs/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let point = module
        .structs
        .iter()
        .find(|s| s.name == "Point")
        .expect("Point struct");
    assert_eq!(
        point.fields.iter().find(|(n, _)| n == "x").unwrap().1,
        Ty::Float
    );
    assert_eq!(
        point.fields.iter().find(|(n, _)| n == "y").unwrap().1,
        Ty::Float
    );
}

// ─── functions/basic.nv ──────────────────────────────────────────────────────

#[test]
fn typeck_functions_basic_no_errors() {
    let (module, sink) = typecheck_fixture("tests/fixtures/functions/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    assert!(
        !module.functions.is_empty(),
        "expected functions in HIR module"
    );
}

#[test]
fn typeck_functions_calculate_return_type() {
    let (module, sink) = typecheck_fixture("tests/fixtures/functions/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let calc = module
        .functions
        .iter()
        .find(|f| f.name == "calculate")
        .expect("calculate fn");
    assert_eq!(calc.return_ty, Ty::Int);
    assert_eq!(calc.params, vec![("x".to_string(), Ty::Int)]);
}

#[test]
fn typeck_functions_add_return_type() {
    let (module, sink) = typecheck_fixture("tests/fixtures/functions/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let add = module
        .functions
        .iter()
        .find(|f| f.name == "add")
        .expect("add fn");
    assert_eq!(add.return_ty, Ty::Int);
    assert_eq!(add.params.len(), 2);
}

#[test]
fn typeck_functions_greet_string_return() {
    let (module, sink) = typecheck_fixture("tests/fixtures/functions/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let greet = module
        .functions
        .iter()
        .find(|f| f.name == "greet")
        .expect("greet fn");
    assert_eq!(greet.return_ty, Ty::String);
}

// ─── enums_match/basic.nv ────────────────────────────────────────────────────

#[test]
fn typeck_enums_match_basic_no_errors() {
    let (module, sink) = typecheck_fixture("tests/fixtures/enums_match/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    assert!(!module.enums.is_empty(), "expected enums in HIR module");
}

#[test]
fn typeck_enums_match_direction_variants() {
    let (module, sink) = typecheck_fixture("tests/fixtures/enums_match/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let dir = module
        .enums
        .iter()
        .find(|e| e.name == "Direction")
        .expect("Direction enum");
    let variant_names: Vec<&str> = dir.variants.iter().map(|(n, _)| n.as_str()).collect();
    assert!(variant_names.contains(&"North"));
    assert!(variant_names.contains(&"South"));
    assert!(variant_names.contains(&"East"));
    assert!(variant_names.contains(&"West"));
}

#[test]
fn typeck_enums_match_shape_variants_have_fields() {
    let (module, sink) = typecheck_fixture("tests/fixtures/enums_match/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let shape = module
        .enums
        .iter()
        .find(|e| e.name == "Shape")
        .expect("Shape enum");
    let circle = shape
        .variants
        .iter()
        .find(|(n, _)| n == "Circle")
        .expect("Circle variant");
    assert_eq!(circle.1, vec![Ty::Float]);
}

#[test]
fn typeck_rejects_misspelled_state_variant_patterns() {
    let source = "state Direction:\n    North\n    South\n\nshift main():\n    let direction: Direction <- Direction.North\n    route direction:\n        Direction.Nroth: print(\"wrong\")\n        otherwise: print(\"other\")\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);

    assert!(
        sink.has_errors(),
        "misspelled state variant should not become a catch-all binding"
    );
    assert!(
        format!("{:#?}", sink.diagnostics()).contains("unknown variant `Direction.Nroth`"),
        "expected explicit unknown-variant diagnostic: {:#?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_route_is_exhaustive_and_produces_a_typed_value() {
    let source = r#"
state Region:
    Empty
    Disk(radius: Int)

derive measure(region: Region) -> Int:
    route region:
        Region.Empty: 0
        Region.Disk(_): 1
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "unexpected route errors: {:?}",
        sink.diagnostics()
    );
    let measure = module
        .functions
        .iter()
        .find(|function| function.name == "measure")
        .expect("measure function");
    assert_eq!(measure.return_ty, Ty::Int);
    assert!(measure.body.iter().any(|statement| {
        matches!(
            &statement.kind,
            hir::items::TypedStmtKind::Expr(expression)
                if matches!(expression.kind, hir::items::TypedExprKind::MatchExpr { .. })
        )
    }));
}

#[test]
fn typeck_route_reports_missing_alternatives_and_nonfinal_otherwise() {
    let source = r#"
state Region:
    Empty
    Disk(radius: Int)

derive incomplete(region: Region) -> Int:
    route region:
        Region.Empty: 0

derive misplaced(region: Region) -> Int:
    route region:
        otherwise: 0
        Region.Empty: 1
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);

    let route_errors = sink
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E0200"))
        .collect::<Vec<_>>();
    assert!(
        route_errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("not exhaustive")),
        "expected missing alternative error: {:?}",
        route_errors
    );
    assert!(
        route_errors
            .iter()
            .any(|diagnostic| diagnostic.message.contains("final route row")),
        "expected final otherwise error: {:?}",
        route_errors
    );
}

#[test]
fn typeck_enums_area_function_return_type() {
    let (module, sink) = typecheck_fixture("tests/fixtures/enums_match/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let area = module
        .functions
        .iter()
        .find(|f| f.name == "area")
        .expect("area fn");
    assert_eq!(area.return_ty, Ty::Float);
}

// ─── result_option/basic.nv ──────────────────────────────────────────────────

#[test]
fn typeck_result_option_basic_no_errors() {
    let (module, sink) = typecheck_fixture("tests/fixtures/result_option/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );
    assert!(!module.functions.is_empty(), "expected functions");
}

#[test]
fn typeck_find_user_returns_option_string() {
    let (module, sink) = typecheck_fixture("tests/fixtures/result_option/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let f = module
        .functions
        .iter()
        .find(|f| f.name == "find_user")
        .expect("find_user");
    assert_eq!(f.return_ty, Ty::Option(Box::new(Ty::String)));
}

#[test]
fn typeck_parse_int_returns_result() {
    let (module, sink) = typecheck_fixture("tests/fixtures/result_option/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let f = module
        .functions
        .iter()
        .find(|f| f.name == "parse_int")
        .expect("parse_int");
    assert_eq!(
        f.return_ty,
        Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
    );
}

#[test]
fn typeck_double_parsed_uses_try() {
    let (module, sink) = typecheck_fixture("tests/fixtures/result_option/basic.nv");
    assert!(
        !has_errors(&sink),
        "unexpected errors: {:?}",
        sink.diagnostics()
    );

    let f = module
        .functions
        .iter()
        .find(|f| f.name == "double_parsed")
        .expect("double_parsed");
    assert_eq!(
        f.return_ty,
        Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
    );
}

// ─── E0200 — type mismatch ────────────────────────────────────────────────────

#[test]
fn typeck_e0200_emitted_on_mismatch() {
    let src = r#"
derive wrong(x: Int) -> String:
    x
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    // The single-expression body is `x` (Int) but return type is String.
    // For single-expression bodies we emit E0200.
    typecheck(program, &mut sink);
    // Sink should now contain an E0200.
    let codes = error_codes(&sink);
    assert!(
        codes.contains(&"E0200".to_string()),
        "expected E0200, got: {:?}",
        codes
    );
}

// ─── E0201 — unknown identifier ───────────────────────────────────────────────

#[test]
fn typeck_e0201_emitted_on_unknown_ident() {
    let src = r#"
derive use_unknown() -> Int:
    let x: does_not_exist
    x
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    let codes = error_codes(&sink);
    assert!(
        codes.contains(&"E0201".to_string()),
        "expected E0201, got: {:?}",
        codes
    );
}

#[test]
fn typeck_e0201_suggests_a_unique_one_edit_local_name() {
    let src = "shift main():\n    let value: 1\n    print(valu)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    let diagnostic = sink
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E0201"))
        .expect("unknown local identifier diagnostic");
    let fix = diagnostic
        .suggested_fix
        .as_ref()
        .expect("unique close local name should have a suggested fix");
    assert_eq!(fix.replacement, "value");
    assert_eq!(&src[fix.span.start..fix.span.end], "valu");
}

#[test]
fn typeck_e0201_omits_ambiguous_typo_suggestions() {
    let src = "shift main():\n    let cat: 1\n    let car: 2\n    print(cab)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    let diagnostic = sink
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E0201"))
        .expect("unknown local identifier diagnostic");
    assert!(
        diagnostic.suggested_fix.is_none(),
        "two equally close local names should not produce an arbitrary fix"
    );
}

// ─── E0203 — ? on non-Result/Option ──────────────────────────────────────────

#[test]
fn typeck_e0203_try_on_int() {
    let src = r#"
shift bad_try(x: Int) -> Int:
    x?
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    let codes = error_codes(&sink);
    assert!(
        codes.contains(&"E0203".to_string()),
        "expected E0203, got: {:?}",
        codes
    );
}

// ─── E0205 — break/continue outside a loop ───────────────────────────────────

#[test]
fn typeck_e0205_break_outside_loop() {
    let src = r#"
shift main():
    break
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    let codes = error_codes(&sink);
    assert!(
        codes.contains(&"E0205".to_string()),
        "expected E0205, got: {:?}",
        codes
    );
}

#[test]
fn typeck_break_inside_loop_no_error() {
    let src = r#"
shift main():
    loop:
        break
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    let codes = error_codes(&sink);
    assert!(
        !codes.contains(&"E0205".to_string()),
        "unexpected E0205, got: {:?}",
        codes
    );
}

#[test]
fn native_move_check_rejects_use_after_move() {
    let src =
        "fn main():\n    let values = [42]\n    let moved = values\n    let first = values[0]\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0310")),
        "native typecheck must report use-after-move: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn move_check_forks_if_arms_and_merges_moved_state() {
    let src = "fn choose(flag: Bool):\n    let value = [42]\n    if flag:\n        let moved = value\n    else:\n        let moved = value\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        !sink
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0310")),
        "exclusive branches must not leak move state: {:?}",
        sink.diagnostics()
    );

    let src = "fn choose(flag: Bool):\n    let value = [42]\n    if flag:\n        let moved = value\n    let first = value[0]\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0310")),
        "a move on one branch must invalidate later use: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn move_check_allows_reinitialization() {
    let src = "fn main():\n    var value = [1]\n    let moved = value\n    value = [2]\n    let first = value[0]\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        !sink
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0310")),
        "assigning a new value must restore a moved binding: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn move_check_copies_structs_with_only_copy_fields() {
    let src = "struct Handle:\n    id: Int\n\nfn consume(value: Handle):\n    let id = value.id\n\nfn main():\n    let handle = Handle { id: 7 }\n    consume(handle)\n    let id = handle.id\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        !sink
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0310")),
        "all-copy-field structs must be copy-eligible: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn foreign_calls_require_unsafe_blocks() {
    let src =
        "extern \"C\" fn foreign(value: Int) -> Int\nfn main():\n    let value = foreign(1)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0206")),
        "foreign calls outside unsafe must be rejected: {:?}",
        sink.diagnostics()
    );

    let src = "extern \"C\" fn foreign(value: Int) -> Int\nfn main():\n    unsafe:\n        let value = foreign(1)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        !sink
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0206")),
        "foreign calls inside unsafe must be permitted: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn foreign_signatures_reject_aggregate_types() {
    let src = "#[repr(C)]\nstruct CPair:\n    x: Int32\nextern \"C\" fn foreign(value: [Int]) -> Int\nextern \"C\" fn take_pair(value: CPair) -> Int\nextern \"C\" export fn return_pair() -> CPair:\n    CPair { x: 1 }\nfn main():\n    unsafe:\n        let value = foreign([1])\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0207")),
        "Noctivue aggregates must not cross the C ABI by value: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.message.contains("aggregate values must") && d.message.contains("Ptr<T>")),
        "C structs must be explicitly passed by pointer: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn repr_c_structs_reject_fields_without_a_supported_c_layout() {
    let src = "#[repr(C)]\nstruct InvalidC:\n    text: String\nfn main():\n    return\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0207")
                && diagnostic
                    .message
                    .contains("unsupported C layout type `String`")
        }),
        "repr(C) must reject fields with non-C representations: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn foreign_signatures_reject_unimplemented_abis() {
    let src = "extern \"system\" fn foreign(value: Int) -> Int\nfn main():\n    unsafe:\n        let value = foreign(1)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E0101")),
        "non-C foreign ABIs must be rejected: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn exported_functions_are_preserved_and_reject_noctivue_strings() {
    let src = "export fn module_api() -> String:\n    \"available to Noctivue modules\"\nextern \"C\" export fn add(a: Int, b: Int) -> Int:\n    a + b\nextern \"C\" export fn bad(value: String) -> String:\n    value\nextern \"C\" export fn signed8(value: Int8) -> Int8:\n    value\nextern \"C\" export fn unsigned16(value: UInt16) -> UInt16:\n    value\nextern \"C\" export fn signed32(value: Int32) -> Int32:\n    value\nextern \"C\" export fn float32(value: Float32) -> Float32:\n    value\nfn main():\n    let answer = add(20, 22)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    let add = module
        .functions
        .iter()
        .find(|function| function.name == "add")
        .expect("exported function retained in HIR");
    assert!(add.is_exported);
    for (name, ty) in [
        ("signed8", Ty::Int8),
        ("unsigned16", Ty::UInt16),
        ("signed32", Ty::Int32),
        ("float32", Ty::Float32),
    ] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("exported function `{name}` retained in HIR"));
        assert!(function.is_exported);
        assert_eq!(function.params, vec![("value".to_string(), ty.clone())]);
        assert_eq!(function.return_ty, ty);
    }
    let module_api = module
        .functions
        .iter()
        .find(|function| function.name == "module_api")
        .expect("ordinary module export retained in HIR");
    assert!(!module_api.is_exported);
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main function");
    assert!(!main.is_exported);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0207")
                && diagnostic.message.contains("exported C ABI")
        }),
        "Noctivue strings must not cross the C ABI: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn fixed_width_numeric_literals_are_contextually_typed_and_range_checked() {
    let src = "fn narrow(value: Int8) -> Int8:\n    value\nfn main():\n    let lower: Int8 = -128\n    let sum: Int8 = 100 + 100\n    let fraction: Float32 = 1.5\n    let called = narrow(12)\n    let invalid: Int8 = 128\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main function");
    let binding_type = |name: &str| {
        main.body
            .iter()
            .find_map(|statement| match &statement.kind {
                hir::items::TypedStmtKind::Let {
                    name: binding,
                    value,
                    ..
                } if binding == name => Some(value.ty.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("binding `{name}` not found"))
    };

    assert_eq!(binding_type("lower"), Ty::Int8);
    assert_eq!(binding_type("sum"), Ty::Int8);
    assert_eq!(binding_type("fraction"), Ty::Float32);
    assert_eq!(binding_type("called"), Ty::Int8);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("expected `Int8`, found `Int`")
        }),
        "out-of-range literal should fail the Int8 assignment: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_task_registers_int_handle_and_checks() {
    // Task calls yield `Int` handles; `await` degrades to `Unknown`;
    // the body checks exactly like a Unit function (no errors here).
    let src = "task w(x: Int):\n    x\nfn main():\n    let h = w(1)\n    await h\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "errors: {:?}", sink.diagnostics());
    let task = module
        .functions
        .iter()
        .find(|f| f.name == "w")
        .expect("task `w` in module");
    assert!(task.is_task, "task flag must be set");
    assert_eq!(task.return_ty, Ty::Unit);
}

#[test]
fn typeck_static_defer_fixed_array_and_pointer_arithmetic() {
    let src = r#"static mut LIMIT: Int = 1

fn main():
    var xs: [Int; 3] = [1, 2, 3]
    defer xs[0]
    var x: Int = 1
    unsafe:
        let p: *mut Int = &raw mut x
        let q: *mut Int = p + 1
        let d: Int = p - p
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "errors: {:?}", sink.diagnostics());
    assert!(module.statics.iter().any(|s| s.name == "LIMIT"));
}

#[test]
fn typeck_constants_allow_forward_references_and_check_declared_types() {
    let src = r#"const DOUBLE: Int = BASE * 2
const BASE: Int = 4

fn read_double() -> Int:
    DOUBLE

main():
    let value = read_double()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);

    assert!(!has_errors(&sink), "errors: {:?}", sink.diagnostics());
    assert_eq!(
        module
            .constants
            .iter()
            .map(|constant| constant.name.as_str())
            .collect::<Vec<_>>(),
        ["BASE", "DOUBLE"]
    );

    let src = "const WRONG: Int = \"not an integer\"\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("constant initializer")
        }),
        "expected a const type mismatch: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_rejects_nonconstant_and_cyclic_initializers() {
    let src = r#"const FIRST: Int = SECOND
const SECOND: Int = FIRST
const SIDE_EFFECT: Unit = print("not constant")
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("dependency cycle")),
        "expected a const dependency-cycle diagnostic: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic
                .message
                .contains("constant initializer must use only")
        }),
        "expected a non-constant initializer diagnostic: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_rejects_assignment_to_immutable_static() {
    let src = "static LIMIT: Int = 1\n\nfn main():\n    LIMIT = 2\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("immutable static `LIMIT`")
        }),
        "assignment to immutable static should be rejected: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn typeck_enforces_let_immutability_and_allows_var_deep_writes() {
    let src = r#"
struct Point:
    x: Int
    y: Int

fn main():
    let a = 1
    a = 2
    a += 1
    let p = Point { x: 1, y: 2 }
    p.x = 3
    var q = Point { x: 1, y: 2 }
    q.x = 3
    let xs = [1, 2]
    xs[0] = 5
    xs.push(3)
    var ys = [1, 2]
    ys[0] = 5
    ys.push(3)
    let zs = [[1], [2]]
    zs[0][0] = 9
    var ws = [[1], [2]]
    ws[0][0] = 9
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    let errors: Vec<_> = sink
        .diagnostics()
        .iter()
        .filter(|d| d.code.as_deref() == Some("E0200"))
        .collect();
    // a =, a +=, p.x =, xs[0] =, xs.push(, zs[0][0] =
    assert_eq!(
        errors.len(),
        6,
        "expected exactly the six immutable-root errors, got: {:?}",
        sink.diagnostics()
    );
    for name in ["a", "p", "xs", "zs"] {
        assert!(
            errors.iter().any(|d| d.message.contains(name)),
            "diagnostic mentioning `{name}` missing: {:?}",
            errors
        );
    }
}

#[test]
fn typeck_capture_closure_and_generic_call_inference() {
    let src = r#"fn identity<T>(x: T) -> T:
    x

fn main():
    let base = 40
    let f = |x| base + x
    let v = identity(2)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "errors: {:?}", sink.diagnostics());
    let nir = crate::nir::lower(module);
    assert!(nir.functions.len() >= 2);
    assert!(nir
        .functions
        .iter()
        .any(|f| f.name.starts_with("__closure_")));
}

#[test]
fn redesigned_closures_require_explicit_outer_captures() {
    let accepted = r#"fn main():
    let base = 40
    let unrelated = 7
    let callback = \[base](value: Int, var step: Int) => base + value + step
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(accepted, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    assert!(!has_errors(&sink), "errors: {:?}", sink.diagnostics());
    let nir = crate::nir::lower(module);
    assert!(nir
        .functions
        .iter()
        .any(|f| f.name.starts_with("__closure_")));
    let main = nir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    assert!(main
        .blocks
        .iter()
        .flat_map(|block| &block.instrs)
        .any(|instruction| matches!(
            instruction,
            crate::nir::instr::Instr::ClosureNew { captured, .. } if captured.len() == 1
        )));

    let rejected = r#"fn main():
    let base = 40
    let callback = \value => base + value
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(rejected, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let _module = typecheck(program, &mut sink);
    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("base")),
        "uncaptured outer local should be rejected: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn safe_borrows_enforce_aliasing_moves_and_escape_rules() {
    let shared_borrows = typecheck_source(
        r#"fn main():
    var value = 1
    let first = &value
    let second = &value
    let first_read = *first
    let second_read = *second
    value = 2
"#,
    );
    assert!(
        !has_errors(&shared_borrows),
        "shared borrows should coexist and end at their last use: {:?}",
        shared_borrows.diagnostics()
    );

    let forwarded_mutable_borrow = typecheck_source(
        r#"fn increment(value: &mut Int):
    *value = *value + 1

fn main():
    var value = 1
    let reference = &mut value
    increment(reference)
"#,
    );
    assert!(
        !has_errors(&forwarded_mutable_borrow),
        "passing an existing mutable borrow should not create an alias: {:?}",
        forwarded_mutable_borrow.diagnostics()
    );

    let alias_conflict = typecheck_source(
        r#"fn main():
    var value = 1
    let shared = &value
    let exclusive = &mut value
    let read = *shared
"#,
    );
    assert!(
        error_codes(&alias_conflict).contains(&"E0311".to_string()),
        "shared and mutable borrows must not alias: {:?}",
        alias_conflict.diagnostics()
    );

    let conflict = typecheck_source(
        r#"fn main():
    var value = 1
    let reference = &value
    value = 2
    let read = *reference
"#,
    );
    assert!(
        error_codes(&conflict).contains(&"E0311".to_string()),
        "mutation while borrowed should fail: {:?}",
        conflict.diagnostics()
    );

    let move_conflict = typecheck_source(
        r#"fn main():
    let values = [1, 2]
    let reference = &values
    let moved = values
    let read = *reference
"#,
    );
    assert!(
        error_codes(&move_conflict).contains(&"E0312".to_string()),
        "moving a borrowed value should fail: {:?}",
        move_conflict.diagnostics()
    );

    let local_escape = typecheck_source(
        r#"fn escape() -> &Int:
    var value = 1
    &value
"#,
    );
    assert!(
        error_codes(&local_escape).contains(&"E0313".to_string()),
        "returning a local borrow should fail: {:?}",
        local_escape.diagnostics()
    );

    let closure_escape = typecheck_source(
        r#"fn make_reader(value: &Int) -> (() -> Int):
    \[&value]() => *value
"#,
    );
    assert!(
        error_codes(&closure_escape).contains(&"E0313".to_string()),
        "returning a closure that captures a borrow should fail: {:?}",
        closure_escape.diagnostics()
    );
}

#[test]
fn raw_pointer_creation_is_explicit_and_unsafe() {
    let rejected = typecheck_source(
        r#"fn main():
    var value = 1
    let pointer = &raw mut value
"#,
    );
    assert!(
        error_codes(&rejected).contains(&"E0206".to_string()),
        "raw pointer creation outside unsafe must fail: {:?}",
        rejected.diagnostics()
    );

    let accepted = typecheck_source(
        r#"fn main():
    var value = 1
    unsafe:
        let pointer = &raw mut value
"#,
    );
    assert!(
        !has_errors(&accepted),
        "raw pointer creation inside unsafe should pass: {:?}",
        accepted.diagnostics()
    );
}

#[test]
fn redesign_derive_rejects_shift_calls_and_allows_derive_calls() {
    let src = r#"
derive increment(value: Int) -> Int:
    value + 1

shift load_value() -> Int:
    2

derive valid() -> Int:
    increment(1)

derive invalid() -> Int:
    load_value()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        sink.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E0208")
                && diagnostic.message.contains("load_value")),
        "calling a shift from derive must be rejected: {:?}",
        sink.diagnostics()
    );
    assert!(
        !sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0208") && diagnostic.message.contains("increment")
        }),
        "calling a derive from derive should remain valid: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn redesign_derive_rejects_mutable_static_access() {
    let src = r#"
static mut hits: Int = 0

derive read_hits() -> Int:
    hits

shift update_hits():
    hits = hits + 1
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0208")
                && diagnostic.message.contains("read mutable shared static")
        }),
        "reading mutable shared state in derive must be rejected: {:?}",
        sink.diagnostics()
    );
    assert!(
        !sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0208")
                && diagnostic.message.contains("mutate shared static")
        }),
        "shift may mutate shared state: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn redesign_state_payloads_resolve_named_constructor_and_route_fields() {
    let src = r#"
state Region:
    Empty
    Point(x: Int, label: String)

derive make_point() -> Region:
    Region.Point(label: "home", x: 7)

derive point_x(region: Region) -> Int:
    route region:
        Region.Empty: 0
        Region.Point(label: _, x: value): value
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        !has_errors(&sink),
        "named payloads should resolve by label: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn redesign_state_payloads_reject_unknown_named_fields() {
    let src = r#"
state Point:
    Pair(x: Int, y: Int)

derive invalid() -> Point:
    Point.Pair(z: 1, x: 2)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("no payload field named `z`")
        }),
        "unknown payload labels must be diagnosed: {:?}",
        sink.diagnostics()
    );
    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0200")
                && diagnostic.message.contains("missing payload field `y`")
        }),
        "omitted payload labels must be diagnosed: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn redesign_route_guards_are_pure_even_inside_shifts() {
    let src = r#"
shift check() -> Bool:
    true

shift classify(value: Int) -> Int:
    route value:
        candidate if check(): candidate
        otherwise: 0
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(src, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    typecheck(program, &mut sink);

    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0208") && diagnostic.message.contains("check")
        }),
        "effectful route guards must be rejected in shifts: {:?}",
        sink.diagnostics()
    );
}

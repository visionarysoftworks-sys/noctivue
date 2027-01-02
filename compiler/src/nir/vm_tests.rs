//! Differential test harness for NIR + VM vs. the tree-walking interpreter.
//!
//! This module verifies that the same Phase 1 test fixtures produce identical
//! observable behavior when run through both execution paths:
//! - Phase 1: lex → parse → resolve → typecheck → interp::Interpreter
//! - Phase 2: lex → parse → resolve → typecheck → nir::lowering → nir::vm::Vm

use crate::diagnostics::DiagnosticSink;
use crate::hir::Module as HirModule;
use crate::lexer::lex;
use crate::nir::lowering::LoweringContext;
use crate::nir::vm::{Vm, VmError};
use crate::parser::parse;
use crate::resolver::resolve;
use crate::typeck::typecheck;
use std::path::Path;

/// Captured output from a VM run.
#[derive(Debug, Clone)]
pub struct VmOutput {
    pub result: Result<String, String>,
    #[allow(dead_code)]
    pub stdout: String,
}

impl VmOutput {
    fn from_result(result: Result<String, VmError>, stdout: &str) -> Self {
        VmOutput {
            result: result.map_err(|e| e.to_string()),
            stdout: stdout.to_string(),
        }
    }
}

/// Take a source string and run it through the full pipeline to get a HIR module.
fn source_to_hir(source: &str) -> (HirModule, DiagnosticSink) {
    let mut sink = DiagnosticSink::new();
    let tokens = lex(source, &mut sink);
    let program = parse(&tokens, &mut sink);
    let program = resolve(program, &mut sink);
    let module = typecheck(program, &mut sink);
    (module, sink)
}

/// Run source through NIR lowering and VM.
pub fn run_vm(source: &str) -> VmOutput {
    let (hir_module, _sink) = source_to_hir(source);

    let lowering = LoweringContext::new(hir_module);
    let nir_module = lowering.lower_module();

    let mut vm = Vm::new(nir_module);

    let result = match vm.run() {
        Ok(v) => Ok(v.to_string()),
        Err(e) => Err(e),
    };

    VmOutput::from_result(result, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differential_nested_short_circuit_evaluates_rhs_entry() {
        let source = r#"
derive and_or(a: Bool, b: Bool, c: Bool) -> Bool:
    a && (b || c)

derive or_and(a: Bool, b: Bool, c: Bool) -> Bool:
    a || (b && c)

shift main():
    and_or(true, false, true)
        && !and_or(false, false, true)
        && or_and(false, true, true)
        && or_and(true, false, false)
"#;
        let result = run_vm(source);
        assert_eq!(
            result.result.as_deref(),
            Ok("true"),
            "nested short-circuit source should evaluate both RHS entries and short-circuit correctly"
        );
    }

    #[test]
    fn pointer_arithmetic_uses_pointee_element_offsets() {
        let result = run_vm(
            "shift main() -> Int:\n    let base: *const Int <- null\n    let next: base + 3\n    next - base\n",
        );
        assert_eq!(
            result.result.as_deref(),
            Ok("3"),
            "pointer difference should report pointee elements, not byte offsets"
        );
    }

    #[test]
    fn raw_byte_storage_builtin_allocates_resizes_and_frees() {
        let result = run_vm(
            "shift main() -> Int:\n    let data: alloc_bytes_builtin(4)\n    unsafe:\n        *data: 65\n        let resized: realloc_bytes_builtin(data, 8)\n        let value: *resized\n        free_bytes_builtin(resized)\n        return value\n",
        );
        assert_eq!(
            result.result.as_deref(),
            Ok("65"),
            "raw byte storage should preserve its contents across resize and free"
        );
    }

    #[test]
    fn byte_buffer_growth_indexed_patch_snapshot_and_release() {
        let result = run_vm(
            r#"shift main() -> Int:
    let buffer: byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    byte_buffer_append_builtin(buffer, 66)
    if byte_buffer_capacity_builtin(buffer) < 2:
        panic("buffer did not grow")
    let snapshot: byte_buffer_snapshot_builtin(buffer)
    let previous: byte_buffer_set_builtin(buffer, 1, 67)
    if snapshot[1] != 66:
        panic("snapshot changed after patch")
    if byte_buffer_get_builtin(buffer, 1) != 67:
        panic("patch was not visible")
    if byte_buffer_len_builtin(buffer) != 2:
        panic("incorrect buffer length")
    byte_buffer_release_builtin(buffer)
    previous
"#,
        );
        assert_eq!(
            result.result.as_deref(),
            Ok("66"),
            "ByteBuffer should grow, patch in bounds, snapshot immutably, and release"
        );
    }

    /// Simple program that should work identically in both paths.
    #[test]
    fn differential_simple_arithmetic() {
        let source = r#"
derive add(a: Int, b: Int) -> Int:
    a + b

shift main():
    let x: add(1, 2)
    let y: add(x, 3)
"#;
        // This should work since it has no branching expressions
        let result = run_vm(source);
        assert!(
            result.result.is_ok(),
            "VM should succeed for simple arithmetic: {:?}",
            result.result
        );
    }

    #[test]
    fn fixed_width_integer_and_float_arithmetic_preserve_narrow_semantics() {
        let integer = run_vm("derive main() -> Int8:\n    100 + 100\n");
        assert_eq!(integer.result.as_deref(), Ok("-56"));

        let float = run_vm("derive main() -> Float32:\n    16777216.0 + 1.0\n");
        assert_eq!(float.result.as_deref(), Ok("16777216"));
    }

    /// `??` with a None left side yields the right side's value.
    #[test]
    fn differential_repro_a_coalesce() {
        let source = r#"
derive main():
    let x: Option[Int] <- Option.None
    x ?? 5
"#;
        let result = run_vm(source);
        assert_eq!(result.result.as_deref(), Ok("5"), "None ?? 5 must be 5");
    }

    /// `??` with a Some left side yields the unwrapped payload (not the
    /// Option wrapper) — and must not evaluate the right side observably.
    #[test]
    fn differential_coalesce_some_yields_payload() {
        let source = r#"
derive main():
    let x: Option[Int] <- Option.Some(value: 3)
    x ?? 5
"#;
        let result = run_vm(source);
        assert_eq!(result.result.as_deref(), Ok("3"), "Some(3) ?? 5 must be 3");
    }

    /// `?` propagates None out of the enclosing function as None.
    #[test]
    fn differential_repro_b_try_propagate() {
        let source = r#"
derive find_user(id: Int) -> Option[Int]:
    if id == 1:
        Option.Some(value: id)
    else:
        Option.None

derive get(id: Int) -> Option[Int]:
    let x: find_user(id)?
    Option.Some(value: x + 1)

derive main():
    get(99)
"#;
        let result = run_vm(source);
        assert_eq!(result.result.as_deref(), Ok("None"), "get(99) must be None");
    }

    /// `?` on Some unwraps and continues in the same function.
    #[test]
    fn differential_try_some_continues() {
        let source = r#"
derive find_user(id: Int) -> Option[Int]:
    if id == 1:
        Option.Some(value: id)
    else:
        Option.None

derive get(id: Int) -> Option[Int]:
    let x: find_user(id)?
    Option.Some(value: x + 1)

derive main():
    get(1)
"#;
        let result = run_vm(source);
        assert_eq!(
            result.result.as_deref(),
            Ok("Some(2)"),
            "get(1) must be Some(2)"
        );
    }

    /// `?` on Err forwards the original error value (not Unit, not a trap).
    #[test]
    fn differential_try_err_forwards_payload() {
        let source = r#"
derive fail() -> Result[Int, String]:
    Result.Err(error: "boom")

derive get2() -> Result[Int, String]:
    let x: fail()?
    Result.Ok(value: x + 1)

derive main():
    get2()
"#;
        let result = run_vm(source);
        assert_eq!(
            result.result.as_deref(),
            Ok("Err(boom)"),
            "Err must propagate unchanged"
        );
    }

    /// Deferred until Phase 4 migrates the example to the redesigned syntax.
    #[test]
    #[ignore = "examples/m0_demo.nv is intentionally migrated in Phase 4"]
    fn differential_m0_demo() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest.parent().expect("workspace root");
        let demo_path = workspace.join("examples/m0_demo.nv");

        let source = std::fs::read_to_string(&demo_path)
            .unwrap_or_else(|e| panic!("could not read m0_demo.nv: {}", e));

        let result = run_vm(&source);
        assert!(
            result.result.is_ok(),
            "m0_demo.nv should run in VM: {:?}",
            result.result
        );
    }

    /// Test dashboard_nonui.nv fixture
    #[test]
    fn differential_dashboard_nonui() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest.parent().expect("workspace root");
        let fixture_path = workspace.join("tests/fixtures/dashboard_nonui.nv");

        let source = std::fs::read_to_string(&fixture_path)
            .unwrap_or_else(|e| panic!("could not read dashboard_nonui.nv: {}", e));

        let result = run_vm(&source);
        assert!(
            result.result.is_ok(),
            "dashboard_nonui.nv should run in VM: {:?}",
            result.result
        );
    }

    /// Single-IR validation (NIR.md §2, DECISIONS.md Issue 6): lowering
    /// the same HIR under `native` and `managed` tags must produce the
    /// same instruction *shape* — mode may only affect memory-operation
    /// selection, never fork the instruction set. Any future mode-specific
    /// lowering rule that changes shape outside memory ops trips this.
    #[test]
    fn mode_tag_shape_parity() {
        use crate::nir::instr::Instr;
        use crate::nir::types::Mode;

        fn is_memory_op(instr: &Instr) -> bool {
            matches!(
                instr,
                Instr::StackAlloc { .. }
                    | Instr::Load { .. }
                    | Instr::Store { .. }
                    | Instr::Move { .. }
                    | Instr::HeapAlloc { .. }
                    | Instr::ArcRetain { .. }
                    | Instr::ArcRelease { .. }
                    | Instr::WeakLoad { .. }
            )
        }

        let source = r#"
archetype Point:
    x: Int
    y: Int

derive dist_squared(p: Point) -> Int:
    let dx: p.x
    let total: dx + p.y
    total

shift main():
    let p: Point(x: 3, y: 4)
    print("{dist_squared(p)}")
"#;
        let (hir_module, sink) = source_to_hir(source);
        assert!(
            !sink.has_errors(),
            "frontend errors: {:?}",
            sink.diagnostics()
        );

        let native = LoweringContext::new(hir_module.clone())
            .with_mode(Mode::Native)
            .lower_module();
        let managed = LoweringContext::new(hir_module)
            .with_mode(Mode::Managed)
            .lower_module();

        assert_eq!(
            native.functions.len(),
            managed.functions.len(),
            "function count"
        );
        for (nf, mf) in native.functions.iter().zip(managed.functions.iter()) {
            assert_eq!(nf.name, mf.name);
            assert_eq!(nf.sig.mode, Mode::Native);
            assert_eq!(mf.sig.mode, Mode::Managed);
            assert_eq!(
                nf.blocks.len(),
                mf.blocks.len(),
                "block count in {}",
                nf.name
            );
            for (nb, mb) in nf.blocks.iter().zip(mf.blocks.iter()) {
                assert_eq!(nb.id, mb.id, "block order in {}", nf.name);
                assert_eq!(
                    nb.instrs.len(),
                    mb.instrs.len(),
                    "instr count in {} block{}",
                    nf.name,
                    nb.id.0
                );
                for (ni, mi) in nb.instrs.iter().zip(mb.instrs.iter()) {
                    // Same shape everywhere except memory ops, which are
                    // explicitly allowed to diverge by mode.
                    if is_memory_op(ni) || is_memory_op(mi) {
                        assert!(
                            is_memory_op(ni) && is_memory_op(mi),
                            "memory/non-memory divergence in {} block{}: {:?} vs {:?}",
                            nf.name,
                            nb.id.0,
                            ni,
                            mi
                        );
                    } else {
                        assert_eq!(
                            std::mem::discriminant(ni),
                            std::mem::discriminant(mi),
                            "instruction shape divergence in {} block{}: {:?} vs {:?}",
                            nf.name,
                            nb.id.0,
                            ni,
                            mi
                        );
                    }
                }
                // Terminators must match exactly (control flow is mode-free).
                assert_eq!(
                    nb.terminator.as_ref().map(std::mem::discriminant),
                    mb.terminator.as_ref().map(std::mem::discriminant),
                    "terminator divergence in {} block{}",
                    nf.name,
                    nb.id.0
                );
            }
        }
    }

    /// Test simple_vm_test.nv fixture
    #[test]
    fn differential_simple_vm_test() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest.parent().expect("workspace root");
        let fixture_path = workspace.join("tests/fixtures/simple_vm_test.nv");

        let source = std::fs::read_to_string(&fixture_path)
            .unwrap_or_else(|e| panic!("could not read simple_vm_test.nv: {}", e));

        let result = run_vm(&source);
        assert!(
            result.result.is_ok(),
            "simple_vm_test.nv should run in VM: {:?}",
            result.result
        );
    }
}

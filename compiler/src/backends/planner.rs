use crate::backends::{BackendError, BackendKind, BackendOptions, BackendPlan, CompilationIntent};
use crate::nir::module::NirModule;

pub fn plan_backend(
    requested: BackendKind,
    module: &NirModule,
    options: &BackendOptions,
) -> Result<BackendPlan, BackendError> {
    if requested != BackendKind::Auto {
        return Ok(BackendPlan {
            backend: requested,
            reason: format!("{} was explicitly requested", requested.as_str()),
        });
    }
    if options.intent == CompilationIntent::Jit {
        return Err(BackendError::new(
            "planner",
            "JIT intent is not available yet: Cranelift currently emits object files, not JIT code",
        ));
    }

    let cranelift_issue = super::cranelift::driver::support_issue(module)
        .or_else(|| super::cranelift::driver::target_support_issue(module, options));
    let wants_llvm = matches!(
        options.intent,
        CompilationIntent::PerformanceCritical
            | CompilationIntent::ComputeIntensive
            | CompilationIntent::Production
    );
    if cranelift_issue.is_none() && !wants_llvm {
        return Ok(BackendPlan {
            backend: BackendKind::Cranelift,
            reason: baseline_reason(options.intent).to_string(),
        });
    }

    let llvm_issue = super::llvm::support_issue(module);
    let needs_llvm = llvm_issue.is_none();
    let clang_available = needs_llvm && super::llvm::clang_available();
    plan_auto(options.intent, cranelift_issue, llvm_issue, clang_available)
}

fn plan_auto(
    intent: CompilationIntent,
    cranelift_issue: Option<String>,
    llvm_issue: Option<String>,
    clang_available: bool,
) -> Result<BackendPlan, BackendError> {
    let wants_llvm = matches!(
        intent,
        CompilationIntent::PerformanceCritical
            | CompilationIntent::ComputeIntensive
            | CompilationIntent::Production
    );

    if intent == CompilationIntent::Jit {
        return Err(BackendError::new(
            "planner",
            "JIT intent is not available yet: Cranelift currently emits object files, not JIT code",
        ));
    }

    match (cranelift_issue, llvm_issue) {
        (None, None) => {
            if wants_llvm {
                if clang_available {
                    Ok(BackendPlan {
                        backend: BackendKind::Llvm,
                        reason: format!("{} intent prefers LLVM optimization", intent_name(intent)),
                    })
                } else {
                    Ok(BackendPlan {
                        backend: BackendKind::Cranelift,
                        reason: format!(
                            "{} intent prefers LLVM, but Clang is unavailable; using Cranelift",
                            intent_name(intent)
                        ),
                    })
                }
            } else {
                Ok(BackendPlan {
                    backend: BackendKind::Cranelift,
                    reason: baseline_reason(intent).to_string(),
                })
            }
        }
        (None, Some(llvm_issue)) => Ok(BackendPlan {
            backend: BackendKind::Cranelift,
            reason: format!("LLVM cannot compile this NIR yet ({llvm_issue}); using Cranelift"),
        }),
        (Some(cranelift_issue), None) => {
            if clang_available {
                Ok(BackendPlan {
                    backend: BackendKind::Llvm,
                    reason: format!(
                        "LLVM is the only compatible backend (Cranelift limitation: {cranelift_issue})"
                    ),
                })
            } else {
                Err(BackendError::new(
                    "planner",
                    format!(
                        "no available backend supports this module: Cranelift: {cranelift_issue}; LLVM: Clang is not available"
                    ),
                ))
            }
        }
        (Some(cranelift_issue), Some(llvm_issue)) => Err(BackendError::new(
            "planner",
            format!(
                "no backend supports this module: Cranelift does not yet lower {cranelift_issue}; LLVM does not yet lower {llvm_issue}"
            ),
        )),
    }
}

fn baseline_reason(intent: CompilationIntent) -> &'static str {
    match intent {
        CompilationIntent::BenchmarkSelected => {
            "no benchmark results are available; using Cranelift as the fast-compile baseline"
        }
        CompilationIntent::ProfileGuided => {
            "no profile data is available; using Cranelift as the fast-compile baseline"
        }
        _ => "intent prioritizes fast compilation; using Cranelift",
    }
}

fn intent_name(intent: CompilationIntent) -> &'static str {
    match intent {
        CompilationIntent::Development => "development",
        CompilationIntent::ShortLived => "short-lived",
        CompilationIntent::PerformanceCritical => "performance-critical",
        CompilationIntent::ComputeIntensive => "compute-intensive",
        CompilationIntent::Production => "production",
        CompilationIntent::LowLatency => "low-latency",
        CompilationIntent::BenchmarkSelected => "benchmark-selected",
        CompilationIntent::ProfileGuided => "profile-guided",
        CompilationIntent::Jit => "JIT",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::types::Ty;
    use crate::nir::instr::{ConstValue, Instr};
    use crate::nir::module::{Block, NirFunction};
    use crate::nir::types::{FuncSig, Mode, NirTy, ValueId};

    fn scalar_module(with_switch: bool) -> NirModule {
        let mut module = NirModule::new();
        let function_id = module.new_func_id();
        let mut function = NirFunction::new(
            function_id,
            "main".to_string(),
            FuncSig::new(vec![], NirTy::native(Ty::Unit), Mode::Native),
            "main".to_string(),
            false,
        );
        let entry_id = module.new_block_id();
        let mut entry = Block::new(entry_id);
        entry.add_instr(Instr::Const {
            dst: ValueId(0),
            value: ConstValue::Int(1),
            ty: NirTy::native(Ty::Int),
        });
        if with_switch {
            let target = module.new_block_id();
            entry.set_terminator(Instr::Switch {
                val: ValueId(0),
                cases: vec![],
                default: target,
            });
            let mut exit = Block::new(target);
            exit.set_terminator(Instr::Return { val: None });
            function.add_block(entry);
            function.add_block(exit);
        } else {
            entry.set_terminator(Instr::Return { val: None });
            function.add_block(entry);
        }
        module.add_function(function);
        module
    }

    fn aggregate_module() -> NirModule {
        let mut module = scalar_module(false);
        let function = module
            .get_function_mut("main")
            .expect("main function exists");
        function.blocks[0].add_instr(Instr::OptionSome {
            dst: ValueId(1),
            val: ValueId(0),
            ty: NirTy::native(Ty::Option(Box::new(Ty::Int))),
        });
        let function_id = module.new_func_id();
        let mut function = NirFunction::new(
            function_id,
            "forward".to_string(),
            FuncSig::new(
                vec![],
                NirTy::native(Ty::Option(Box::new(Ty::Int))),
                Mode::Native,
            ),
            "forward".to_string(),
            false,
        );
        let block_id = module.new_block_id();
        let mut block = Block::new(block_id);
        block.add_instr(Instr::OptionNone {
            dst: ValueId(0),
            ty: NirTy::native(Ty::Option(Box::new(Ty::Int))),
        });
        block.set_terminator(Instr::EarlyReturn { val: ValueId(0) });
        function.add_block(block);
        module.add_function(function);
        module
    }

    fn options(intent: CompilationIntent) -> BackendOptions {
        BackendOptions {
            intent,
            ..BackendOptions::default()
        }
    }

    #[test]
    fn development_defaults_to_cranelift_without_probing_clang() {
        let plan = plan_auto(CompilationIntent::Development, None, None, false)
            .expect("make development plan");
        assert_eq!(plan.backend, BackendKind::Cranelift);
    }

    #[test]
    fn picks_llvm_when_it_is_the_only_backend_for_the_nir() {
        let module = scalar_module(true);
        let plan = plan_backend_with_availability(
            BackendKind::Auto,
            &module,
            &options(CompilationIntent::Development),
            true,
        )
        .expect("plan when LLVM is the only compatible backend");
        assert_eq!(plan.backend, BackendKind::Llvm);
        assert!(plan.reason.contains("only compatible backend"));
    }

    #[test]
    fn performance_intent_uses_llvm_when_clang_is_available() {
        let plan = plan_backend_with_availability(
            BackendKind::Auto,
            &scalar_module(false),
            &options(CompilationIntent::PerformanceCritical),
            true,
        )
        .expect("make performance plan");
        assert_eq!(plan.backend, BackendKind::Llvm);
    }

    #[test]
    fn performance_intent_falls_back_when_clang_is_unavailable() {
        let plan = plan_backend_with_availability(
            BackendKind::Auto,
            &scalar_module(false),
            &options(CompilationIntent::PerformanceCritical),
            false,
        )
        .expect("Cranelift supports this module");
        assert_eq!(plan.backend, BackendKind::Cranelift);
        assert!(plan.reason.contains("Clang is unavailable"));
    }

    #[test]
    fn release_selects_llvm_for_supported_fallible_aggregates() {
        let module = aggregate_module();
        assert_eq!(
            super::super::cranelift::driver::support_issue(&module),
            None
        );
        assert_eq!(super::super::llvm::support_issue(&module), None);
        let plan = plan_backend_with_availability(
            BackendKind::Auto,
            &module,
            &options(CompilationIntent::Production),
            true,
        )
        .expect("LLVM supports this aggregate");
        assert_eq!(plan.backend, BackendKind::Llvm);
        assert!(plan.reason.contains("LLVM"));
    }

    #[test]
    fn only_llvm_compatible_modules_fail_planning_without_clang() {
        let error = plan_backend_with_availability(
            BackendKind::Auto,
            &scalar_module(true),
            &options(CompilationIntent::Development),
            false,
        )
        .expect_err("no toolchain can compile the switch module");
        assert!(error.message.contains("Clang is not available"));
    }

    #[test]
    fn jit_intent_is_rejected_until_a_jit_artifact_exists() {
        let error = plan_backend_with_availability(
            BackendKind::Auto,
            &scalar_module(false),
            &options(CompilationIntent::Jit),
            true,
        )
        .expect_err("object emission is not JIT compilation");
        assert!(error.message.contains("not available yet"));
    }

    #[test]
    fn explicit_backend_request_is_not_overridden() {
        let plan = plan_backend(
            BackendKind::Llvm,
            &scalar_module(false),
            &options(CompilationIntent::Development),
        )
        .expect("make explicit plan");
        assert_eq!(plan.backend, BackendKind::Llvm);
        assert!(plan.reason.contains("explicitly requested"));
    }
}

#[cfg(test)]
fn plan_backend_with_availability(
    requested: BackendKind,
    module: &NirModule,
    options: &BackendOptions,
    clang_available: bool,
) -> Result<BackendPlan, BackendError> {
    if requested != BackendKind::Auto {
        return plan_backend(requested, module, options);
    }
    plan_auto(
        options.intent,
        super::cranelift::driver::support_issue(module),
        super::llvm::support_issue(module),
        clang_available,
    )
}

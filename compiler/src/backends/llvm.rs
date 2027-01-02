//! NIR-to-LLVM IR backend.
//!
//! LLVM IR is rendered directly so the compiler crate does not need to link
//! against a particular LLVM build. Clang is used only for native object
//! emission; Cranelift remains available without an external toolchain.

use crate::backends::{
    ArtifactFormat, BackendArtifact, BackendError, BackendOptions, CodegenBackend,
    OptimizationLevel, TargetSpec,
};
use crate::hir::types::Ty;
use crate::nir::instr::{BitwiseOp, CmpOp, ConstValue, Instr};
use crate::nir::module::{NirFunction, NirModule};
use crate::nir::types::{BlockId, FuncId, ValueId};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub struct LlvmBackend;

impl CodegenBackend for LlvmBackend {
    fn compile(
        &self,
        module: &NirModule,
        options: &BackendOptions,
    ) -> Result<BackendArtifact, BackendError> {
        let target = match &options.target {
            TargetSpec::Host => target_lexicon::HOST.to_string(),
            TargetSpec::Triple(triple) => triple.clone(),
        };
        let ir = emit_llvm_ir(module, options)?;
        let bytes = compile_ir_to_object(&ir, options)?;
        Ok(BackendArtifact {
            format: ArtifactFormat::NativeObject,
            target,
            bytes,
        })
    }
}

/// Render the supported NIR subset as verifier-ready LLVM IR.
///
/// The function is public to make IR inspection and validation possible
/// without requiring Clang to be installed.
pub fn emit_llvm_ir(module: &NirModule, options: &BackendOptions) -> Result<String, BackendError> {
    Emitter::new(module, options)?.emit()
}

pub fn support_issue(module: &NirModule) -> Option<String> {
    for name in &module.repr_c_structs {
        let Some(fields) = module.struct_fields.get(name) else {
            return Some(format!("missing layout for repr(C) struct `{name}`"));
        };
        if let Some((field, ty)) = fields
            .iter()
            .find(|(_, ty)| !super::is_c_abi_type(ty, false))
        {
            return Some(format!(
                "field `{field}` of repr(C) struct `{name}` has unsupported C layout type `{ty}`"
            ));
        }
    }
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main");
    match main {
        None => return Some("module has no `main` entry point".to_string()),
        Some(function) if function.is_extern => {
            return Some("`main` cannot be an imported C function".to_string())
        }
        Some(function)
            if !function.sig.params.is_empty()
                && !(function.sig.params.len() == 1
                    && crate::hir::types::is_world_capability(&function.sig.params[0].inner)) =>
        {
            return Some("native `main` only accepts one `World` capability parameter".to_string())
        }
        Some(function) if !matches!(&function.sig.ret.inner, Ty::Unit | Ty::Int) => {
            return Some("native `main` must return `Unit` or `Int`".to_string())
        }
        _ => {}
    }

    let function_names = HashMap::new();
    for function in &module.functions {
        if function.is_extern
            && (function
                .sig
                .params
                .iter()
                .any(|ty| !super::is_c_abi_import_type(&ty.inner, false))
                || !super::is_c_abi_import_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported C ABI signature",
                function.name
            ));
        }
        if function.is_exported
            && (function
                .sig
                .params
                .iter()
                .any(|ty| !super::is_c_abi_type(&ty.inner, false))
                || !super::is_c_abi_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported C ABI signature; aggregate values must use `Ptr<T>`",
                function.name
            ));
        }
        if function.is_exported
            && (function.is_extern
                || function.name == "main"
                || function.sig.mode != crate::nir::types::Mode::Native
                || function
                    .sig
                    .params
                    .iter()
                    .any(|ty| !super::is_c_abi_type(&ty.inner, false))
                || !super::is_c_abi_type(&function.sig.ret.inner, true))
        {
            return Some(format!(
                "function `{}` has an unsupported exported C ABI signature",
                function.name
            ));
        }
        if let Err(error) = llvm_return_type(&function.sig.ret.inner) {
            return Some(format!("function `{}`: {}", function.name, error.message));
        }
        for param in &function.sig.params {
            if let Err(error) = llvm_ty(&param.inner) {
                return Some(format!("function `{}`: {}", function.name, error.message));
            }
        }
        if function.is_extern {
            continue;
        }
        if function.blocks.is_empty() {
            return Some(format!("function `{}` has no blocks", function.name));
        }
        for block in &function.blocks {
            if block.id != function.blocks[0].id && !block.params.is_empty() {
                return Some(format!(
                    "block {} has unsupported block parameters",
                    block.id
                ));
            }
            for instr in block.instrs.iter().chain(block.terminator.iter()) {
                if !is_supported(instr) {
                    return Some(format!("`{instr}` in function `{}`", function.name));
                }
            }
        }
        let types = match collect_value_types(function) {
            Ok(types) => types,
            Err(error) => return Some(format!("function `{}`: {}", function.name, error.message)),
        };
        for instr in function
            .blocks
            .iter()
            .flat_map(|block| block.instrs.iter().chain(block.terminator.iter()))
        {
            if let Instr::ToString { src, from_ty, .. } = instr {
                let inferred_ty = if matches!(from_ty, Ty::Unknown) {
                    types.get(src).unwrap_or(from_ty)
                } else {
                    from_ty
                };
                if !(inferred_ty.is_integer()
                    || inferred_ty.is_float()
                    || matches!(inferred_ty, Ty::Bool | Ty::Char | Ty::String))
                {
                    return Some(format!(
                        "ToString of `{inferred_ty}` in `{}`",
                        function.name
                    ));
                }
            }
            if let Some(issue) = llvm_aggregate_issue(instr, &types, &module.struct_fields) {
                return Some(format!("function `{}`: {issue}", function.name));
            }
        }
        let emitter = FunctionEmitter::new(
            function,
            &types,
            &module.struct_fields,
            &module.repr_c_structs,
            &function_names,
            function.name == "main",
            8,
        );
        if let Err(error) = emitter.validate_cfg() {
            return Some(format!("function `{}`: {}", function.name, error.message));
        }
    }
    None
}

pub fn clang_available() -> bool {
    Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn compile_ir_to_object(ir: &str, options: &BackendOptions) -> Result<Vec<u8>, BackendError> {
    let temp = TempDir::create()?;
    let input = temp.path.join("module.ll");
    let output = temp.path.join("module.o");
    let target_triple = match &options.target {
        TargetSpec::Host => target_lexicon::HOST,
        TargetSpec::Triple(triple) => {
            triple.parse::<target_lexicon::Triple>().map_err(|error| {
                BackendError::new("llvm", format!("invalid target triple `{triple}`: {error}"))
            })?
        }
    };
    std::fs::write(&input, ir)
        .map_err(|error| BackendError::new("llvm", format!("write temporary IR: {error}")))?;

    let mut command = Command::new("clang");
    command
        .arg("-x")
        .arg("ir")
        .arg("-c")
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .arg(match options.optimization {
            OptimizationLevel::Default | OptimizationLevel::Speed => "-O2",
            OptimizationLevel::None => "-O0",
            OptimizationLevel::SpeedAndSize => "-Os",
        });
    if target_triple.environment != target_lexicon::Environment::Msvc {
        command.arg("-fPIC");
    }
    if let TargetSpec::Triple(triple) = &options.target {
        command.arg(format!("--target={triple}"));
    }
    let result = command.output().map_err(|error| {
        BackendError::new(
            "llvm",
            format!("could not run `clang` to emit a native object: {error}"),
        )
    })?;
    if !result.status.success() {
        return Err(BackendError::new(
            "llvm",
            format!(
                "Clang failed to emit a native object ({}): {}",
                result.status,
                String::from_utf8_lossy(&result.stderr).trim()
            ),
        ));
    }
    let bytes = std::fs::read(output)
        .map_err(|error| BackendError::new("llvm", format!("read native object: {error}")))?;
    if bytes.is_empty() {
        return Err(BackendError::new(
            "llvm",
            "Clang emitted an empty native object",
        ));
    }
    Ok(bytes)
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create() -> Result<Self, BackendError> {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("noctivue-llvm-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).map_err(|error| {
            BackendError::new("llvm", format!("create temp directory: {error}"))
        })?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct Emitter<'a> {
    module: &'a NirModule,
    options: &'a BackendOptions,
    functions: HashMap<FuncId, String>,
    pointer_size: u64,
    output: String,
}

impl<'a> Emitter<'a> {
    fn new(module: &'a NirModule, options: &'a BackendOptions) -> Result<Self, BackendError> {
        let functions = module
            .functions
            .iter()
            .map(|function| {
                let symbol = if function.name == "main" && !function.is_extern {
                    "noctivue_main".to_string()
                } else {
                    function.name.clone()
                };
                (function.id, llvm_name(&symbol))
            })
            .collect();
        Ok(Self {
            module,
            options,
            functions,
            pointer_size: u64::from(super::target_pointer_width(options)? / 8),
            output: String::new(),
        })
    }

    fn emit(mut self) -> Result<String, BackendError> {
        if self
            .module
            .functions
            .iter()
            .any(|function| function.name == "main" && function.is_extern)
        {
            return Err(llvm_error(
                "an imported C function cannot be the program entry point",
            ));
        }
        if !self
            .module
            .functions
            .iter()
            .any(|function| function.name == "main" && !function.is_extern)
        {
            return Err(llvm_error("no `main` function found in module"));
        }
        writeln!(self.output, "source_filename = \"noctivue\"").unwrap();
        if let TargetSpec::Triple(triple) = &self.options.target {
            writeln!(self.output, "target triple = \"{}\"\n", llvm_string(triple)).unwrap();
        }

        self.emit_repr_c_type_declarations()?;
        self.emit_string_globals();
        self.emit_runtime_declarations();
        let mut extern_signatures = HashMap::<String, String>::new();
        for function in &self.module.functions {
            if function.is_extern {
                let symbol = self.functions[&function.id].clone();
                let params = function
                    .sig
                    .params
                    .iter()
                    .map(|ty| llvm_ty(&ty.inner))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ");
                let ret = llvm_return_type(&function.sig.ret.inner)?;
                let signature = format!("{ret}({params})");
                if let Some(previous) = extern_signatures.get(&symbol) {
                    if previous != &signature {
                        return Err(llvm_error(format!(
                            "external symbol `{}` has conflicting signatures",
                            function.name
                        )));
                    }
                    continue;
                }
                extern_signatures.insert(symbol, signature);
            }
            self.emit_function(function)?;
        }
        Ok(self.output)
    }

    fn emit_repr_c_type_declarations(&mut self) -> Result<(), BackendError> {
        let mut names: Vec<_> = self.module.repr_c_structs.iter().collect();
        names.sort();
        for name in names {
            let fields =
                self.module.struct_fields.get(name).ok_or_else(|| {
                    llvm_error(format!("missing layout for repr(C) struct `{name}`"))
                })?;
            let field_types = fields
                .iter()
                .map(|(_, ty)| llvm_ty(ty))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            writeln!(
                self.output,
                "{} = type {{ {field_types} }}",
                llvm_repr_c_type_name(name)
            )
            .unwrap();
        }
        if !self.module.repr_c_structs.is_empty() {
            self.output.push('\n');
        }
        Ok(())
    }

    fn emit_string_globals(&mut self) {
        for function in &self.module.functions {
            for block in &function.blocks {
                for instr in &block.instrs {
                    if let Instr::Const {
                        dst,
                        value: ConstValue::String(value),
                        ..
                    } = instr
                    {
                        let global = format!("@noct_str_{}_{}", function.id.0, dst.0);
                        let mut bytes = String::new();
                        for byte in value.as_bytes().iter().chain(std::iter::once(&0)) {
                            write!(bytes, "\\{byte:02X}").unwrap();
                        }
                        writeln!(
                            self.output,
                            "{global} = private unnamed_addr constant [{} x i8] c\"{bytes}\"",
                            value.len() + 1
                        )
                        .unwrap();
                    }
                }
            }
        }
        self.output.push('\n');
    }

    fn emit_runtime_declarations(&mut self) {
        use crate::backends::cranelift::abi::RUNTIME_IMPORTS;

        for (name, params, returns) in RUNTIME_IMPORTS {
            let params = params
                .iter()
                .map(|ty| llvm_clif_type(*ty))
                .collect::<Vec<_>>()
                .join(", ");
            let ret = returns
                .first()
                .map(|ty| llvm_clif_type(*ty))
                .unwrap_or("void");
            writeln!(self.output, "declare {ret} {}({params})", llvm_name(name)).unwrap();
        }
        self.output.push_str("declare void @llvm.trap()\n");
        self.output.push('\n');
    }

    fn emit_function(&mut self, function: &NirFunction) -> Result<(), BackendError> {
        let is_entry = function.name == "main" && !function.is_extern;
        if function.is_extern {
            let params = function
                .sig
                .params
                .iter()
                .map(|ty| llvm_ty(&ty.inner))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            let ret = llvm_return_type(&function.sig.ret.inner)?;
            writeln!(
                self.output,
                "declare {ret} {}({params})\n",
                self.functions[&function.id]
            )
            .unwrap();
            return Ok(());
        }
        if function.blocks.is_empty() {
            return Err(llvm_error(format!(
                "function `{}` has no blocks",
                function.name
            )));
        }
        let main_has_world = function.sig.params.len() == 1
            && crate::hir::types::is_world_capability(&function.sig.params[0].inner);
        if is_entry && !function.sig.params.is_empty() && !main_has_world {
            return Err(llvm_error(
                "main parameters other than one World capability are not supported",
            )
            .with_span(function.first_source_span().cloned()));
        }
        for block in &function.blocks {
            for instr in block.instrs.iter().chain(block.terminator.iter()) {
                if !is_supported(instr) {
                    return Err(llvm_error(format!(
                        "instruction `{instr}` is not yet supported in function `{}`",
                        function.name
                    ))
                    .with_span(function.span_for_instr(instr).cloned()));
                }
            }
        }
        let value_types = collect_value_types(function)
            .map_err(|error| error.with_span(function.first_source_span().cloned()))?;
        for block in &function.blocks {
            if block.id != function.blocks[0].id && !block.params.is_empty() {
                let span = block
                    .params
                    .first()
                    .and_then(|(value, _)| function.source_spans.get(value).cloned())
                    .or_else(|| function.first_source_span().cloned());
                return Err(llvm_error(format!(
                    "block {} in `{}` has unsupported block parameters",
                    block.id, function.name
                ))
                .with_span(span));
            }
        }

        let params = if is_entry {
            String::new()
        } else {
            function
                .sig
                .params
                .iter()
                .enumerate()
                .map(|(index, ty)| Ok(format!("{} %arg{index}", llvm_ty(&ty.inner)?)))
                .collect::<Result<Vec<_>, BackendError>>()?
                .join(", ")
        };
        let ret_ty = if is_entry {
            "i64"
        } else {
            llvm_return_type(&function.sig.ret.inner)?
        };
        let linkage = if is_entry || function.is_extern || function.is_exported {
            ""
        } else {
            "internal "
        };
        writeln!(
            self.output,
            "define {linkage}{ret_ty} {}({params}) {{",
            self.functions[&function.id]
        )
        .unwrap();

        let mut body = FunctionEmitter::new(
            function,
            &value_types,
            &self.module.struct_fields,
            &self.module.repr_c_structs,
            &self.functions,
            is_entry,
            self.pointer_size,
        );
        body.emit()
            .map_err(|error| error.with_span(function.first_source_span().cloned()))?;
        self.output.push_str(&body.output);
        self.output.push_str("}\n\n");
        Ok(())
    }
}

struct FunctionEmitter<'a> {
    function: &'a NirFunction,
    types: &'a HashMap<ValueId, Ty>,
    struct_fields: &'a HashMap<String, Vec<(String, Ty)>>,
    repr_c_structs: &'a HashSet<String>,
    function_names: &'a HashMap<FuncId, String>,
    is_entry: bool,
    pointer_size: u64,
    output: String,
    next_temp: u32,
    phi_blocks: HashSet<BlockId>,
}

impl<'a> FunctionEmitter<'a> {
    fn new(
        function: &'a NirFunction,
        types: &'a HashMap<ValueId, Ty>,
        struct_fields: &'a HashMap<String, Vec<(String, Ty)>>,
        repr_c_structs: &'a HashSet<String>,
        function_names: &'a HashMap<FuncId, String>,
        is_entry: bool,
        pointer_size: u64,
    ) -> Self {
        let phi_blocks = function
            .blocks
            .iter()
            .filter(|block| {
                block
                    .instrs
                    .iter()
                    .take_while(|instr| matches!(instr, Instr::Phi { .. }))
                    .next()
                    .is_some()
            })
            .map(|block| block.id)
            .collect();
        Self {
            function,
            types,
            struct_fields,
            repr_c_structs,
            function_names,
            is_entry,
            pointer_size,
            output: String::new(),
            next_temp: 0,
            phi_blocks,
        }
    }

    fn emit(&mut self) -> Result<(), BackendError> {
        self.validate_cfg()?;
        let entry = self.function.blocks.first().ok_or_else(|| {
            llvm_error(format!("function `{}` has no blocks", self.function.name))
        })?;
        self.line(format!("b{}:", entry.id.0));
        let mut ids: Vec<_> = self.types.keys().copied().collect();
        ids.sort_by_key(|id| id.0);
        for id in ids {
            let ty = llvm_ty(&self.types[&id])?;
            self.line(format!("  %v{} = alloca {ty}", id.0));
        }
        if let Some(entry) = self.function.blocks.first() {
            if entry.params.len() != self.function.sig.params.len() {
                return Err(llvm_error(format!(
                    "entry block declares {} parameters but signature declares {}",
                    entry.params.len(),
                    self.function.sig.params.len()
                )));
            }
            for (index, (id, _)) in entry.params.iter().enumerate() {
                let ty = llvm_ty(&self.types[id])?;
                let value = if self.is_entry
                    && self.function.sig.params.len() == 1
                    && crate::hir::types::is_world_capability(&self.function.sig.params[0].inner)
                {
                    "1".to_string()
                } else {
                    format!("%arg{index}")
                };
                self.line(format!("  store {ty} {value}, ptr %v{}", id.0));
            }
        }

        for (index, block) in self.function.blocks.iter().enumerate() {
            if index != 0 {
                self.line(format!("b{}:", block.id.0));
            }
            for instr in &block.instrs {
                if matches!(instr, Instr::Phi { .. }) {
                    continue;
                }
                let span = self.function.span_for_instr(instr).cloned();
                self.emit_instr(instr)
                    .map_err(|error| error.with_span(span))?;
            }
            let terminator = block.terminator.as_ref().ok_or_else(|| {
                llvm_error(format!(
                    "block {} in `{}` has no terminator",
                    block.id, self.function.name
                ))
            })?;
            let span = self.function.span_for_instr(terminator).cloned();
            self.emit_terminator(block.id, terminator)
                .map_err(|error| error.with_span(span))?;
        }
        self.emit_phi_edges()?;
        Ok(())
    }

    fn validate_cfg(&self) -> Result<(), BackendError> {
        let block_ids: HashSet<_> = self.function.blocks.iter().map(|block| block.id).collect();
        let entry = self.function.blocks.first().map(|block| block.id);
        for block in &self.function.blocks {
            let mut saw_non_phi = false;
            for instr in &block.instrs {
                if matches!(instr, Instr::Phi { .. }) {
                    if saw_non_phi {
                        return Err(llvm_error(format!(
                            "Phi instruction in block {} is not block-leading",
                            block.id
                        )));
                    }
                    if Some(block.id) == entry {
                        return Err(llvm_error("entry block cannot contain a Phi"));
                    }
                } else {
                    saw_non_phi = true;
                }
            }
            let terminator = block.terminator.as_ref().ok_or_else(|| {
                llvm_error(format!(
                    "block {} in `{}` has no terminator",
                    block.id, self.function.name
                ))
            })?;
            for target in successor_blocks(terminator) {
                if !block_ids.contains(&target) {
                    return Err(llvm_error(format!(
                        "block {} branches to missing block {target}",
                        block.id
                    )));
                }
            }
        }
        for block in &self.function.blocks {
            for instr in block
                .instrs
                .iter()
                .take_while(|instr| matches!(instr, Instr::Phi { .. }))
            {
                let Instr::Phi { dst, incoming, .. } = instr else {
                    unreachable!()
                };
                for (value, predecessor) in incoming {
                    let pred = self
                        .function
                        .blocks
                        .iter()
                        .find(|candidate| candidate.id == *predecessor)
                        .ok_or_else(|| {
                            llvm_error(format!(
                                "Phi {dst} references missing predecessor {predecessor}"
                            ))
                        })?;
                    if !pred
                        .terminator
                        .as_ref()
                        .map(successor_blocks)
                        .unwrap_or_default()
                        .contains(&block.id)
                    {
                        return Err(llvm_error(format!(
                            "Phi {dst} in block {} references non-predecessor {predecessor}",
                            block.id
                        )));
                    }
                    let value_ty = self.types.get(value).ok_or_else(|| {
                        llvm_error(format!("Phi {dst} references untyped value {value}"))
                    })?;
                    let dst_ty = self
                        .types
                        .get(dst)
                        .ok_or_else(|| llvm_error(format!("Phi destination {dst} has no type")))?;
                    if merge_phi_types(value_ty, dst_ty).is_none() {
                        return Err(llvm_error(format!(
                            "Phi {dst} merges incompatible types `{value_ty}` and `{dst_ty}`"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn emit_instr(&mut self, instr: &Instr) -> Result<(), BackendError> {
        match instr {
            Instr::Const { dst, value, ty } => self.emit_const(*dst, value, &ty.inner),
            Instr::FuncRef { dst, func, .. } => {
                let target = self.function_names.get(func).ok_or_else(|| {
                    llvm_error(format!("function reference has unknown function {func}"))
                })?;
                self.store(*dst, "ptr", target);
                Ok(())
            }
            Instr::ClosureNew {
                dst,
                func,
                captured,
                ty,
            } => {
                if !matches!(ty.inner, Ty::Fn(_, _)) {
                    return Err(llvm_error("closure type must be a function type"));
                }
                let target = self.function_names.get(func).ok_or_else(|| {
                    llvm_error(format!("closure references unknown function {func}"))
                })?;
                let function_raw = self.temp();
                self.line(format!("  {function_raw} = ptrtoint ptr {target} to i64"));
                let env_bytes = (captured.len() as i64 * 16).to_string();
                let env_raw = self.temp();
                self.line(format!(
                    "  {env_raw} = call i64 {}(i64 {env_bytes})",
                    llvm_name("noctivue_rt_alloc_bytes")
                ));
                for (index, capture) in captured.iter().enumerate() {
                    let capture_ty = self.types.get(capture).cloned().unwrap_or(Ty::Unknown);
                    let raw = self.ordered_value_to_i64(*capture, &capture_ty)?;
                    let kind = crate::backends::cranelift::abi::closure_capture_kind(&capture_ty);
                    let env_ptr = self.temp();
                    self.line(format!("  {env_ptr} = inttoptr i64 {env_raw} to ptr"));
                    let slot_ptr = self.temp();
                    self.line(format!(
                        "  {slot_ptr} = getelementptr i8, ptr {env_ptr}, i64 {}",
                        index * 16
                    ));
                    self.line(format!("  store i64 {kind}, ptr {slot_ptr}"));
                    let value_ptr = self.temp();
                    self.line(format!(
                        "  {value_ptr} = getelementptr i8, ptr {env_ptr}, i64 {}",
                        index * 16 + 8
                    ));
                    self.line(format!("  store i64 {raw}, ptr {value_ptr}"));
                }
                let handle = self.temp();
                self.line(format!(
                    "  {handle} = call i64 {}(i64 {function_raw}, i64 {env_raw}, i64 {env_bytes})",
                    llvm_name("noctivue_rt_closure_new")
                ));
                self.store(*dst, "i64", &handle);
                Ok(())
            }
            Instr::ClosureEnvGet {
                dst,
                env,
                index,
                ty,
            } => {
                let (_, env_raw) = self.load(*env)?;
                let env_ptr = self.temp();
                self.line(format!("  {env_ptr} = inttoptr i64 {env_raw} to ptr"));
                let slot_ptr = self.temp();
                self.line(format!(
                    "  {slot_ptr} = getelementptr i8, ptr {env_ptr}, i64 {}",
                    *index as usize * 16 + 8
                ));
                let raw = self.temp();
                self.line(format!("  {raw} = load i64, ptr {slot_ptr}"));
                let target_ty = llvm_ty(&ty.inner)?;
                let value = self.ordered_value_from_i64(&raw, &ty.inner)?;
                self.store(*dst, &target_ty, &value);
                Ok(())
            }
            Instr::ClosureCall {
                dst,
                closure,
                args,
                ret_ty,
            } => {
                if matches!(
                    self.types.get(closure),
                    Some(Ty::Named(name, args)) if name == "CFunction" && args.len() == 1
                ) {
                    return self.emit_indirect_call(*dst, *closure, args, &ret_ty.inner);
                }
                let (_, handle) = self.load(*closure)?;
                let handle_ptr = self.temp();
                self.line(format!("  {handle_ptr} = inttoptr i64 {handle} to ptr"));
                let func_slot = self.temp();
                let env_slot = self.temp();
                self.line(format!(
                    "  {func_slot} = getelementptr i8, ptr {handle_ptr}, i64 0"
                ));
                self.line(format!(
                    "  {env_slot} = getelementptr i8, ptr {handle_ptr}, i64 8"
                ));
                let func_raw = self.temp();
                let env_raw = self.temp();
                self.line(format!("  {func_raw} = load i64, ptr {func_slot}"));
                self.line(format!("  {env_raw} = load i64, ptr {env_slot}"));
                let target = self.temp();
                self.line(format!("  {target} = inttoptr i64 {func_raw} to ptr"));
                let mut args_ir = vec![format!("i64 {env_raw}")];
                for arg in args {
                    let (ty, value) = self.load(*arg)?;
                    args_ir.push(format!("{ty} {value}"));
                }
                if matches!(ret_ty.inner, Ty::Unit) {
                    self.line(format!("  call void {target}({})", args_ir.join(", ")));
                    self.store(*dst, "i8", "0");
                } else {
                    let ty = llvm_ty(&ret_ty.inner)?;
                    let result = self.temp();
                    self.line(format!(
                        "  {result} = call {ty} {target}({})",
                        args_ir.join(", ")
                    ));
                    self.store(*dst, &ty, &result);
                }
                Ok(())
            }
            Instr::ClosureRelease { closure } => {
                let (_, handle) = self.load(*closure)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_closure_release")
                ));
                Ok(())
            }
            Instr::ClosureRetain { closure } => {
                let (_, handle) = self.load(*closure)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_closure_retain")
                ));
                Ok(())
            }
            Instr::WeakRetain { weak } => {
                let (_, handle) = self.load(*weak)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_weak_retain")
                ));
                Ok(())
            }
            Instr::UnownedRetain { unowned } => {
                let (_, handle) = self.load(*unowned)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_unowned_retain")
                ));
                Ok(())
            }
            Instr::WeakRelease { weak } => {
                let (_, handle) = self.load(*weak)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_weak_release")
                ));
                Ok(())
            }
            Instr::UnownedRelease { unowned } => {
                let (_, handle) = self.load(*unowned)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_unowned_release")
                ));
                Ok(())
            }
            Instr::Move { dst, src } => {
                let (ty, value) = self.load(*src)?;
                self.store(*dst, &ty, &value);
                Ok(())
            }
            Instr::StackAlloc { dst, ty } => {
                let value_ty = llvm_ty(&ty.inner)?;
                let address = self.temp();
                self.line(format!("  {address} = alloca {value_ty}"));
                self.store(*dst, "ptr", &address);
                Ok(())
            }
            Instr::Load { dst, src, ty } => {
                let (_, pointer) = self.load(*src)?;
                let value_ty = llvm_ty(&ty.inner)?;
                let value = self.temp();
                self.line(format!("  {value} = load {value_ty}, ptr {pointer}"));
                self.store(*dst, value_ty, &value);
                Ok(())
            }
            Instr::Store { val, ptr } => {
                let value_ty = llvm_ty(
                    self.types
                        .get(val)
                        .ok_or_else(|| llvm_error(format!("value {val} has no inferred type")))?,
                )?;
                let (_, value) = self.load(*val)?;
                let (_, pointer) = self.load(*ptr)?;
                self.line(format!("  store {value_ty} {value}, ptr {pointer}"));
                Ok(())
            }
            Instr::RawAlloc { dst, bytes, .. } => {
                let (_, bytes) = self.load(*bytes)?;
                let address = self.temp();
                self.line(format!(
                    "  {address} = call i64 {}(i64 {bytes})",
                    llvm_name("noctivue_rt_alloc_bytes")
                ));
                let pointer = self.temp();
                self.line(format!("  {pointer} = inttoptr i64 {address} to ptr"));
                self.store(*dst, "ptr", &pointer);
                Ok(())
            }
            Instr::RawRealloc {
                dst, ptr, bytes, ..
            } => {
                let (_, pointer) = self.load(*ptr)?;
                let (_, bytes) = self.load(*bytes)?;
                let address = self.temp();
                self.line(format!("  {address} = ptrtoint ptr {pointer} to i64"));
                let resized_address = self.temp();
                self.line(format!(
                    "  {resized_address} = call i64 {}(i64 {address}, i64 {bytes})",
                    llvm_name("noctivue_rt_realloc_bytes")
                ));
                let resized = self.temp();
                self.line(format!(
                    "  {resized} = inttoptr i64 {resized_address} to ptr"
                ));
                self.store(*dst, "ptr", &resized);
                Ok(())
            }
            Instr::RawFree { ptr } => {
                let (_, pointer) = self.load(*ptr)?;
                let address = self.temp();
                self.line(format!("  {address} = ptrtoint ptr {pointer} to i64"));
                self.line(format!(
                    "  call void {}(i64 {address})",
                    llvm_name("noctivue_rt_free_bytes")
                ));
                Ok(())
            }
            Instr::ByteBuffer { dst, op, args, .. } => {
                use crate::nir::instr::ByteBufferOp;
                let op_code = op.runtime_code();
                let (handle, index, value) = match op {
                    ByteBufferOp::New => ("0".to_string(), self.load(args[0])?.1, "0".to_string()),
                    ByteBufferOp::Clone => {
                        (self.load(args[0])?.1, "0".to_string(), "0".to_string())
                    }
                    ByteBufferOp::Length
                    | ByteBufferOp::Capacity
                    | ByteBufferOp::Snapshot
                    | ByteBufferOp::Release
                    | ByteBufferOp::ViewLength
                    | ByteBufferOp::ViewRelease => {
                        (self.load(args[0])?.1, "0".to_string(), "0".to_string())
                    }
                    ByteBufferOp::Append => (
                        self.load(args[0])?.1,
                        "0".to_string(),
                        self.load(args[1])?.1,
                    ),
                    ByteBufferOp::Get => (
                        self.load(args[0])?.1,
                        self.load(args[1])?.1,
                        "0".to_string(),
                    ),
                    ByteBufferOp::ViewGet => (
                        self.load(args[0])?.1,
                        self.load(args[1])?.1,
                        "0".to_string(),
                    ),
                    ByteBufferOp::Slice => (
                        self.load(args[0])?.1,
                        self.load(args[1])?.1,
                        self.load(args[2])?.1,
                    ),
                    ByteBufferOp::Align => (
                        self.load(args[0])?.1,
                        self.load(args[1])?.1,
                        "0".to_string(),
                    ),
                    ByteBufferOp::Write { scalar, .. } => (
                        self.load(args[0])?.1,
                        "0".to_string(),
                        self.ordered_value_to_i64(args[1], &scalar.ty())?,
                    ),
                    ByteBufferOp::Set | ByteBufferOp::Patch { .. } => (
                        self.load(args[0])?.1,
                        self.load(args[1])?.1,
                        if let ByteBufferOp::Patch { scalar, .. } = op {
                            self.ordered_value_to_i64(args[2], &scalar.ty())?
                        } else {
                            self.load(args[2])?.1
                        },
                    ),
                };
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {op_code}, i64 {handle}, i64 {index}, i64 {value})",
                    llvm_name("noctivue_rt_byte_buffer_op")
                ));
                self.store(*dst, "i64", &result);
                Ok(())
            }
            Instr::OrderedCollection {
                dst,
                op,
                args,
                key_ty,
                value_ty,
                key_kind,
                compare_func,
                ty,
                ..
            } => {
                use crate::nir::instr::OrderedCollectionOp as Op;
                let zero = "0".to_string();
                let (handle, key, value, index) = match op {
                    Op::MapNew | Op::SetNew => {
                        (zero.clone(), zero.clone(), zero.clone(), zero.clone())
                    }
                    Op::MapLength | Op::SetLength | Op::MapRelease | Op::SetRelease => (
                        self.load(args[0])?.1,
                        zero.clone(),
                        zero.clone(),
                        zero.clone(),
                    ),
                    Op::MapInsert => (
                        self.load(args[0])?.1,
                        self.ordered_value_to_i64(args[1], key_ty)?,
                        self.ordered_value_to_i64(
                            args[2],
                            value_ty.as_ref().ok_or_else(|| {
                                llvm_error("ordered Map insertion has no value type")
                            })?,
                        )?,
                        zero.clone(),
                    ),
                    Op::SetInsert
                    | Op::MapContains
                    | Op::MapRemove
                    | Op::SetContains
                    | Op::SetRemove => (
                        self.load(args[0])?.1,
                        self.ordered_value_to_i64(args[1], key_ty)?,
                        zero.clone(),
                        zero.clone(),
                    ),
                    Op::MapGetOr => (
                        self.load(args[0])?.1,
                        self.ordered_value_to_i64(args[1], key_ty)?,
                        self.ordered_value_to_i64(
                            args[2],
                            value_ty
                                .as_ref()
                                .ok_or_else(|| llvm_error("ordered Map get has no value type"))?,
                        )?,
                        zero.clone(),
                    ),
                    Op::MapKeyAt | Op::MapValueAt | Op::SetAt => (
                        self.load(args[0])?.1,
                        zero.clone(),
                        zero.clone(),
                        self.load(args[1])?.1,
                    ),
                };
                let op_code = match op {
                    Op::MapNew | Op::SetNew => 0,
                    Op::MapLength | Op::SetLength => 1,
                    Op::MapInsert | Op::SetInsert => 2,
                    Op::MapContains | Op::SetContains => 3,
                    Op::MapGetOr => 4,
                    Op::MapRemove | Op::SetRemove => 5,
                    Op::MapKeyAt | Op::SetAt => 6,
                    Op::MapValueAt => 7,
                    Op::MapRelease | Op::SetRelease => 8,
                };
                let comparator = if let Some(func_id) = compare_func {
                    let target = self.function_names.get(func_id).ok_or_else(|| {
                        llvm_error(format!(
                            "ordered collection comparator function {func_id} is unresolved"
                        ))
                    })?;
                    format!("ptrtoint (ptr {target} to i64)")
                } else {
                    zero.clone()
                };
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {op_code}, i64 {handle}, i64 {key}, i64 {value}, i64 {index}, i64 {comparator}, i64 {key_kind})",
                    llvm_name("noctivue_rt_ordered_map_op")
                ));
                let result_ty = match op {
                    Op::MapKeyAt | Op::SetAt => key_ty,
                    Op::MapValueAt => value_ty
                        .as_ref()
                        .ok_or_else(|| llvm_error("ordered Map value lookup has no value type"))?,
                    _ => &ty.inner,
                };
                let result = self.ordered_value_from_i64(&result, result_ty)?;
                self.store(*dst, llvm_ty(result_ty)?, &result);
                Ok(())
            }
            Instr::HeapAlloc { dst, src, .. } => {
                let source_ty = self
                    .types
                    .get(src)
                    .ok_or_else(|| llvm_error(format!("value {src} has no inferred type")))?;
                let (_, value) = self.load(*src)?;
                let value = self.encode_i64(source_ty, &value)?;
                let handle = self.temp();
                self.line(format!(
                    "  {handle} = call i64 {}(i64 {value})",
                    llvm_name("noctivue_rt_arc_alloc")
                ));
                self.store(*dst, "i64", &handle);
                Ok(())
            }
            Instr::ArcRetain { src } => {
                let (_, handle) = self.load(*src)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_arc_retain")
                ));
                Ok(())
            }
            Instr::ArcLoad { dst, src, ty } => {
                let (_, handle) = self.load(*src)?;
                let packed = self.temp();
                self.line(format!(
                    "  {packed} = call i64 {}(i64 {handle})",
                    llvm_name("noctivue_rt_arc_load")
                ));
                let value = self.decode_i64(&ty.inner, &packed)?;
                self.store(*dst, llvm_ty(&ty.inner)?, &value);
                Ok(())
            }
            Instr::ArcId { dst, src } => {
                let (_, handle) = self.load(*src)?;
                self.store(*dst, "i64", &handle);
                Ok(())
            }
            Instr::StaticLoad { dst, id, ty } => {
                let packed = self.temp();
                self.line(format!(
                    "  {packed} = call i64 {}(i64 {id})",
                    llvm_name("noctivue_rt_static_load")
                ));
                let value = self.decode_i64(&ty.inner, &packed)?;
                self.store(*dst, llvm_ty(&ty.inner)?, &value);
                Ok(())
            }
            Instr::StaticStore { id, src, ty } => {
                let (_, value) = self.load(*src)?;
                let packed = self.encode_i64(&ty.inner, &value)?;
                self.line(format!(
                    "  call void {}(i64 {id}, i64 {packed})",
                    llvm_name("noctivue_rt_static_store")
                ));
                Ok(())
            }
            Instr::ArcRelease { src } => {
                let (_, handle) = self.load(*src)?;
                self.line(format!(
                    "  call void {}(i64 {handle})",
                    llvm_name("noctivue_rt_arc_release")
                ));
                Ok(())
            }
            Instr::WeakCreate { dst, src, .. } => {
                let (_, handle) = self.load(*src)?;
                let weak = self.temp();
                self.line(format!(
                    "  {weak} = call i64 {}(i64 {handle})",
                    llvm_name("noctivue_rt_weak_create")
                ));
                self.store(*dst, "i64", &weak);
                Ok(())
            }
            Instr::WeakLoad { dst, src, .. } => {
                let (_, handle) = self.load(*src)?;
                let option = self.temp();
                self.line(format!(
                    "  {option} = call i64 {}(i64 {handle})",
                    llvm_name("noctivue_rt_weak_load")
                ));
                self.store(*dst, "i64", &option);
                Ok(())
            }
            Instr::UnownedCreate { dst, src, .. } => {
                let (_, handle) = self.load(*src)?;
                let unowned = self.temp();
                self.line(format!(
                    "  {unowned} = call i64 {}(i64 {handle})",
                    llvm_name("noctivue_rt_unowned_create")
                ));
                self.store(*dst, "i64", &unowned);
                Ok(())
            }
            Instr::UnownedLoad { dst, src, ty } => {
                let (_, handle) = self.load(*src)?;
                let packed = self.temp();
                self.line(format!(
                    "  {packed} = call i64 {}(i64 {handle})",
                    llvm_name("noctivue_rt_unowned_load")
                ));
                let value = self.decode_i64(&ty.inner, &packed)?;
                self.store(*dst, llvm_ty(&ty.inner)?, &value);
                Ok(())
            }
            Instr::Add { dst, lhs, rhs, ty }
            | Instr::Sub { dst, lhs, rhs, ty }
            | Instr::Mul { dst, lhs, rhs, ty }
            | Instr::Div { dst, lhs, rhs, ty }
            | Instr::Rem { dst, lhs, rhs, ty } => {
                self.emit_binary(*dst, *lhs, *rhs, &ty.inner, instr)
            }
            Instr::PointerOffset {
                dst,
                base,
                elements,
                subtract,
                pointer_ty,
            } => self.emit_pointer_offset(*dst, *base, *elements, *subtract, &pointer_ty.inner),
            Instr::PointerDifference {
                dst,
                lhs,
                rhs,
                pointer_ty,
            } => self.emit_pointer_difference(*dst, *lhs, *rhs, &pointer_ty.inner),
            Instr::Neg { dst, src, ty } => {
                let (llvm_ty, src) = self.load(*src)?;
                let temp = self.temp();
                if ty.inner.is_float() {
                    self.line(format!("  {temp} = fneg {llvm_ty} {src}"));
                } else {
                    self.line(format!("  {temp} = sub {llvm_ty} 0, {src}"));
                }
                self.store(*dst, &llvm_ty, &temp);
                Ok(())
            }
            Instr::Not { dst, src } => {
                let source_id = *src;
                let (llvm_ty, src) = self.load(source_id)?;
                let ty = self
                    .types
                    .get(&source_id)
                    .ok_or_else(|| llvm_error(format!("value {source_id} has no inferred type")))?;
                let mask = if matches!(ty, Ty::Bool) { "1" } else { "-1" };
                let temp = self.temp();
                self.line(format!("  {temp} = xor {llvm_ty} {src}, {mask}"));
                self.store(*dst, &llvm_ty, &temp);
                Ok(())
            }
            Instr::BitNot { dst, src, ty } => {
                let llvm_ty = llvm_ty(&ty.inner)?;
                let (_, source) = self.load(*src)?;
                let value = self.temp();
                self.line(format!("  {value} = xor {llvm_ty} {source}, -1"));
                self.store(*dst, llvm_ty, &value);
                Ok(())
            }
            Instr::Bitwise {
                dst,
                op,
                lhs,
                rhs,
                ty,
            } => {
                let llvm_ty = llvm_ty(&ty.inner)?;
                let (_, lhs) = self.load(*lhs)?;
                let (_, rhs) = self.load(*rhs)?;
                let value = self.temp();
                let opcode = match op {
                    BitwiseOp::And => "and",
                    BitwiseOp::Or => "or",
                    BitwiseOp::Xor => "xor",
                    BitwiseOp::Shl => "shl",
                    BitwiseOp::Shr if ty.inner.is_signed_integer() => "ashr",
                    BitwiseOp::Shr => "lshr",
                };
                let rhs = if matches!(op, BitwiseOp::Shl | BitwiseOp::Shr) {
                    let width = ty.inner.integer_width().unwrap_or(64);
                    let masked = self.temp();
                    self.line(format!("  {masked} = and {llvm_ty} {rhs}, {}", width - 1));
                    masked
                } else {
                    rhs
                };
                self.line(format!("  {value} = {opcode} {llvm_ty} {lhs}, {rhs}"));
                self.store(*dst, llvm_ty, &value);
                Ok(())
            }
            Instr::Cast {
                dst,
                src,
                from_ty,
                to_ty,
            } => self.emit_cast(*dst, *src, &from_ty.inner, &to_ty.inner),
            Instr::LayoutOf { dst, ty, alignment } => {
                let (size, align) =
                    crate::nir::layout::type_layout(ty, self.struct_fields, self.pointer_size)
                        .ok_or_else(|| {
                            llvm_error(format!("layout is unavailable for type `{ty}`"))
                        })?;
                let value = if *alignment { align } else { size };
                self.store(*dst, "i64", &(value as i64).to_string());
                Ok(())
            }
            Instr::ICmp { dst, op, lhs, rhs } => self.emit_icmp(*dst, *op, *lhs, *rhs),
            Instr::FCmp { dst, op, lhs, rhs } => self.emit_fcmp(*dst, *op, *lhs, *rhs),
            Instr::ToString { dst, src, from_ty } => {
                let from_ty = if matches!(from_ty, Ty::Unknown) {
                    self.types.get(src).ok_or_else(|| {
                        llvm_error(format!("value {src} has no inferred type for ToString"))
                    })?
                } else {
                    from_ty
                };
                if matches!(from_ty, Ty::String) {
                    let (ty, value) = self.load(*src)?;
                    self.store(*dst, &ty, &value);
                    return Ok(());
                }
                let (_, value) = self.load(*src)?;
                let helper = match from_ty {
                    numeric if numeric.is_integer() => "noctivue_rt_str_from_int",
                    numeric if numeric.is_float() => "noctivue_rt_str_from_float",
                    Ty::Bool => "noctivue_rt_str_from_bool",
                    Ty::Char => "noctivue_rt_str_from_char",
                    other => return Err(llvm_error(format!("ToString does not support {other}"))),
                };
                let value = if from_ty.is_integer() {
                    self.extend_integer_to_i64(from_ty, &value)?
                } else if matches!(from_ty, Ty::Float32) {
                    let wide = self.temp();
                    self.line(format!("  {wide} = fpext float {value} to double"));
                    wide
                } else {
                    value
                };
                let helper_ty = if from_ty.is_float() {
                    "double"
                } else if matches!(from_ty, Ty::Bool) {
                    "i8"
                } else if matches!(from_ty, Ty::Char) {
                    "i32"
                } else {
                    "i64"
                };
                let temp = self.temp();
                self.line(format!(
                    "  {temp} = call i64 {}({helper_ty} {value})",
                    llvm_name(helper)
                ));
                self.store(*dst, "i64", &temp);
                Ok(())
            }
            Instr::Call {
                dst,
                func,
                args,
                ret_ty,
            } => self.emit_call(*dst, *func, args, &ret_ty.inner),
            Instr::CallIndirect {
                dst,
                func_ptr,
                args,
                ret_ty,
            } => self.emit_indirect_call(*dst, *func_ptr, args, &ret_ty.inner),
            Instr::StructNew {
                dst,
                fields,
                field_names,
                ty,
            } => self.emit_struct_new(*dst, fields, field_names, &ty.inner),
            Instr::EnumTag { dst, src } => self.emit_enum_tag(*dst, *src),
            Instr::EnumPayload {
                dst,
                src,
                index,
                ty,
            } => self.emit_enum_payload(*dst, *src, *index, &ty.inner),
            Instr::EnumNew {
                dst, tag, fields, ..
            } => self.emit_enum_new(*dst, *tag, fields),
            Instr::OptionNone { dst, ty } => self.emit_option_none(*dst, &ty.inner),
            Instr::OptionSome { dst, val, ty } => self.emit_fallible_new(*dst, *val, &ty.inner, 1),
            Instr::ResultOk { dst, val, ty } => self.emit_fallible_new(*dst, *val, &ty.inner, 0),
            Instr::ResultErr { dst, val, ty } => self.emit_fallible_new(*dst, *val, &ty.inner, 1),
            Instr::TryUnwrap { dst, src, ty } => self.emit_try_unwrap(*dst, *src, &ty.inner),
            Instr::FieldGet {
                dst,
                obj,
                field,
                ty,
            } => self.emit_field_get(*dst, *obj, field, &ty.inner),
            Instr::FieldSet {
                dst,
                obj,
                field,
                val,
            } => self.emit_field_set(*dst, *obj, field, *val),
            Instr::ListLen { dst, src } => self.emit_list_len(*dst, *src),
            Instr::ProcessArgs { dst } => {
                let value = self.temp();
                self.line(format!(
                    "  {value} = call i64 {}()",
                    llvm_name("noctivue_rt_args")
                ));
                self.store(*dst, "i64", &value);
                Ok(())
            }
            Instr::FsExists { dst, path } => {
                let (_, path) = self.load(*path)?;
                let value = self.temp();
                self.line(format!(
                    "  {value} = call i8 {}(i64 {path})",
                    llvm_name("noctivue_rt_fs_exists")
                ));
                self.store(*dst, "i8", &value);
                Ok(())
            }
            Instr::FsReadBytes { dst, path } => {
                let (_, path) = self.load(*path)?;
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {path})",
                    llvm_name("noctivue_rt_fs_read_bytes")
                ));
                self.store(*dst, "i64", &result);
                Ok(())
            }
            Instr::FsWriteBytes { dst, path, bytes } => {
                let (_, path) = self.load(*path)?;
                let (_, bytes) = self.load(*bytes)?;
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {path}, i64 {bytes})",
                    llvm_name("noctivue_rt_fs_write_bytes")
                ));
                self.store(*dst, "i64", &result);
                Ok(())
            }
            Instr::ListIndex {
                dst,
                src,
                index,
                ty,
            } => {
                let result_ty = if matches!(ty.inner, Ty::Unknown) {
                    self.types.get(dst).cloned().ok_or_else(|| {
                        llvm_error(format!("ListIndex result {dst} has no inferred type"))
                    })?
                } else {
                    ty.inner.clone()
                };
                self.emit_list_index(*dst, *src, *index, &result_ty)
            }
            Instr::ListAppend {
                dst,
                src,
                value,
                element_ty,
            } => self.emit_list_append(*dst, *src, *value, &element_ty.inner),
            Instr::Print { val, newline } => {
                let (_, value) = self.load(*val)?;
                let helper = if *newline {
                    "noctivue_rt_io_writeln"
                } else {
                    "noctivue_rt_print"
                };
                self.line(format!("  call void {}(i64 {value})", llvm_name(helper)));
                Ok(())
            }
            Instr::ProcessExit { code } => {
                let (_, code) = self.load(*code)?;
                self.line(format!(
                    "  call void {}(i64 {code})",
                    llvm_name("noctivue_rt_exit")
                ));
                Ok(())
            }
            Instr::Phi { .. } => Ok(()),
            _ => Err(llvm_error(format!(
                "instruction `{instr}` is not yet supported by the LLVM backend"
            ))),
        }
    }

    fn emit_const(
        &mut self,
        dst: ValueId,
        value: &ConstValue,
        ty: &Ty,
    ) -> Result<(), BackendError> {
        match value {
            ConstValue::Int(value) => {
                let llvm_ty = if ty.is_integer() { llvm_ty(ty)? } else { "i64" };
                self.store(dst, llvm_ty, &(*value as i64).to_string());
            }
            ConstValue::Float(value) => {
                if matches!(ty, Ty::Float32) {
                    let bits = (*value as f32).to_bits() as i32;
                    let narrowed = self.temp();
                    self.line(format!("  {narrowed} = bitcast i32 {bits} to float"));
                    self.store(dst, "float", &narrowed);
                } else {
                    self.store(dst, "double", &format!("0x{:016X}", value.to_bits()));
                }
            }
            ConstValue::Bool(value) => self.store(dst, "i8", if *value { "1" } else { "0" }),
            ConstValue::Char(value) => self.store(dst, "i32", &(*value as u32).to_string()),
            ConstValue::Null => self.store(dst, "ptr", "null"),
            ConstValue::Unit => self.store(dst, "i8", "0"),
            ConstValue::String(value) => {
                let global = format!("@noct_str_{}_{}", self.function.id.0, dst.0);
                let ptr = self.temp();
                self.line(format!(
                    "  {ptr} = getelementptr inbounds [{} x i8], ptr {global}, i64 0, i64 0",
                    value.len() + 1
                ));
                let address = self.temp();
                self.line(format!("  {address} = ptrtoint ptr {ptr} to i64"));
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {address}, i64 {})",
                    llvm_name("noctivue_rt_str_from_parts"),
                    value.len()
                ));
                self.store(dst, "i64", &result);
            }
        }
        Ok(())
    }

    fn emit_cast(
        &mut self,
        dst: ValueId,
        src: ValueId,
        from: &Ty,
        to: &Ty,
    ) -> Result<(), BackendError> {
        let source_type = llvm_ty(from)?;
        let target_type = llvm_ty(to)?;
        let (_, source) = self.load(src)?;
        let is_integer = |ty: &Ty| ty.is_integer() || matches!(ty, Ty::Char);
        let integer_width = |ty: &Ty| ty.integer_width().unwrap_or(32);
        let value = if from == to
            || (source_type == target_type
                && matches!((from, to), (Ty::Pointer(_, _), Ty::Pointer(_, _))))
        {
            source
        } else {
            let instruction = match (from, to) {
                (Ty::Pointer(_, _), Ty::Pointer(_, _)) => None,
                (Ty::Pointer(_, _), ty) if ty.is_integer() => {
                    Some(format!("ptrtoint ptr {source} to {target_type}"))
                }
                (ty, Ty::Pointer(_, _)) if ty.is_integer() => {
                    Some(format!("inttoptr {source_type} {source} to ptr"))
                }
                (from, to) if is_integer(from) && is_integer(to) => {
                    let from_width = integer_width(from);
                    let to_width = integer_width(to);
                    if from_width > to_width {
                        Some(format!("trunc {source_type} {source} to {target_type}"))
                    } else if from_width < to_width && from.is_signed_integer() {
                        Some(format!("sext {source_type} {source} to {target_type}"))
                    } else if from_width < to_width {
                        Some(format!("zext {source_type} {source} to {target_type}"))
                    } else {
                        None
                    }
                }
                (from, to) if from.is_float() && to.is_float() => {
                    if matches!(from, Ty::Float32) {
                        Some(format!("fpext {source_type} {source} to {target_type}"))
                    } else {
                        Some(format!("fptrunc {source_type} {source} to {target_type}"))
                    }
                }
                (from, to) if is_integer(from) && to.is_float() => Some(format!(
                    "{} {source_type} {source} to {target_type}",
                    if from.is_signed_integer() {
                        "sitofp"
                    } else {
                        "uitofp"
                    }
                )),
                (from, to) if from.is_float() && is_integer(to) => Some(format!(
                    "{} {source_type} {source} to {target_type}",
                    if to.is_signed_integer() {
                        "fptosi"
                    } else {
                        "fptoui"
                    }
                )),
                _ => {
                    return Err(llvm_error(format!(
                        "cast from `{from}` to `{to}` is not supported"
                    )))
                }
            };
            if let Some(instruction) = instruction {
                let result = self.temp();
                self.line(format!("  {result} = {instruction}"));
                result
            } else {
                source
            }
        };
        self.store(dst, target_type, &value);
        Ok(())
    }

    fn emit_binary(
        &mut self,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        ty: &Ty,
        instr: &Instr,
    ) -> Result<(), BackendError> {
        let (ir_ty, lhs) = self.load(lhs)?;
        let (_, rhs) = self.load(rhs)?;
        if matches!(ty, Ty::String) && matches!(instr, Instr::Add { .. }) {
            let result = self.temp();
            self.line(format!(
                "  {result} = call i64 {}(i64 {lhs}, i64 {rhs})",
                llvm_name("noctivue_rt_str_concat")
            ));
            self.store(dst, "i64", &result);
            return Ok(());
        }

        let is_float = ty.is_float();
        let opcode = match instr {
            Instr::Add { .. } => {
                if is_float {
                    "fadd"
                } else {
                    "add"
                }
            }
            Instr::Sub { .. } => {
                if is_float {
                    "fsub"
                } else {
                    "sub"
                }
            }
            Instr::Mul { .. } => {
                if is_float {
                    "fmul"
                } else {
                    "mul"
                }
            }
            Instr::Div { .. } => {
                if is_float {
                    "fdiv"
                } else {
                    let helper = if ty.is_unsigned_integer() {
                        "noctivue_rt_checked_udiv"
                    } else {
                        "noctivue_rt_checked_sdiv"
                    };
                    let lhs = self.extend_integer_to_i64(ty, &lhs)?;
                    let rhs = self.extend_integer_to_i64(ty, &rhs)?;
                    let result = self.temp();
                    self.line(format!(
                        "  {result} = call i64 {}(i64 {lhs}, i64 {rhs})",
                        llvm_name(helper)
                    ));
                    let result = self.truncate_integer_from_i64(ty, &result)?;
                    self.store(dst, llvm_ty(ty)?, &result);
                    return Ok(());
                }
            }
            Instr::Rem { .. } => {
                if ty.is_float() {
                    let (helper_ty, lhs, rhs) = if matches!(ty, Ty::Float32) {
                        let wide_lhs = self.temp();
                        let wide_rhs = self.temp();
                        self.line(format!("  {wide_lhs} = fpext float {lhs} to double"));
                        self.line(format!("  {wide_rhs} = fpext float {rhs} to double"));
                        ("double", wide_lhs, wide_rhs)
                    } else {
                        ("double", lhs, rhs)
                    };
                    let result = self.temp();
                    self.line(format!(
                        "  {result} = call double {}({helper_ty} {lhs}, {helper_ty} {rhs})",
                        llvm_name("noctivue_rt_frem")
                    ));
                    let result = if matches!(ty, Ty::Float32) {
                        let narrow = self.temp();
                        self.line(format!("  {narrow} = fptrunc double {result} to float"));
                        narrow
                    } else {
                        result
                    };
                    self.store(dst, llvm_ty(ty)?, &result);
                    return Ok(());
                }
                let helper = if ty.is_unsigned_integer() {
                    "noctivue_rt_checked_urem"
                } else {
                    "noctivue_rt_checked_srem"
                };
                let lhs = self.extend_integer_to_i64(ty, &lhs)?;
                let rhs = self.extend_integer_to_i64(ty, &rhs)?;
                let result = self.temp();
                self.line(format!(
                    "  {result} = call i64 {}(i64 {lhs}, i64 {rhs})",
                    llvm_name(helper)
                ));
                let result = self.truncate_integer_from_i64(ty, &result)?;
                self.store(dst, llvm_ty(ty)?, &result);
                return Ok(());
            }
            _ => return Err(llvm_error(format!("invalid binary instruction `{instr}`"))),
        };
        let result = self.temp();
        self.line(format!("  {result} = {opcode} {ir_ty} {lhs}, {rhs}"));
        self.store(dst, &ir_ty, &result);
        Ok(())
    }

    fn emit_pointer_offset(
        &mut self,
        dst: ValueId,
        base: ValueId,
        elements: ValueId,
        subtract: bool,
        pointer_ty: &Ty,
    ) -> Result<(), BackendError> {
        let Some(element_ty) = pointer_ty.pointee() else {
            return Err(llvm_error(format!(
                "pointer offset requires a pointer type, found `{pointer_ty}`"
            )));
        };
        let (_size, _) =
            crate::nir::layout::type_layout(element_ty, self.struct_fields, self.pointer_size)
                .filter(|(size, _)| *size > 0)
                .ok_or_else(|| {
                    llvm_error(format!(
                "pointer arithmetic requires a sized, non-zero-sized pointee, found `{element_ty}`"
            ))
                })?;
        let (_, base) = self.load(base)?;
        let index_ty = self
            .types
            .get(&elements)
            .cloned()
            .ok_or_else(|| llvm_error(format!("pointer index {elements} has no type")))?;
        let (_, index) = self.load(elements)?;
        if !index_ty.is_integer() {
            return Err(llvm_error(format!(
                "pointer offset index must be an integer, found `{index_ty}`"
            )));
        }
        let mut index = self.extend_integer_to_i64(&index_ty, &index)?;
        if subtract {
            let negated = self.temp();
            self.line(format!("  {negated} = sub i64 0, {index}"));
            index = negated;
        }
        let element_llvm_ty = llvm_ty(element_ty)?;
        let result = self.temp();
        self.line(format!(
            "  {result} = getelementptr {element_llvm_ty}, ptr {base}, i64 {index}"
        ));
        self.store(dst, "ptr", &result);
        Ok(())
    }

    fn emit_pointer_difference(
        &mut self,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        pointer_ty: &Ty,
    ) -> Result<(), BackendError> {
        let Some(element_ty) = pointer_ty.pointee() else {
            return Err(llvm_error(format!(
                "pointer difference requires a pointer type, found `{pointer_ty}`"
            )));
        };
        let (size, _) =
            crate::nir::layout::type_layout(element_ty, self.struct_fields, self.pointer_size)
                .filter(|(size, _)| *size > 0)
                .ok_or_else(|| {
                    llvm_error(format!(
                "pointer difference requires a sized, non-zero-sized pointee, found `{element_ty}`"
            ))
                })?;
        let (_, lhs) = self.load(lhs)?;
        let (_, rhs) = self.load(rhs)?;
        let lhs_int = self.temp();
        let rhs_int = self.temp();
        self.line(format!("  {lhs_int} = ptrtoint ptr {lhs} to i64"));
        self.line(format!("  {rhs_int} = ptrtoint ptr {rhs} to i64"));
        let byte_difference = self.temp();
        self.line(format!(
            "  {byte_difference} = sub i64 {lhs_int}, {rhs_int}"
        ));
        let element_difference = self.temp();
        self.line(format!(
            "  {element_difference} = sdiv i64 {byte_difference}, {size}"
        ));
        self.store(dst, "i64", &element_difference);
        Ok(())
    }

    fn emit_icmp(
        &mut self,
        dst: ValueId,
        op: CmpOp,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<(), BackendError> {
        let source_ty = self
            .types
            .get(&lhs)
            .ok_or_else(|| llvm_error(format!("unknown type for {lhs}")))?;
        let (llvm_ty, lhs_value) = self.load(lhs)?;
        let (_, rhs_value) = self.load(rhs)?;
        let predicate = match (source_ty.is_unsigned_integer(), op) {
            (_, CmpOp::Eq) => "eq",
            (_, CmpOp::Ne) => "ne",
            (true, CmpOp::Lt) => "ult",
            (true, CmpOp::Le) => "ule",
            (true, CmpOp::Gt) => "ugt",
            (true, CmpOp::Ge) => "uge",
            (false, CmpOp::Lt) => "slt",
            (false, CmpOp::Le) => "sle",
            (false, CmpOp::Gt) => "sgt",
            (false, CmpOp::Ge) => "sge",
        };
        let result = self.temp();
        self.line(format!(
            "  {result} = icmp {predicate} {llvm_ty} {lhs_value}, {rhs_value}"
        ));
        let narrowed = self.temp();
        self.line(format!("  {narrowed} = zext i1 {result} to i8"));
        self.store(dst, "i8", &narrowed);
        Ok(())
    }

    fn emit_fcmp(
        &mut self,
        dst: ValueId,
        op: CmpOp,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<(), BackendError> {
        let (_, lhs_value) = self.load(lhs)?;
        let (_, rhs_value) = self.load(rhs)?;
        let predicate = match op {
            CmpOp::Eq => "oeq",
            CmpOp::Ne => "une",
            CmpOp::Lt => "olt",
            CmpOp::Le => "ole",
            CmpOp::Gt => "ogt",
            CmpOp::Ge => "oge",
        };
        let result = self.temp();
        self.line(format!(
            "  {result} = fcmp {predicate} double {lhs_value}, {rhs_value}"
        ));
        let narrowed = self.temp();
        self.line(format!("  {narrowed} = zext i1 {result} to i8"));
        self.store(dst, "i8", &narrowed);
        Ok(())
    }

    fn emit_call(
        &mut self,
        dst: ValueId,
        func: FuncId,
        args: &[ValueId],
        ret_ty: &Ty,
    ) -> Result<(), BackendError> {
        let target = self
            .function_names
            .get(&func)
            .ok_or_else(|| llvm_error(format!("call references unknown function {func}")))?;
        let mut args_ir = Vec::with_capacity(args.len());
        for arg in args {
            let (ty, value) = self.load(*arg)?;
            args_ir.push(format!("{ty} {value}"));
        }
        if matches!(ret_ty, Ty::Unit) {
            self.line(format!("  call void {target}({})", args_ir.join(", ")));
            self.store(dst, "i8", "0");
        } else {
            let ty = llvm_ty(ret_ty)?;
            let result = self.temp();
            self.line(format!(
                "  {result} = call {ty} {target}({})",
                args_ir.join(", ")
            ));
            self.store(dst, &ty, &result);
        }
        Ok(())
    }

    fn emit_indirect_call(
        &mut self,
        dst: ValueId,
        func_ptr: ValueId,
        args: &[ValueId],
        ret_ty: &Ty,
    ) -> Result<(), BackendError> {
        let (_, target) = self.load(func_ptr)?;
        let mut args_ir = Vec::with_capacity(args.len());
        for arg in args {
            let (ty, value) = self.load(*arg)?;
            args_ir.push(format!("{ty} {value}"));
        }
        if matches!(ret_ty, Ty::Unit) {
            self.line(format!("  call void {target}({})", args_ir.join(", ")));
            self.store(dst, "i8", "0");
        } else {
            let ty = llvm_ty(ret_ty)?;
            let result = self.temp();
            self.line(format!(
                "  {result} = call {ty} {target}({})",
                args_ir.join(", ")
            ));
            self.store(dst, &ty, &result);
        }
        Ok(())
    }

    fn emit_struct_new(
        &mut self,
        dst: ValueId,
        values: &[ValueId],
        field_names: &[String],
        ty: &Ty,
    ) -> Result<(), BackendError> {
        match ty {
            Ty::Named(name, _) => {
                let layout = self
                    .struct_fields
                    .get(name)
                    .cloned()
                    .ok_or_else(|| llvm_error(format!("missing layout for struct `{name}`")))?;
                if values.len() != field_names.len() || values.len() != layout.len() {
                    return Err(llvm_error(format!(
                        "struct `{name}` construction has {} values and {} field names, expected {}",
                        values.len(),
                        field_names.len(),
                        layout.len()
                    )));
                }
                let names: HashSet<_> = field_names.iter().map(String::as_str).collect();
                if names.len() != layout.len()
                    || layout
                        .iter()
                        .any(|(name, _)| !names.contains(name.as_str()))
                {
                    return Err(llvm_error(format!(
                        "struct `{name}` construction does not initialize each field exactly once"
                    )));
                }
                let object = if self.repr_c_structs.contains(name) {
                    let size = self.repr_c_struct_size(name);
                    self.allocate_dynamic(&size)
                } else {
                    let size = llvm_struct_size(&layout, self.pointer_size).unwrap_or(1);
                    self.allocate(size)
                };
                let object_pointer = self.pointer(&object);
                for (value, field_name) in values.iter().zip(field_names) {
                    let field_ty = layout
                        .iter()
                        .find(|(name, _)| name == field_name)
                        .map(|(_, ty)| ty)
                        .ok_or_else(|| {
                            llvm_error(format!("struct `{name}` has no field `{field_name}`"))
                        })?;
                    let (value_ty, value) = self.load(*value)?;
                    let expected_ty = llvm_ty(&field_ty)?;
                    if value_ty != expected_ty {
                        return Err(llvm_error(format!(
                            "field `{field_name}` of `{name}` expects {expected_ty}, got {value_ty}"
                        )));
                    }
                    let address =
                        self.struct_field_address(name, &layout, field_name, &object_pointer)?;
                    self.line(format!("  store {value_ty} {value}, ptr {address}"));
                }
                self.store(dst, "i64", &object);
            }
            Ty::List(element_ty) => {
                if !field_names.is_empty()
                    || values
                        .iter()
                        .any(|value| self.types.get(value) != Some(element_ty.as_ref()))
                {
                    return Err(llvm_error(
                        "invalid list construction shape or element type",
                    ));
                }
                self.emit_indexed_aggregate(dst, values)?;
            }
            Ty::Tuple(element_tys) => {
                if !field_names.is_empty()
                    || values.len() != element_tys.len()
                    || values
                        .iter()
                        .zip(element_tys)
                        .any(|(value, element_ty)| self.types.get(value) != Some(element_ty))
                {
                    return Err(llvm_error(
                        "invalid tuple construction shape or element type",
                    ));
                }
                self.emit_indexed_aggregate(dst, values)?;
            }
            _ => {
                return Err(llvm_error(format!(
                    "StructNew does not support aggregate type `{ty}`"
                )))
            }
        }
        Ok(())
    }

    fn emit_indexed_aggregate(
        &mut self,
        dst: ValueId,
        values: &[ValueId],
    ) -> Result<(), BackendError> {
        let size = ((values.len() + 1) * 8) as u64;
        let object = self.allocate(size);
        let pointer = self.pointer(&object);
        self.store_at(&pointer, 0, "i64", &values.len().to_string());
        for (index, value_id) in values.iter().enumerate() {
            let value_ty = self
                .types
                .get(value_id)
                .ok_or_else(|| llvm_error(format!("value {value_id} has no inferred type")))?;
            let (_, value) = self.load(*value_id)?;
            let packed = self.encode_i64(value_ty, &value)?;
            self.store_at(&pointer, ((index + 1) * 8) as u64, "i64", &packed);
        }
        self.store(dst, "i64", &object);
        Ok(())
    }

    fn emit_enum_tag(&mut self, dst: ValueId, source_id: ValueId) -> Result<(), BackendError> {
        let (_, source) = self.load(source_id)?;
        let pointer = self.pointer(&source);
        let address = self.offset_pointer(&pointer, 0);
        let tag = self.temp();
        self.line(format!("  {tag} = load i64, ptr {address}"));
        self.store(dst, "i64", &tag);
        Ok(())
    }

    fn emit_enum_payload(
        &mut self,
        dst: ValueId,
        source_id: ValueId,
        index: u32,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let (_, source) = self.load(source_id)?;
        let pointer = self.pointer(&source);
        let address = self.offset_pointer(&pointer, 8 + 8 * u64::from(index));
        let packed = self.temp();
        self.line(format!("  {packed} = load i64, ptr {address}"));
        let value = self.decode_i64(result_ty, &packed)?;
        self.store(dst, llvm_ty(result_ty)?, &value);
        Ok(())
    }

    fn emit_enum_new(
        &mut self,
        dst: ValueId,
        tag_id: ValueId,
        fields: &[ValueId],
    ) -> Result<(), BackendError> {
        let size = (fields.len() as u64 + 1) * 8;
        let object = self.allocate(size);
        let pointer = self.pointer(&object);
        let (_, tag) = self.load(tag_id)?;
        self.store_at(&pointer, 0, "i64", &tag);
        for (index, field) in fields.iter().enumerate() {
            let ty = self
                .types
                .get(field)
                .ok_or_else(|| llvm_error(format!("value {field} has no inferred type")))?;
            let (_, value) = self.load(*field)?;
            let packed = self.encode_i64(ty, &value)?;
            self.store_at(&pointer, (index as u64 + 1) * 8, "i64", &packed);
        }
        self.store(dst, "i64", &object);
        Ok(())
    }

    fn emit_option_none(&mut self, dst: ValueId, ty: &Ty) -> Result<(), BackendError> {
        if !matches!(ty, Ty::Option(_)) {
            return Err(llvm_error(format!(
                "OptionNone requires Option type, got `{ty}`"
            )));
        }
        let object = self.allocate(16);
        self.store(dst, "i64", &object);
        Ok(())
    }

    fn emit_fallible_new(
        &mut self,
        dst: ValueId,
        value_id: ValueId,
        ty: &Ty,
        tag: i64,
    ) -> Result<(), BackendError> {
        let value_ty = match (ty, tag) {
            (Ty::Option(inner), 1) => inner.as_ref(),
            (Ty::Result(ok, _), 0) => ok.as_ref(),
            (Ty::Result(_, err), 1) => err.as_ref(),
            _ => {
                return Err(llvm_error(format!(
                    "invalid fallible value constructor for `{ty}`"
                )))
            }
        };
        let actual_ty = self.types.get(&value_id).ok_or_else(|| {
            llvm_error(format!(
                "fallible constructor payload {value_id} has no inferred type"
            ))
        })?;
        let payload_ty = merge_phi_types(actual_ty, value_ty).ok_or_else(|| {
            llvm_error(format!(
                "fallible constructor payload `{actual_ty}` is incompatible with expected `{value_ty}` for `{ty}`"
            ))
        })?;
        let (_, value) = self.load(value_id)?;
        let packed = self.encode_i64(&payload_ty, &value)?;
        let object = self.allocate(16);
        let pointer = self.pointer(&object);
        self.store_at(&pointer, 0, "i64", &tag.to_string());
        self.store_at(&pointer, 8, "i64", &packed);
        self.store(dst, "i64", &object);
        Ok(())
    }

    fn emit_try_unwrap(
        &mut self,
        dst: ValueId,
        source_id: ValueId,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let source_ty = self
            .types
            .get(&source_id)
            .ok_or_else(|| llvm_error(format!("value {source_id} has no inferred type")))?;
        let (payload_ty, expected_tag) = match source_ty {
            Ty::Option(inner) => (inner.as_ref(), 1),
            Ty::Result(ok, _) => (ok.as_ref(), 0),
            _ => {
                return Err(llvm_error(format!(
                    "TryUnwrap requires Option or Result, got `{source_ty}`"
                )))
            }
        };
        let result_ty = if matches!(result_ty, Ty::Unknown) {
            self.types.get(&dst).ok_or_else(|| {
                llvm_error(format!("TryUnwrap destination {dst} has no inferred type"))
            })?
        } else {
            result_ty
        };
        if !matches!(payload_ty, Ty::Unknown) && payload_ty != result_ty {
            return Err(llvm_error(format!(
                "TryUnwrap result type `{result_ty}` does not match `{source_ty}`"
            )));
        }
        let (_, source) = self.load(source_id)?;
        let pointer = self.pointer(&source);
        let tag_address = self.offset_pointer(&pointer, 0);
        let tag = self.temp();
        self.line(format!("  {tag} = load i64, ptr {tag_address}"));
        let valid = self.temp();
        self.line(format!("  {valid} = icmp eq i64 {tag}, {expected_tag}"));
        let branch = self.next_temp;
        self.next_temp += 1;
        self.line(format!(
            "  br i1 {valid}, label %unwrap_ok_{branch}, label %unwrap_trap_{branch}"
        ));
        self.line(format!("unwrap_trap_{branch}:"));
        self.line("  call void @llvm.trap()");
        self.line("  unreachable");
        self.line(format!("unwrap_ok_{branch}:"));
        let payload_address = self.offset_pointer(&pointer, 8);
        let packed = self.temp();
        self.line(format!("  {packed} = load i64, ptr {payload_address}"));
        let value = self.decode_i64(result_ty, &packed)?;
        self.store(dst, llvm_ty(result_ty)?, &value);
        Ok(())
    }

    fn emit_field_get(
        &mut self,
        dst: ValueId,
        object_id: ValueId,
        field: &str,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let object_ty = self
            .types
            .get(&object_id)
            .ok_or_else(|| llvm_error(format!("value {object_id} has no inferred type")))?;
        let (_, object) = self.load(object_id)?;
        let field_object_ty = match object_ty {
            Ty::Reference(inner, _) => {
                let value_ty = llvm_ty(inner)?;
                let address = self.temp();
                self.line(format!("  {address} = load {value_ty}, ptr {object}"));
                let pointer = if value_ty == "ptr" {
                    address
                } else {
                    self.pointer(&address)
                };
                (inner.as_ref(), pointer)
            }
            Ty::Pointer(inner, _) => (inner.as_ref(), object),
            other => (other, self.pointer(&object)),
        };
        let (field_object_ty, pointer) = field_object_ty;
        match field_object_ty {
            Ty::Named(name, _) => {
                let layout = self
                    .struct_fields
                    .get(name)
                    .cloned()
                    .ok_or_else(|| llvm_error(format!("missing layout for struct `{name}`")))?;
                let field_ty = layout
                    .iter()
                    .find(|(field_name, _)| field_name == field)
                    .map(|(_, ty)| ty.clone())
                    .ok_or_else(|| llvm_error(format!("struct `{name}` has no field `{field}`")))?;
                if &field_ty != result_ty {
                    return Err(llvm_error(format!(
                        "field `{field}` of `{name}` has type `{field_ty}`, not `{result_ty}`"
                    )));
                }
                let address = self.struct_field_address(name, &layout, field, &pointer)?;
                let llvm_ty = llvm_ty(result_ty)?;
                let value = self.temp();
                self.line(format!("  {value} = load {llvm_ty}, ptr {address}"));
                self.store(dst, llvm_ty, &value);
            }
            Ty::Tuple(element_tys) => {
                let index = field
                    .parse::<usize>()
                    .ok()
                    .filter(|i| *i < element_tys.len());
                let Some(index) = index else {
                    return Err(llvm_error(format!("tuple has no field `{field}`")));
                };
                if &element_tys[index] != result_ty {
                    return Err(llvm_error(format!(
                        "tuple field `{field}` has type `{}`, not `{result_ty}`",
                        element_tys[index]
                    )));
                }
                let address = self.offset_pointer(&pointer, ((index + 1) * 8) as u64);
                let packed = self.temp();
                self.line(format!("  {packed} = load i64, ptr {address}"));
                let value = self.decode_i64(result_ty, &packed)?;
                let llvm_ty = llvm_ty(result_ty)?;
                self.store(dst, llvm_ty, &value);
            }
            _ => {
                return Err(llvm_error(format!(
                    "FieldGet does not support `{object_ty}`"
                )))
            }
        }
        Ok(())
    }

    fn emit_list_len(&mut self, dst: ValueId, source_id: ValueId) -> Result<(), BackendError> {
        let source_ty = self
            .types
            .get(&source_id)
            .ok_or_else(|| llvm_error(format!("value {source_id} has no inferred type")))?;
        let (_, source) = self.load(source_id)?;
        let len = match source_ty {
            Ty::Tuple(items) => items.len().to_string(),
            Ty::List(_) => {
                let pointer = self.pointer(&source);
                let address = self.offset_pointer(&pointer, 0);
                let len = self.temp();
                self.line(format!("  {len} = load i64, ptr {address}"));
                len
            }
            Ty::String => {
                let pointer = self.pointer(&source);
                let address = self.offset_pointer(&pointer, 8);
                let len = self.temp();
                self.line(format!("  {len} = load i64, ptr {address}"));
                len
            }
            _ => {
                return Err(llvm_error(format!(
                    "ListLen does not support `{source_ty}`"
                )))
            }
        };
        self.store(dst, "i64", &len);
        Ok(())
    }

    fn emit_list_index(
        &mut self,
        dst: ValueId,
        source_id: ValueId,
        index_id: ValueId,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let source_ty = self
            .types
            .get(&source_id)
            .ok_or_else(|| llvm_error(format!("value {source_id} has no inferred type")))?;
        if matches!(source_ty, Ty::String) {
            if result_ty != &Ty::Char {
                return Err(llvm_error(format!(
                    "string index result must be `Char`, not `{result_ty}`"
                )));
            }
            let (_, source) = self.load(source_id)?;
            let (_, index) = self.load(index_id)?;
            let result = self.temp();
            self.line(format!(
                "  {result} = call i32 {}(i64 {source}, i64 {index})",
                llvm_name("noctivue_rt_string_char_at")
            ));
            self.store(dst, "i32", &result);
            return Ok(());
        }
        let element_ty = match source_ty {
            Ty::List(element_ty) => element_ty.as_ref(),
            Ty::Tuple(items) => {
                if items.is_empty() || items.iter().any(|item| item != result_ty) {
                    return Err(llvm_error("tuple index result type is not uniform"));
                }
                result_ty
            }
            _ => {
                return Err(llvm_error(format!(
                    "ListIndex does not support `{source_ty}`"
                )))
            }
        };
        if element_ty != result_ty {
            return Err(llvm_error(format!(
                "indexed value has type `{element_ty}`, not `{result_ty}`"
            )));
        }
        let (_, source) = self.load(source_id)?;
        let (_, index) = self.load(index_id)?;
        let result = self.temp();
        self.line(format!(
            "  {result} = call i64 {}(i64 {source}, i64 {index})",
            llvm_name("noctivue_rt_list_get")
        ));
        let value = self.decode_i64(result_ty, &result)?;
        self.store(dst, llvm_ty(result_ty)?, &value);
        Ok(())
    }

    fn emit_list_append(
        &mut self,
        dst: ValueId,
        source_id: ValueId,
        value_id: ValueId,
        element_ty: &Ty,
    ) -> Result<(), BackendError> {
        let source_ty = self
            .types
            .get(&source_id)
            .ok_or_else(|| llvm_error(format!("value {source_id} has no inferred type")))?;
        match source_ty {
            Ty::List(source_element)
                if matches!(source_element.as_ref(), Ty::Unknown)
                    || source_element.as_ref() == element_ty => {}
            Ty::List(_) => {
                return Err(llvm_error(
                    "ListAppend element type does not match its source list",
                ))
            }
            other => return Err(llvm_error(format!("ListAppend does not support `{other}`"))),
        }
        if self.types.get(&value_id) != Some(element_ty) {
            return Err(llvm_error(
                "ListAppend value type does not match its element type",
            ));
        }
        let (_, source) = self.load(source_id)?;
        let (_, value) = self.load(value_id)?;
        let packed = self.encode_i64(element_ty, &value)?;
        let result = self.temp();
        self.line(format!(
            "  {result} = call i64 {}(i64 {source}, i64 {packed})",
            llvm_name("noctivue_rt_list_append")
        ));
        self.store(dst, "i64", &result);
        Ok(())
    }

    fn extend_integer_to_i64(&mut self, ty: &Ty, value: &str) -> Result<String, BackendError> {
        let width = ty
            .integer_width()
            .ok_or_else(|| llvm_error(format!("`{ty}` is not an integer type")))?;
        if width == 64 {
            return Ok(value.to_string());
        }
        let extended = self.temp();
        let operation = if ty.is_signed_integer() {
            "sext"
        } else {
            "zext"
        };
        self.line(format!(
            "  {extended} = {operation} i{width} {value} to i64"
        ));
        Ok(extended)
    }

    fn truncate_integer_from_i64(&mut self, ty: &Ty, value: &str) -> Result<String, BackendError> {
        let width = ty
            .integer_width()
            .ok_or_else(|| llvm_error(format!("`{ty}` is not an integer type")))?;
        if width == 64 {
            return Ok(value.to_string());
        }
        let narrowed = self.temp();
        self.line(format!("  {narrowed} = trunc i64 {value} to i{width}"));
        Ok(narrowed)
    }

    fn encode_i64(&mut self, ty: &Ty, value: &str) -> Result<String, BackendError> {
        match ty {
            Ty::Float => {
                let encoded = self.temp();
                self.line(format!("  {encoded} = bitcast double {value} to i64"));
                Ok(encoded)
            }
            Ty::Float32 => {
                let wide = self.temp();
                self.line(format!("  {wide} = fpext float {value} to double"));
                let encoded = self.temp();
                self.line(format!("  {encoded} = bitcast double {wide} to i64"));
                Ok(encoded)
            }
            Ty::Bool | Ty::Unit => {
                let encoded = self.temp();
                self.line(format!("  {encoded} = zext i8 {value} to i64"));
                Ok(encoded)
            }
            Ty::Char => {
                let encoded = self.temp();
                self.line(format!("  {encoded} = zext i32 {value} to i64"));
                Ok(encoded)
            }
            Ty::Int8 | Ty::UInt8 | Ty::Int16 | Ty::UInt16 | Ty::Int32 | Ty::UInt32 => {
                self.extend_integer_to_i64(ty, value)
            }
            Ty::Pointer(_, _) | Ty::Reference(_, _) | Ty::Fn(_, _) => {
                let encoded = self.temp();
                self.line(format!("  {encoded} = ptrtoint ptr {value} to i64"));
                Ok(encoded)
            }
            Ty::Named(name, args)
                if (name == "Ptr" && args.len() == 1)
                    || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
            {
                let encoded = self.temp();
                self.line(format!("  {encoded} = ptrtoint ptr {value} to i64"));
                Ok(encoded)
            }
            Ty::Int
            | Ty::UInt
            | Ty::String
            | Ty::Named(_, _)
            | Ty::List(_)
            | Ty::FixedArray(_, _)
            | Ty::Tuple(_)
            | Ty::Option(_)
            | Ty::Result(_, _) => Ok(value.to_string()),
            _ => Err(llvm_error(format!(
                "cannot pack aggregate element of type `{ty}`"
            ))),
        }
    }

    fn decode_i64(&mut self, ty: &Ty, packed: &str) -> Result<String, BackendError> {
        match ty {
            Ty::Float => {
                let value = self.temp();
                self.line(format!("  {value} = bitcast i64 {packed} to double"));
                Ok(value)
            }
            Ty::Float32 => {
                let wide = self.temp();
                self.line(format!("  {wide} = bitcast i64 {packed} to double"));
                let value = self.temp();
                self.line(format!("  {value} = fptrunc double {wide} to float"));
                Ok(value)
            }
            Ty::Bool | Ty::Unit => {
                let value = self.temp();
                self.line(format!("  {value} = trunc i64 {packed} to i8"));
                Ok(value)
            }
            Ty::Char => {
                let value = self.temp();
                self.line(format!("  {value} = trunc i64 {packed} to i32"));
                Ok(value)
            }
            Ty::Int8 | Ty::UInt8 | Ty::Int16 | Ty::UInt16 | Ty::Int32 | Ty::UInt32 => {
                self.truncate_integer_from_i64(ty, packed)
            }
            Ty::Pointer(_, _) | Ty::Reference(_, _) | Ty::Fn(_, _) => {
                let value = self.temp();
                self.line(format!("  {value} = inttoptr i64 {packed} to ptr"));
                Ok(value)
            }
            Ty::Named(name, args)
                if (name == "Ptr" && args.len() == 1)
                    || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
            {
                let value = self.temp();
                self.line(format!("  {value} = inttoptr i64 {packed} to ptr"));
                Ok(value)
            }
            Ty::Int
            | Ty::UInt
            | Ty::String
            | Ty::Named(_, _)
            | Ty::List(_)
            | Ty::Tuple(_)
            | Ty::Option(_)
            | Ty::Result(_, _) => Ok(packed.to_string()),
            _ => Err(llvm_error(format!(
                "cannot unpack aggregate element of type `{ty}`"
            ))),
        }
    }

    fn emit_field_set(
        &mut self,
        dst: ValueId,
        object_id: ValueId,
        field: &str,
        replacement_id: ValueId,
    ) -> Result<(), BackendError> {
        let object_ty = self
            .types
            .get(&object_id)
            .ok_or_else(|| llvm_error(format!("value {object_id} has no inferred type")))?;
        let Ty::Named(name, _) = object_ty else {
            return Err(llvm_error(format!(
                "FieldSet requires a named struct, got `{object_ty}`"
            )));
        };
        let layout = self
            .struct_fields
            .get(name)
            .cloned()
            .ok_or_else(|| llvm_error(format!("missing layout for struct `{name}`")))?;
        if llvm_struct_field(&layout, field, self.pointer_size).is_none() {
            return Err(llvm_error(format!(
                "struct `{name}` has no field `{field}`"
            )));
        }
        let (_, old_object) = self.load(object_id)?;
        let old_pointer = self.pointer(&old_object);
        let new_object = if self.repr_c_structs.contains(name) {
            let size = self.repr_c_struct_size(name);
            self.allocate_dynamic(&size)
        } else {
            let size = llvm_struct_size(&layout, self.pointer_size).unwrap_or(1);
            self.allocate(size)
        };
        let new_pointer = self.pointer(&new_object);
        for (field_name, field_ty) in &layout {
            let llvm_ty = llvm_ty(field_ty)?;
            let address = self.struct_field_address(name, &layout, field_name, &old_pointer)?;
            let value = if field_name == field {
                let (replacement_ty, replacement) = self.load(replacement_id)?;
                if replacement_ty != llvm_ty {
                    return Err(llvm_error(format!(
                        "field `{field}` of `{name}` expects {llvm_ty}, got {replacement_ty}"
                    )));
                }
                replacement
            } else {
                let value = self.temp();
                self.line(format!("  {value} = load {llvm_ty}, ptr {address}"));
                value
            };
            let new_address = self.struct_field_address(name, &layout, field_name, &new_pointer)?;
            self.line(format!("  store {llvm_ty} {value}, ptr {new_address}"));
        }
        self.store(dst, "i64", &new_object);
        Ok(())
    }

    fn allocate(&mut self, size: u64) -> String {
        self.allocate_dynamic(&size.to_string())
    }

    fn allocate_dynamic(&mut self, size: &str) -> String {
        let result = self.temp();
        self.line(format!(
            "  {result} = call i64 {}(i64 {size})",
            llvm_name("noctivue_rt_alloc")
        ));
        result
    }

    fn repr_c_struct_size(&mut self, name: &str) -> String {
        let end = self.temp();
        self.line(format!(
            "  {end} = getelementptr {}, ptr null, i32 1",
            llvm_repr_c_type_name(name)
        ));
        let size = self.temp();
        self.line(format!("  {size} = ptrtoint ptr {end} to i64"));
        size
    }

    fn struct_field_address(
        &mut self,
        name: &str,
        layout: &[(String, Ty)],
        field: &str,
        object_pointer: &str,
    ) -> Result<String, BackendError> {
        if self.repr_c_structs.contains(name) {
            let index = layout
                .iter()
                .position(|(field_name, _)| field_name == field)
                .ok_or_else(|| llvm_error(format!("struct `{name}` has no field `{field}`")))?;
            let address = self.temp();
            self.line(format!(
                "  {address} = getelementptr inbounds {}, ptr {object_pointer}, i32 0, i32 {index}",
                llvm_repr_c_type_name(name)
            ));
            return Ok(address);
        }

        let (offset, _, _) = llvm_struct_field(layout, field, self.pointer_size)
            .ok_or_else(|| llvm_error(format!("struct `{name}` has no field `{field}`")))?;
        Ok(self.offset_pointer(object_pointer, offset))
    }

    fn pointer(&mut self, integer_pointer: &str) -> String {
        let pointer = self.temp();
        self.line(format!(
            "  {pointer} = inttoptr i64 {integer_pointer} to ptr"
        ));
        pointer
    }

    fn offset_pointer(&mut self, pointer: &str, offset: u64) -> String {
        let address = self.temp();
        self.line(format!(
            "  {address} = getelementptr inbounds i8, ptr {pointer}, i64 {offset}"
        ));
        address
    }

    fn store_at(&mut self, pointer: &str, offset: u64, ty: &str, value: &str) {
        let address = self.offset_pointer(pointer, offset);
        self.line(format!("  store {ty} {value}, ptr {address}"));
    }

    fn emit_return(&mut self, val: Option<ValueId>) -> Result<(), BackendError> {
        if self.is_entry {
            if let Some(value) = val {
                let returns_int = self.types.get(&value) == Some(&Ty::Int);
                let (_, value) = self.load(value)?;
                if returns_int {
                    self.line(format!("  ret i64 {value}"));
                } else {
                    self.line("  ret i64 0");
                }
            } else {
                self.line("  ret i64 0");
            }
        } else if matches!(self.function.sig.ret.inner, Ty::Unit) {
            if let Some(value) = val {
                self.load(value)?;
            }
            self.line("  ret void");
        } else if let Some(value) = val {
            let (ty, value) = self.load(value)?;
            self.line(format!("  ret {ty} {value}"));
        } else {
            return Err(llvm_error(format!(
                "non-Unit function `{}` has a valueless return",
                self.function.name
            )));
        }
        Ok(())
    }

    fn emit_terminator(&mut self, block: BlockId, instr: &Instr) -> Result<(), BackendError> {
        match instr {
            Instr::Branch { target } => {
                self.line(format!("  br label %{}", self.edge_target(block, *target)));
            }
            Instr::CondBranch {
                cond,
                then_block,
                else_block,
            } => {
                let (condition_ty, value) = self.load(*cond)?;
                let condition = self.temp();
                match self.types.get(cond) {
                    Some(Ty::Bool) => {
                        self.line(format!("  {condition} = icmp ne i8 {value}, 0"));
                    }
                    Some(ty) if ty.is_integer() => {
                        self.line(format!("  {condition} = icmp ne {condition_ty} {value}, 0"));
                    }
                    Some(Ty::Option(_)) => {
                        let pointer = self.pointer(&value);
                        let address = self.offset_pointer(&pointer, 0);
                        let tag = self.temp();
                        self.line(format!("  {tag} = load i64, ptr {address}"));
                        self.line(format!("  {condition} = icmp ne i64 {tag}, 0"));
                    }
                    Some(Ty::Result(_, _)) => {
                        let pointer = self.pointer(&value);
                        let address = self.offset_pointer(&pointer, 0);
                        let tag = self.temp();
                        self.line(format!("  {tag} = load i64, ptr {address}"));
                        self.line(format!("  {condition} = icmp eq i64 {tag}, 0"));
                    }
                    Some(ty) => {
                        return Err(llvm_error(format!(
                            "CondBranch does not support condition type `{ty}`"
                        )))
                    }
                    None => {
                        return Err(llvm_error(format!(
                            "CondBranch value {cond} has no inferred type"
                        )))
                    }
                }
                self.line(format!(
                    "  br i1 {condition}, label %{}, label %{}",
                    self.edge_target(block, *then_block),
                    self.edge_target(block, *else_block)
                ));
            }
            Instr::Switch {
                val,
                cases,
                default,
            } => {
                let (ty, value) = self.load(*val)?;
                let mut arms = String::new();
                for (tag, target) in cases {
                    write!(
                        arms,
                        " i{bits} {tag}, label %{}",
                        self.edge_target(block, *target),
                        bits = llvm_int_bits(&ty)?
                    )
                    .unwrap();
                }
                self.line(format!(
                    "  switch {ty} {value}, label %{} [{arms} ]",
                    self.edge_target(block, *default)
                ));
            }
            Instr::Return { val } => self.emit_return(*val)?,
            Instr::EarlyReturn { val } => self.emit_return(Some(*val))?,
            Instr::Unreachable => self.line("  unreachable"),
            _ => {
                return Err(llvm_error(format!(
                    "invalid terminator `{instr}` in block {}",
                    block
                )));
            }
        }
        Ok(())
    }

    fn emit_phi_edges(&mut self) -> Result<(), BackendError> {
        for predecessor in &self.function.blocks {
            let Some(term) = predecessor.terminator.as_ref() else {
                continue;
            };
            for target in successor_blocks(term) {
                if !self.phi_blocks.contains(&target) {
                    continue;
                }
                let target_block = self
                    .function
                    .blocks
                    .iter()
                    .find(|block| block.id == target)
                    .ok_or_else(|| llvm_error(format!("branch to missing block {target}")))?;
                let phis: Vec<_> = target_block
                    .instrs
                    .iter()
                    .take_while(|instr| matches!(instr, Instr::Phi { .. }))
                    .collect();
                self.line(format!("e{}_{}:", predecessor.id.0, target.0));
                let mut pending = Vec::new();
                for phi in phis {
                    let Instr::Phi { dst, incoming, .. } = phi else {
                        unreachable!()
                    };
                    let (source, _) = incoming
                        .iter()
                        .find(|(_, from)| *from == predecessor.id)
                        .ok_or_else(|| {
                            llvm_error(format!(
                                "Phi {dst} in block {target} has no incoming value from {}",
                                predecessor.id
                            ))
                        })?;
                    let (ty, value) = self.load(*source)?;
                    pending.push((*dst, ty, value));
                }
                for (dst, ty, value) in pending {
                    self.store(dst, &ty, &value);
                }
                self.line(format!("  br label %b{}", target.0));
            }
        }
        Ok(())
    }

    fn edge_target(&self, from: BlockId, to: BlockId) -> String {
        if self.phi_blocks.contains(&to) {
            format!("e{}_{}", from.0, to.0)
        } else {
            format!("b{}", to.0)
        }
    }

    fn load(&mut self, id: ValueId) -> Result<(String, String), BackendError> {
        let ty = llvm_ty(
            self.types
                .get(&id)
                .ok_or_else(|| llvm_error(format!("value {id} has no inferred type")))?,
        )?;
        let temp = self.temp();
        self.line(format!("  {temp} = load {ty}, ptr %v{}", id.0));
        Ok((ty.to_string(), temp))
    }

    fn ordered_value_to_i64(&mut self, id: ValueId, ty: &Ty) -> Result<String, BackendError> {
        let (source_ty, value) = self.load(id)?;
        if source_ty == "i64" {
            return Ok(value);
        }
        let converted = self.temp();
        let operation = match source_ty.as_str() {
            "i1" | "i8" | "i16" | "i32" if ty.is_signed_integer() => {
                format!("sext {source_ty} {value} to i64")
            }
            "i1" | "i8" | "i16" | "i32" => format!("zext {source_ty} {value} to i64"),
            "float" => {
                let wide = self.temp();
                self.line(format!("  {wide} = fpext float {value} to double"));
                format!("bitcast double {wide} to i64")
            }
            "double" => format!("bitcast double {value} to i64"),
            "ptr" => format!("ptrtoint ptr {value} to i64"),
            _ => {
                return Err(llvm_error(format!(
                    "ordered collection cannot encode `{ty}` as an i64 value"
                )))
            }
        };
        self.line(format!("  {converted} = {operation}"));
        Ok(converted)
    }

    fn ordered_value_from_i64(&mut self, value: &str, ty: &Ty) -> Result<String, BackendError> {
        let target_ty = llvm_ty(ty)?;
        if target_ty == "i64" {
            return Ok(value.to_string());
        }
        let converted = self.temp();
        let operation = match target_ty {
            "i1" | "i8" | "i16" | "i32" => format!("trunc i64 {value} to {target_ty}"),
            "float" => {
                let wide = self.temp();
                self.line(format!("  {wide} = bitcast i64 {value} to double"));
                format!("fptrunc double {wide} to float")
            }
            "double" => format!("bitcast i64 {value} to double"),
            "ptr" => format!("inttoptr i64 {value} to ptr"),
            _ => {
                return Err(llvm_error(format!(
                    "ordered collection cannot decode i64 as `{ty}`"
                )))
            }
        };
        self.line(format!("  {converted} = {operation}"));
        Ok(converted)
    }

    fn store(&mut self, id: ValueId, ty: &str, value: &str) {
        self.line(format!("  store {ty} {value}, ptr %v{}", id.0));
    }

    fn temp(&mut self) -> String {
        let id = self.next_temp;
        self.next_temp += 1;
        format!("%t{id}")
    }

    fn line(&mut self, line: impl AsRef<str>) {
        self.output.push_str(line.as_ref());
        self.output.push('\n');
    }
}

fn collect_value_types(function: &NirFunction) -> Result<HashMap<ValueId, Ty>, BackendError> {
    let mut types = HashMap::new();
    let mut pending_moves = Vec::new();
    let mut pending_phis = Vec::new();
    let mut pending_list_indexes = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (id, ty) in &block.params {
            types.insert(*id, ty.inner.clone());
        }
        if index == 0 && block.params.len() != function.sig.params.len() {
            return Err(llvm_error(format!(
                "entry block declares {} parameters but function signature declares {}",
                block.params.len(),
                function.sig.params.len()
            )));
        }
        for instr in block.instrs.iter().chain(block.terminator.iter()) {
            match instr {
                Instr::Const { dst, value, ty } => {
                    let inferred = match value {
                        ConstValue::Int(_) => Ty::Int,
                        ConstValue::Float(_) => Ty::Float,
                        ConstValue::Bool(_) => Ty::Bool,
                        ConstValue::Char(_) => Ty::Char,
                        ConstValue::String(_) => Ty::String,
                        ConstValue::Null => ty.inner.clone(),
                        ConstValue::Unit => Ty::Unit,
                    };
                    let const_ty = match (value, &ty.inner) {
                        (ConstValue::Int(_), ty) if ty.is_integer() => ty.clone(),
                        (ConstValue::Float(_), ty) if ty.is_float() => ty.clone(),
                        _ => inferred,
                    };
                    types.insert(*dst, const_ty);
                }
                Instr::Add { dst, ty, .. }
                | Instr::Sub { dst, ty, .. }
                | Instr::PointerOffset {
                    dst,
                    pointer_ty: ty,
                    ..
                }
                | Instr::Mul { dst, ty, .. }
                | Instr::Div { dst, ty, .. }
                | Instr::Rem { dst, ty, .. }
                | Instr::Neg { dst, ty, .. }
                | Instr::BitNot { dst, ty, .. }
                | Instr::Bitwise { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::Cast { dst, to_ty, .. } => {
                    types.insert(*dst, to_ty.inner.clone());
                }
                Instr::PointerDifference { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::Not { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::ICmp { dst, .. } | Instr::FCmp { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::ToString { dst, .. } => {
                    types.insert(*dst, Ty::String);
                }
                Instr::Call { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::FuncRef { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ClosureNew { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ClosureCall { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::ClosureEnvGet { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::CallIndirect { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::HeapAlloc { dst, ty, .. }
                | Instr::StructNew { dst, ty, .. }
                | Instr::FieldGet { dst, ty, .. }
                | Instr::RawAlloc { dst, ty, .. }
                | Instr::RawRealloc { dst, ty, .. }
                | Instr::ByteBuffer { dst, ty, .. }
                | Instr::OrderedCollection { dst, ty, .. }
                | Instr::ArcLoad { dst, ty, .. }
                | Instr::WeakCreate { dst, ty, .. }
                | Instr::WeakLoad { dst, ty, .. }
                | Instr::UnownedCreate { dst, ty, .. }
                | Instr::UnownedLoad { dst, ty, .. }
                | Instr::StaticLoad { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::StackAlloc { dst, ty } => {
                    types.insert(*dst, Ty::Pointer(Box::new(ty.inner.clone()), false));
                }
                Instr::Load { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ArcId { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::ListLen { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::ProcessArgs { dst } => {
                    types.insert(*dst, Ty::List(Box::new(Ty::String)));
                }
                Instr::FsExists { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::FsReadBytes { dst, .. } => {
                    types.insert(
                        *dst,
                        Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String)),
                    );
                }
                Instr::FsWriteBytes { dst, .. } => {
                    types.insert(*dst, Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)));
                }
                Instr::ListIndex { dst, src, ty, .. } => {
                    if matches!(ty.inner, Ty::Unknown) {
                        if let Some(Ty::List(element_ty)) = types.get(src) {
                            types.insert(*dst, element_ty.as_ref().clone());
                        } else {
                            pending_list_indexes.push((*dst, *src));
                        }
                    } else {
                        types.insert(*dst, ty.inner.clone());
                    }
                }
                Instr::ListAppend {
                    dst, element_ty, ..
                } => {
                    types.insert(*dst, Ty::List(Box::new(element_ty.inner.clone())));
                }
                Instr::EnumTag { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::EnumPayload { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::EnumNew { dst, ty, .. }
                | Instr::OptionNone { dst, ty }
                | Instr::OptionSome { dst, ty, .. }
                | Instr::ResultOk { dst, ty, .. }
                | Instr::ResultErr { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::TryUnwrap { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::Phi { dst, ty, .. } => {
                    if matches!(ty.inner, Ty::Unknown) {
                        if let Instr::Phi { incoming, .. } = instr {
                            pending_phis.push((
                                *dst,
                                incoming.iter().map(|(value, _)| *value).collect::<Vec<_>>(),
                            ));
                        }
                    } else {
                        types.insert(*dst, ty.inner.clone());
                    }
                }
                Instr::LayoutOf { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::Move { dst, src } => {
                    if !types.contains_key(dst) {
                        pending_moves.push((*dst, *src));
                    }
                }
                Instr::FieldSet { dst, obj, .. } => {
                    if let Some(ty) = types.get(obj).cloned() {
                        types.insert(*dst, ty);
                    } else {
                        pending_moves.push((*dst, *obj));
                    }
                }
                _ => {}
            }
        }
    }
    while !pending_moves.is_empty() || !pending_phis.is_empty() || !pending_list_indexes.is_empty()
    {
        let before = pending_moves.len() + pending_phis.len() + pending_list_indexes.len();
        pending_moves.retain(|(dst, src)| {
            if let Some(ty) = types.get(src).cloned() {
                types.entry(*dst).or_insert(ty);
                false
            } else {
                true
            }
        });
        pending_phis.retain(|(dst, incoming)| {
            let mut merged: Option<Ty> = None;
            for ty in incoming.iter().filter_map(|value| types.get(value)) {
                merged = match merged {
                    None => Some(ty.clone()),
                    Some(previous) => merge_phi_types(&previous, ty),
                };
                if merged.is_none() {
                    return true;
                }
            }
            if let Some(ty) = merged {
                types.insert(*dst, ty.clone());
                for value in incoming {
                    if let Some(previous) = types.get(value).cloned() {
                        if let Some(refined) = merge_phi_types(&previous, &ty) {
                            types.insert(*value, refined);
                        }
                    }
                }
                false
            } else {
                true
            }
        });
        pending_list_indexes.retain(|(dst, src)| {
            if let Some(Ty::List(element_ty)) = types.get(src) {
                types.insert(*dst, element_ty.as_ref().clone());
                false
            } else {
                true
            }
        });
        if pending_moves.len() + pending_phis.len() + pending_list_indexes.len() == before {
            if let Some((dst, _)) = pending_moves.first() {
                return Err(llvm_error(format!(
                    "cannot infer type of Move destination {dst} from its source"
                )));
            }
            if let Some((dst, _)) = pending_list_indexes.first() {
                return Err(llvm_error(format!(
                    "cannot infer type of ListIndex destination {dst} from its source"
                )));
            }
            let (dst, _) = &pending_phis[0];
            return Err(llvm_error(format!(
                "cannot infer type of Phi destination {dst} from its incoming values"
            )));
        }
    }
    for (value, ty) in &types {
        llvm_ty(ty).map_err(|error| llvm_error(format!("value {value}: {}", error.message)))?;
    }
    Ok(types)
}

fn is_supported(instr: &Instr) -> bool {
    matches!(
        instr,
        Instr::Const { .. }
            | Instr::LayoutOf { .. }
            | Instr::Move { .. }
            | Instr::HeapAlloc { .. }
            | Instr::ArcRetain { .. }
            | Instr::ArcLoad { .. }
            | Instr::ArcId { .. }
            | Instr::StaticLoad { .. }
            | Instr::StaticStore { .. }
            | Instr::ArcRelease { .. }
            | Instr::WeakCreate { .. }
            | Instr::WeakLoad { .. }
            | Instr::UnownedCreate { .. }
            | Instr::UnownedLoad { .. }
            | Instr::ClosureRetain { .. }
            | Instr::WeakRetain { .. }
            | Instr::UnownedRetain { .. }
            | Instr::WeakRelease { .. }
            | Instr::UnownedRelease { .. }
            | Instr::Add { .. }
            | Instr::Sub { .. }
            | Instr::PointerOffset { .. }
            | Instr::PointerDifference { .. }
            | Instr::Mul { .. }
            | Instr::Div { .. }
            | Instr::Rem { .. }
            | Instr::Neg { .. }
            | Instr::Not { .. }
            | Instr::BitNot { .. }
            | Instr::Bitwise { .. }
            | Instr::Cast { .. }
            | Instr::ICmp { .. }
            | Instr::FCmp { .. }
            | Instr::ToString { .. }
            | Instr::Call { .. }
            | Instr::FuncRef { .. }
            | Instr::CallIndirect { .. }
            | Instr::ClosureNew { .. }
            | Instr::ClosureCall { .. }
            | Instr::ClosureEnvGet { .. }
            | Instr::ClosureRelease { .. }
            | Instr::StackAlloc { .. }
            | Instr::Load { .. }
            | Instr::Store { .. }
            | Instr::RawAlloc { .. }
            | Instr::RawRealloc { .. }
            | Instr::RawFree { .. }
            | Instr::ByteBuffer { .. }
            | Instr::OrderedCollection { .. }
            | Instr::StructNew { .. }
            | Instr::EnumTag { .. }
            | Instr::EnumPayload { .. }
            | Instr::EnumNew { .. }
            | Instr::OptionNone { .. }
            | Instr::OptionSome { .. }
            | Instr::ResultOk { .. }
            | Instr::ResultErr { .. }
            | Instr::TryUnwrap { .. }
            | Instr::FieldGet { .. }
            | Instr::FieldSet { .. }
            | Instr::ListLen { .. }
            | Instr::ListIndex { .. }
            | Instr::ListAppend { .. }
            | Instr::ProcessArgs { .. }
            | Instr::FsExists { .. }
            | Instr::FsReadBytes { .. }
            | Instr::FsWriteBytes { .. }
            | Instr::Print { .. }
            | Instr::ProcessExit { .. }
            | Instr::Phi { .. }
            | Instr::Branch { .. }
            | Instr::CondBranch { .. }
            | Instr::Switch { .. }
            | Instr::Return { .. }
            | Instr::EarlyReturn { .. }
            | Instr::Unreachable
    )
}

fn llvm_aggregate_issue(
    instr: &Instr,
    types: &HashMap<ValueId, Ty>,
    struct_fields: &HashMap<String, Vec<(String, Ty)>>,
) -> Option<String> {
    match instr {
        Instr::CondBranch { cond, .. } => {
            return match types.get(cond) {
                Some(Ty::Bool | Ty::Option(_) | Ty::Result(_, _)) => None,
                Some(ty) if ty.is_integer() => None,
                Some(ty) => Some(format!("CondBranch does not support condition type `{ty}`")),
                None => Some(format!("CondBranch value {cond} has no inferred type")),
            };
        }
        Instr::EnumTag { src, .. } => {
            return match types.get(src) {
                Some(Ty::Named(_, _) | Ty::Option(_) | Ty::Result(_, _)) => None,
                Some(ty) => Some(format!("EnumTag does not support `{ty}`")),
                None => Some(format!("value {src} has no inferred type")),
            };
        }
        Instr::EnumPayload { src, index, ty, .. } => {
            let Some(source_ty) = types.get(src) else {
                return Some(format!("value {src} has no inferred type"));
            };
            if matches!(source_ty, Ty::Option(_) | Ty::Result(_, _)) && *index != 0 {
                return Some("Option/Result payload index must be zero".to_string());
            }
            if !matches!(
                source_ty,
                Ty::Named(_, _) | Ty::Option(_) | Ty::Result(_, _)
            ) {
                return Some(format!("EnumPayload does not support `{source_ty}`"));
            }
            match source_ty {
                Ty::Option(inner) if inner.as_ref() != &ty.inner => {
                    return Some("Option payload type does not match".to_string());
                }
                Ty::Result(ok, err) if ty.inner != **ok && ty.inner != **err => {
                    return Some("Result payload type does not match either variant".to_string());
                }
                _ => {}
            }
            return llvm_ty(&ty.inner).err().map(|error| error.message);
        }
        Instr::EnumNew {
            tag, fields, ty, ..
        } => {
            let Ty::Named(name, _) = &ty.inner else {
                return Some(format!("EnumNew requires a named enum, got `{}`", ty.inner));
            };
            if struct_fields.contains_key(name) {
                return Some(format!("EnumNew cannot construct struct `{name}`"));
            }
            if types.get(tag) != Some(&Ty::Int) {
                return Some("EnumNew tag must be an Int".to_string());
            }
            for field in fields {
                let Some(field_ty) = types.get(field) else {
                    return Some(format!("value {field} has no inferred type"));
                };
                if let Err(error) = llvm_ty(field_ty) {
                    return Some(error.message);
                }
            }
            return None;
        }
        Instr::OptionNone { ty, .. } => {
            return match &ty.inner {
                Ty::Option(_) => None,
                other => Some(format!("OptionNone requires Option type, got `{other}`")),
            };
        }
        Instr::OptionSome { val, ty, .. } => {
            return match &ty.inner {
                Ty::Option(inner) if types.get(val) == Some(inner.as_ref()) => {
                    llvm_ty(inner).err().map(|error| error.message)
                }
                Ty::Option(_) => Some("OptionSome payload type does not match".to_string()),
                other => Some(format!("OptionSome requires Option type, got `{other}`")),
            };
        }
        Instr::ResultOk { val, ty, .. } | Instr::ResultErr { val, ty, .. } => {
            let Some((ok, err)) = (match &ty.inner {
                Ty::Result(ok, err) => Some((ok.as_ref(), err.as_ref())),
                _ => None,
            }) else {
                return Some(format!(
                    "Result constructor requires Result type, got `{}`",
                    ty.inner
                ));
            };
            let payload_ty = if matches!(instr, Instr::ResultOk { .. }) {
                ok
            } else {
                err
            };
            if types.get(val) != Some(payload_ty) {
                return Some("Result constructor payload type does not match".to_string());
            }
            return llvm_ty(payload_ty).err().map(|error| error.message);
        }
        Instr::TryUnwrap { dst, src, ty } => {
            let Some(source_ty) = types.get(src) else {
                return Some(format!("value {src} has no inferred type"));
            };
            let payload_ty = match source_ty {
                Ty::Option(inner) => inner.as_ref(),
                Ty::Result(ok, _) => ok.as_ref(),
                other => {
                    return Some(format!(
                        "TryUnwrap requires Option or Result, got `{other}`"
                    ))
                }
            };
            let result_ty = if matches!(ty.inner, Ty::Unknown) {
                types.get(dst).unwrap_or(&ty.inner)
            } else {
                &ty.inner
            };
            if !matches!(payload_ty, Ty::Unknown) && payload_ty != result_ty {
                return Some(format!(
                    "TryUnwrap result type `{}` does not match `{source_ty}`",
                    result_ty
                ));
            }
            return llvm_ty(result_ty).err().map(|error| error.message);
        }
        _ => {}
    }

    let (name, field_name, expected_value) = match instr {
        Instr::StructNew {
            dst: _,
            fields,
            field_names,
            ty,
        } => match &ty.inner {
            Ty::Named(name, _) => {
                let Some(layout) = struct_fields.get(name) else {
                    return Some(format!("missing layout for struct `{name}`"));
                };
                if fields.len() != field_names.len() || fields.len() != layout.len() {
                    return Some(format!("invalid field count when constructing `{name}`"));
                }
                let names: HashSet<_> = field_names.iter().map(String::as_str).collect();
                if names.len() != layout.len()
                    || layout
                        .iter()
                        .any(|(name, _)| !names.contains(name.as_str()))
                {
                    return Some(format!(
                        "struct `{name}` construction does not initialize each field exactly once"
                    ));
                }
                for (_, field_ty) in layout {
                    if let Err(error) = llvm_ty(field_ty) {
                        return Some(error.message);
                    }
                }
                for (value, field) in fields.iter().zip(field_names) {
                    let Some((_, field_ty, _)) = llvm_struct_field(layout, field, 8) else {
                        return Some(format!("struct `{name}` has no field `{field}`"));
                    };
                    if types.get(value) != Some(&field_ty) {
                        return Some(format!(
                            "value type does not match field `{field}` of `{name}`"
                        ));
                    }
                }
                return None;
            }
            Ty::List(element_ty) => {
                if !field_names.is_empty()
                    || fields
                        .iter()
                        .any(|value| types.get(value) != Some(element_ty.as_ref()))
                {
                    return Some("invalid list construction shape or element type".to_string());
                }
                if let Err(error) = llvm_ty(element_ty) {
                    return Some(error.message);
                }
                return None;
            }
            Ty::Tuple(element_tys) => {
                if !field_names.is_empty()
                    || fields.len() != element_tys.len()
                    || fields
                        .iter()
                        .zip(element_tys)
                        .any(|(value, ty)| types.get(value) != Some(ty))
                {
                    return Some("invalid tuple construction shape or element types".to_string());
                }
                for ty in element_tys {
                    if let Err(error) = llvm_ty(ty) {
                        return Some(error.message);
                    }
                }
                return None;
            }
            other => {
                return Some(format!(
                    "StructNew does not support aggregate type `{other}`"
                ))
            }
        },
        Instr::FieldGet { obj, field, ty, .. } => match types.get(obj).map(|object_ty| {
            match object_ty {
                Ty::Reference(inner, _) | Ty::Pointer(inner, _) => inner.as_ref(),
                other => other,
            }
        }) {
            Some(Ty::Named(name, _)) => (name, field, Some(&ty.inner)),
            Some(Ty::Tuple(items)) => {
                let Some(index) = field.parse::<usize>().ok().filter(|i| *i < items.len()) else {
                    return Some(format!("tuple has no field `{field}`"));
                };
                if items[index] != ty.inner {
                    return Some(format!("tuple field `{field}` has an incompatible type"));
                }
                return None;
            }
            _ => return Some("FieldGet requires a struct or tuple value".to_string()),
        },
        Instr::FieldSet {
            obj, field, val, ..
        } => {
            let Some(Ty::Named(name, _)) = types.get(obj) else {
                return Some("FieldSet requires a named struct value".to_string());
            };
            (name, field, types.get(val))
        }
        Instr::ListLen { src, .. } => {
            return match types.get(src) {
                Some(Ty::List(_) | Ty::Tuple(_) | Ty::String) => None,
                Some(ty) => Some(format!("ListLen does not support `{ty}`")),
                None => Some(format!("value {src} has no inferred type")),
            }
        }
        Instr::ListIndex { dst, src, ty, .. } => {
            let Some(source_ty) = types.get(src) else {
                return Some(format!("value {src} has no inferred type"));
            };
            let result_ty = if matches!(ty.inner, Ty::Unknown) {
                let Some(inferred) = types.get(dst) else {
                    return Some(format!("value {dst} has no inferred type"));
                };
                inferred
            } else {
                &ty.inner
            };
            let item_types = match source_ty {
                Ty::List(item) => vec![item.as_ref()],
                Ty::Tuple(items) if items.is_empty() => {
                    return Some("cannot index an empty tuple".to_string())
                }
                Ty::Tuple(items) => items.iter().collect(),
                other => return Some(format!("ListIndex does not support `{other}`")),
            };
            if item_types.iter().any(|item| *item != result_ty) {
                return Some("ListIndex result type does not match its element type".to_string());
            }
            return None;
        }
        Instr::ListAppend {
            src,
            value,
            element_ty,
            ..
        } => {
            let Some(source_ty) = types.get(src) else {
                return Some(format!("value {src} has no inferred type"));
            };
            let Ty::List(source_element) = source_ty else {
                return Some(format!("ListAppend does not support `{source_ty}`"));
            };
            if !matches!(source_element.as_ref(), Ty::Unknown)
                && source_element.as_ref() != &element_ty.inner
            {
                return Some("ListAppend element type does not match its source list".to_string());
            }
            if types.get(value) != Some(&element_ty.inner) {
                return Some("ListAppend value type does not match its element type".to_string());
            }
            return None;
        }
        _ => return None,
    };
    let Some(layout) = struct_fields.get(name) else {
        return Some(format!("missing layout for struct `{name}`"));
    };
    let Some((_, field_ty, _)) = llvm_struct_field(layout, field_name, 8) else {
        return Some(format!("struct `{name}` has no field `{field_name}`"));
    };
    if let Err(error) = llvm_ty(&field_ty) {
        return Some(error.message);
    }
    if expected_value != Some(&field_ty) {
        return Some(format!(
            "field `{field_name}` of `{name}` has type `{field_ty}`, incompatible with the operation"
        ));
    }
    None
}

fn llvm_struct_field(
    fields: &[(String, Ty)],
    wanted: &str,
    pointer_size: u64,
) -> Option<(u64, Ty, u64)> {
    let mut offset = 0;
    let mut max_align = 1;
    let mut result = None;
    for (name, ty) in fields {
        let (size, alignment) = llvm_native_field_layout(ty, pointer_size)?;
        offset = align_to(offset, alignment);
        if name == wanted {
            result = Some((offset, ty.clone()));
        }
        offset += size;
        max_align = max_align.max(alignment);
    }
    let total_size = align_to(offset.max(1), max_align);
    result.map(|(offset, ty)| (offset, ty, total_size))
}

fn llvm_struct_size(fields: &[(String, Ty)], pointer_size: u64) -> Option<u64> {
    let mut offset = 0;
    let mut max_align = 1;
    for (_, ty) in fields {
        let (size, alignment) = llvm_native_field_layout(ty, pointer_size)?;
        offset = align_to(offset, alignment);
        offset += size;
        max_align = max_align.max(alignment);
    }
    Some(align_to(offset.max(1), max_align))
}

fn llvm_native_field_layout(ty: &Ty, pointer_size: u64) -> Option<(u64, u64)> {
    match ty {
        Ty::Bool | Ty::Unit => Some((1, 1)),
        Ty::Int8 | Ty::UInt8 => Some((1, 1)),
        Ty::Int16 | Ty::UInt16 => Some((2, 2)),
        Ty::Int32 | Ty::UInt32 | Ty::Float32 => Some((4, 4)),
        Ty::Char => Some((4, 4)),
        Ty::Named(name, args)
            if (name == "Ptr" && args.len() == 1)
                || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
        {
            Some((pointer_size, pointer_size))
        }
        Ty::Int
        | Ty::UInt
        | Ty::Float
        | Ty::String
        | Ty::Named(_, _)
        | Ty::List(_)
        | Ty::Tuple(_)
        | Ty::Option(_)
        | Ty::Result(_, _) => Some((8, 8)),
        _ => None,
    }
}

fn align_to(value: u64, alignment: u64) -> u64 {
    (value + alignment - 1) & !(alignment - 1)
}

fn merge_phi_types(left: &Ty, right: &Ty) -> Option<Ty> {
    match (left, right) {
        (Ty::Unknown, ty) | (ty, Ty::Unknown) => Some(ty.clone()),
        (Ty::Option(left), Ty::Option(right)) => {
            Some(Ty::Option(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::List(left), Ty::List(right)) => {
            Some(Ty::List(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::Result(left_ok, left_err), Ty::Result(right_ok, right_err)) => Some(Ty::Result(
            Box::new(merge_phi_types(left_ok, right_ok)?),
            Box::new(merge_phi_types(left_err, right_err)?),
        )),
        (Ty::Tuple(left), Ty::Tuple(right)) if left.len() == right.len() => Some(Ty::Tuple(
            left.iter()
                .zip(right)
                .map(|(left, right)| merge_phi_types(left, right))
                .collect::<Option<Vec<_>>>()?,
        )),
        _ if left == right => Some(left.clone()),
        _ => None,
    }
}

fn llvm_ty(ty: &Ty) -> Result<&'static str, BackendError> {
    match ty {
        Ty::Int8 | Ty::UInt8 => Ok("i8"),
        Ty::Int16 | Ty::UInt16 => Ok("i16"),
        Ty::Int32 | Ty::UInt32 | Ty::Char => Ok("i32"),
        Ty::Float32 => Ok("float"),
        Ty::Int
        | Ty::UInt
        | Ty::String
        | Ty::List(_)
        | Ty::FixedArray(_, _)
        | Ty::Tuple(_)
        | Ty::Option(_)
        | Ty::Result(_, _)
        | Ty::TaskHandle(_) => Ok("i64"),
        Ty::Pointer(_, _) | Ty::Reference(_, _) => Ok("ptr"),
        Ty::Named(name, args)
            if (name == "Ptr" && args.len() == 1)
                || (name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)])) =>
        {
            Ok("ptr")
        }
        Ty::Fn(_, _) => Ok("ptr"),
        Ty::Named(_, _) => Ok("i64"),
        Ty::Float => Ok("double"),
        Ty::Bool | Ty::Unit => Ok("i8"),
        Ty::Unknown | Ty::Error => Err(llvm_error(format!(
            "cannot represent type `{ty}` in LLVM IR"
        ))),
    }
}

fn llvm_return_type(ty: &Ty) -> Result<&'static str, BackendError> {
    if matches!(ty, Ty::Unit) {
        Ok("void")
    } else {
        llvm_ty(ty)
    }
}

fn llvm_clif_type(ty: cranelift_codegen::ir::Type) -> &'static str {
    if ty.is_float() {
        "double"
    } else {
        match ty.bits() {
            8 => "i8",
            32 => "i32",
            64 => "i64",
            _ => "i64",
        }
    }
}

fn llvm_int_bits(ty: &str) -> Result<u8, BackendError> {
    match ty {
        "i8" => Ok(8),
        "i32" => Ok(32),
        "i64" => Ok(64),
        _ => Err(llvm_error(format!("switch requires an integer, got {ty}"))),
    }
}

fn llvm_name(name: &str) -> String {
    if !name.is_empty()
        && name.bytes().enumerate().all(|(index, byte)| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'_' | b'.' | b'$' => true,
            b'0'..=b'9' => index > 0,
            _ => false,
        })
    {
        format!("@{name}")
    } else {
        let escaped = name
            .as_bytes()
            .iter()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'.' | b'$' | b'-') {
                    (*byte as char).to_string()
                } else {
                    format!("\\{byte:02X}")
                }
            })
            .collect::<String>();
        format!("@\"{escaped}\"")
    }
}

fn llvm_repr_c_type_name(name: &str) -> String {
    llvm_name(&format!("noctivue_repr_c_{name}")).replacen('@', "%", 1)
}

fn llvm_string(value: &str) -> String {
    value.replace('\\', "\\5C").replace('"', "\\22")
}

fn successor_blocks(instr: &Instr) -> Vec<BlockId> {
    match instr {
        Instr::Branch { target } => vec![*target],
        Instr::CondBranch {
            then_block,
            else_block,
            ..
        } => vec![*then_block, *else_block],
        Instr::Switch { cases, default, .. } => {
            let mut successors: Vec<_> = cases.iter().map(|(_, block)| *block).collect();
            successors.push(*default);
            successors.sort_by_key(|block| block.0);
            successors.dedup();
            successors
        }
        _ => Vec::new(),
    }
}

fn llvm_error(message: impl Into<String>) -> BackendError {
    BackendError::new("llvm", message)
}

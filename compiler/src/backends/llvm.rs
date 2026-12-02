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
use crate::nir::instr::{CmpOp, ConstValue, Instr};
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
    Emitter::new(module, options).emit()
}

pub fn support_issue(module: &NirModule) -> Option<String> {
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main");
    match main {
        None => return Some("module has no `main` entry point".to_string()),
        Some(function) if function.is_extern => {
            return Some("`main` cannot be an imported C function".to_string())
        }
        Some(function) if !function.sig.params.is_empty() => {
            return Some("native `main` cannot have parameters".to_string())
        }
        _ => {}
    }

    let function_names = HashMap::new();
    for function in &module.functions {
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
                if let Instr::ToString { from_ty, .. } = instr {
                    if !matches!(
                        from_ty,
                        Ty::Int | Ty::UInt | Ty::Float | Ty::Bool | Ty::String
                    ) {
                        return Some(format!("ToString of `{from_ty}` in `{}`", function.name));
                    }
                }
            }
        }
        let types = match collect_value_types(function) {
            Ok(types) => types,
            Err(error) => return Some(format!("function `{}`: {}", function.name, error.message)),
        };
        let emitter =
            FunctionEmitter::new(function, &types, &function_names, function.name == "main");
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
        .arg("-fPIC")
        .arg(match options.optimization {
            OptimizationLevel::Default | OptimizationLevel::Speed => "-O2",
            OptimizationLevel::None => "-O0",
            OptimizationLevel::SpeedAndSize => "-Os",
        });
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
    output: String,
}

impl<'a> Emitter<'a> {
    fn new(module: &'a NirModule, options: &'a BackendOptions) -> Self {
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
        Self {
            module,
            options,
            functions,
            output: String::new(),
        }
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

        self.emit_string_globals();
        self.emit_runtime_declarations();
        for function in &self.module.functions {
            self.emit_function(function)?;
        }
        Ok(self.output)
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
        if is_entry && !function.sig.params.is_empty() {
            return Err(llvm_error("main with parameters is not supported"));
        }
        for block in &function.blocks {
            for instr in block.instrs.iter().chain(block.terminator.iter()) {
                if !is_supported(instr) {
                    return Err(llvm_error(format!(
                        "instruction `{instr}` is not yet supported in function `{}`",
                        function.name
                    )));
                }
            }
        }
        let value_types = collect_value_types(function)?;
        for block in &function.blocks {
            if block.id != function.blocks[0].id && !block.params.is_empty() {
                return Err(llvm_error(format!(
                    "block {} in `{}` has unsupported block parameters",
                    block.id, function.name
                )));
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
            "void"
        } else {
            llvm_return_type(&function.sig.ret.inner)?
        };
        let linkage = if is_entry || function.is_extern {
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

        let mut body = FunctionEmitter::new(function, &value_types, &self.functions, is_entry);
        body.emit()?;
        self.output.push_str(&body.output);
        self.output.push_str("}\n\n");
        Ok(())
    }
}

struct FunctionEmitter<'a> {
    function: &'a NirFunction,
    types: &'a HashMap<ValueId, Ty>,
    function_names: &'a HashMap<FuncId, String>,
    is_entry: bool,
    output: String,
    next_temp: u32,
    phi_blocks: HashSet<BlockId>,
}

impl<'a> FunctionEmitter<'a> {
    fn new(
        function: &'a NirFunction,
        types: &'a HashMap<ValueId, Ty>,
        function_names: &'a HashMap<FuncId, String>,
        is_entry: bool,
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
            function_names,
            is_entry,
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
                self.line(format!("  store {ty} %arg{index}, ptr %v{}", id.0));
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
                self.emit_instr(instr)?;
            }
            let terminator = block.terminator.as_ref().ok_or_else(|| {
                llvm_error(format!(
                    "block {} in `{}` has no terminator",
                    block.id, self.function.name
                ))
            })?;
            self.emit_terminator(block.id, terminator)?;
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
            Instr::Const { dst, value, .. } => self.emit_const(*dst, value),
            Instr::Move { dst, src } => {
                let (ty, value) = self.load(*src)?;
                self.store(*dst, &ty, &value);
                Ok(())
            }
            Instr::Add { dst, lhs, rhs, ty }
            | Instr::Sub { dst, lhs, rhs, ty }
            | Instr::Mul { dst, lhs, rhs, ty }
            | Instr::Div { dst, lhs, rhs, ty }
            | Instr::Rem { dst, lhs, rhs, ty } => {
                self.emit_binary(*dst, *lhs, *rhs, &ty.inner, instr)
            }
            Instr::Neg { dst, src, ty } => {
                let (llvm_ty, src) = self.load(*src)?;
                let temp = self.temp();
                if matches!(ty.inner, Ty::Float) {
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
            Instr::ICmp { dst, op, lhs, rhs } => self.emit_icmp(*dst, *op, *lhs, *rhs),
            Instr::FCmp { dst, op, lhs, rhs } => self.emit_fcmp(*dst, *op, *lhs, *rhs),
            Instr::ToString { dst, src, from_ty } => {
                if matches!(from_ty, Ty::String) {
                    let (ty, value) = self.load(*src)?;
                    self.store(*dst, &ty, &value);
                    return Ok(());
                }
                let (ty, value) = self.load(*src)?;
                let helper = match from_ty {
                    Ty::Int | Ty::UInt => "noctivue_rt_str_from_int",
                    Ty::Float => "noctivue_rt_str_from_float",
                    Ty::Bool => "noctivue_rt_str_from_bool",
                    other => return Err(llvm_error(format!("ToString does not support {other}"))),
                };
                let temp = self.temp();
                self.line(format!(
                    "  {temp} = call i64 {}({ty} {value})",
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
            Instr::Phi { .. } => Ok(()),
            _ => Err(llvm_error(format!(
                "instruction `{instr}` is not yet supported by the LLVM backend"
            ))),
        }
    }

    fn emit_const(&mut self, dst: ValueId, value: &ConstValue) -> Result<(), BackendError> {
        match value {
            ConstValue::Int(value) => self.store(dst, "i64", &(*value as i64).to_string()),
            ConstValue::Float(value) => {
                self.store(dst, "double", &format!("0x{:016X}", value.to_bits()))
            }
            ConstValue::Bool(value) => self.store(dst, "i8", if *value { "1" } else { "0" }),
            ConstValue::Char(value) => self.store(dst, "i32", &(*value as u32).to_string()),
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

    fn emit_binary(
        &mut self,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        ty: &Ty,
        instr: &Instr,
    ) -> Result<(), BackendError> {
        let (llvm_ty, lhs) = self.load(lhs)?;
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
        let is_float = matches!(ty, Ty::Float);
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
                    let helper = if matches!(ty, Ty::UInt) {
                        "noctivue_rt_checked_udiv"
                    } else {
                        "noctivue_rt_checked_sdiv"
                    };
                    let result = self.temp();
                    self.line(format!(
                        "  {result} = call i64 {}(i64 {lhs}, i64 {rhs})",
                        llvm_name(helper)
                    ));
                    self.store(dst, "i64", &result);
                    return Ok(());
                }
            }
            Instr::Rem { .. } => {
                let helper = match ty {
                    Ty::Float => "noctivue_rt_frem",
                    Ty::UInt => "noctivue_rt_checked_urem",
                    _ => "noctivue_rt_checked_srem",
                };
                let result = self.temp();
                self.line(format!(
                    "  {result} = call {llvm_ty} {}({llvm_ty} {lhs}, {llvm_ty} {rhs})",
                    llvm_name(helper)
                ));
                self.store(dst, &llvm_ty, &result);
                return Ok(());
            }
            _ => unreachable!("emit_binary only handles binary arithmetic"),
        };
        let result = self.temp();
        self.line(format!("  {result} = {opcode} {llvm_ty} {lhs}, {rhs}"));
        self.store(dst, &llvm_ty, &result);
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
        let predicate = match (source_ty, op) {
            (Ty::UInt, CmpOp::Eq) => "eq",
            (Ty::UInt, CmpOp::Ne) => "ne",
            (Ty::UInt, CmpOp::Lt) => "ult",
            (Ty::UInt, CmpOp::Le) => "ule",
            (Ty::UInt, CmpOp::Gt) => "ugt",
            (Ty::UInt, CmpOp::Ge) => "uge",
            (_, CmpOp::Eq) => "eq",
            (_, CmpOp::Ne) => "ne",
            (_, CmpOp::Lt) => "slt",
            (_, CmpOp::Le) => "sle",
            (_, CmpOp::Gt) => "sgt",
            (_, CmpOp::Ge) => "sge",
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
                let (_, value) = self.load(*cond)?;
                let condition = self.temp();
                self.line(format!("  {condition} = icmp ne i8 {value}, 0"));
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
            Instr::Return { val } => {
                if self.is_entry || matches!(self.function.sig.ret.inner, Ty::Unit) {
                    if let Some(value) = val {
                        self.load(*value)?;
                    }
                    self.line("  ret void");
                } else if let Some(value) = val {
                    let (ty, value) = self.load(*value)?;
                    self.line(format!("  ret {ty} {value}"));
                } else {
                    return Err(llvm_error(format!(
                        "non-Unit function `{}` has a valueless return",
                        self.function.name
                    )));
                }
            }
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
                Instr::Const { dst, value, .. } => {
                    types.insert(
                        *dst,
                        match value {
                            ConstValue::Int(_) => Ty::Int,
                            ConstValue::Float(_) => Ty::Float,
                            ConstValue::Bool(_) => Ty::Bool,
                            ConstValue::Char(_) => Ty::Char,
                            ConstValue::String(_) => Ty::String,
                            ConstValue::Unit => Ty::Unit,
                        },
                    );
                }
                Instr::Add { dst, ty, .. }
                | Instr::Sub { dst, ty, .. }
                | Instr::Mul { dst, ty, .. }
                | Instr::Div { dst, ty, .. }
                | Instr::Rem { dst, ty, .. }
                | Instr::Neg { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::Not { dst, src } => {
                    if let Some(ty) = types.get(src).cloned() {
                        types.insert(*dst, ty);
                    }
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
                Instr::Move { dst, src } => {
                    if !types.contains_key(dst) {
                        pending_moves.push((*dst, *src));
                    }
                }
                _ => {}
            }
        }
    }
    while !pending_moves.is_empty() || !pending_phis.is_empty() {
        let before = pending_moves.len() + pending_phis.len();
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
                types.insert(*dst, ty);
                false
            } else {
                true
            }
        });
        if pending_moves.len() + pending_phis.len() == before {
            if let Some((dst, _)) = pending_moves.first() {
                return Err(llvm_error(format!(
                    "cannot infer type of Move destination {dst} from its source"
                )));
            }
            let (dst, _) = &pending_phis[0];
            return Err(llvm_error(format!(
                "cannot infer type of Phi destination {dst} from its incoming values"
            )));
        }
    }
    for ty in types.values() {
        llvm_ty(ty)?;
    }
    Ok(types)
}

fn is_supported(instr: &Instr) -> bool {
    matches!(
        instr,
        Instr::Const { .. }
            | Instr::Move { .. }
            | Instr::Add { .. }
            | Instr::Sub { .. }
            | Instr::Mul { .. }
            | Instr::Div { .. }
            | Instr::Rem { .. }
            | Instr::Neg { .. }
            | Instr::Not { .. }
            | Instr::ICmp { .. }
            | Instr::FCmp { .. }
            | Instr::ToString { .. }
            | Instr::Call { .. }
            | Instr::Print { .. }
            | Instr::Phi { .. }
            | Instr::Branch { .. }
            | Instr::CondBranch { .. }
            | Instr::Switch { .. }
            | Instr::Return { .. }
            | Instr::Unreachable
    )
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
        Ty::Int
        | Ty::UInt
        | Ty::String
        | Ty::Named(_, _)
        | Ty::List(_)
        | Ty::Tuple(_)
        | Ty::Option(_)
        | Ty::Result(_, _) => Ok("i64"),
        Ty::Float => Ok("double"),
        Ty::Bool | Ty::Unit => Ok("i8"),
        Ty::Char => Ok("i32"),
        Ty::Fn(_, _) | Ty::Unknown | Ty::Error => Err(llvm_error(format!(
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

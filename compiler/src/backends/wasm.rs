//! A bounded NIR-to-WebAssembly backend with a Noctivue host ABI.
//!
//! Strings and aggregates use exported linear memory; runtime services are
//! imported only when a module requires them. Native pointers and managed-mode
//! operations remain explicitly unsupported.

use super::{
    ArtifactFormat, BackendArtifact, BackendError, BackendOptions, CodegenBackend, TargetSpec,
};
use crate::hir::types::Ty;
use crate::nir::instr::{BitwiseOp, CmpOp, ConstValue, Instr};
use crate::nir::module::{Block, NirFunction, NirModule};
use crate::nir::types::{BlockId, FuncId, Mode, NirTy, ValueId};
use std::collections::{HashMap, HashSet};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, GlobalSection, GlobalType, Ieee32, Ieee64, ImportSection,
    Instruction, MemArg, MemArgTarget, MemorySection, MemoryType, Module, TypeSection, ValType,
};

const STATIC_DATA_BASE: u32 = 16;
const AGGREGATE_SLOT_SIZE: u32 = 8;

pub struct WasmBackend;

impl CodegenBackend for WasmBackend {
    fn compile(
        &self,
        module: &NirModule,
        options: &BackendOptions,
    ) -> Result<BackendArtifact, BackendError> {
        let target = wasm_target(options)?;
        if let Some(issue) = support_issue(module) {
            let span = support_issue_span(module, &issue);
            return Err(wasm_error(issue).with_span(span));
        }

        let static_data = StaticData::collect(module)?;
        let required_imports = required_runtime_imports(module)?;
        let external_count = module
            .functions
            .iter()
            .filter(|function| function.is_extern)
            .count() as u32;
        let mut next_import_index = external_count;
        let mut host_functions = HostFunctionIndices::default();
        for import in RuntimeImport::ALL {
            if required_imports.contains(&import) {
                host_functions.set(import, next_import_index);
                next_import_index += 1;
            }
        }
        let mut function_indices = HashMap::new();
        let mut next_defined_index = next_import_index;
        let mut next_external_index = 0;
        for function in &module.functions {
            let index = if function.is_extern {
                let index = next_external_index;
                next_external_index += 1;
                index
            } else {
                let index = next_defined_index;
                next_defined_index += 1;
                index
            };
            function_indices.insert(function.id, index);
        }

        let mut types = TypeSection::new();
        let mut imports = ImportSection::new();
        let mut functions = FunctionSection::new();
        let mut exports = ExportSection::new();
        let mut code = CodeSection::new();
        let mut type_index = 0;

        for function in module
            .functions
            .iter()
            .filter(|function| function.is_extern)
        {
            let (params, results) = wasm_signature(&function.sig.params, &function.sig.ret.inner)?;
            types.ty().function(params, results);
            imports.import(
                "noctivue.host",
                &function.name,
                EntityType::Function(type_index),
            );
            type_index += 1;
        }

        for import in RuntimeImport::ALL {
            if !required_imports.contains(&import) {
                continue;
            }
            let (params, results) = import.signature();
            types.ty().function(params, results);
            imports.import(
                import.module(),
                import.name(),
                EntityType::Function(type_index),
            );
            type_index += 1;
        }

        for function in module
            .functions
            .iter()
            .filter(|function| !function.is_extern)
        {
            let (params, results) = wasm_signature(&function.sig.params, &function.sig.ret.inner)?;
            types.ty().function(params, results);
            functions.function(type_index);
            type_index += 1;
            if function.name == "main" || function.is_exported {
                exports.export(
                    &function.name,
                    ExportKind::Func,
                    function_indices[&function.id],
                );
            }

            let body = WasmFunctionEmitter::new(
                function,
                module,
                &function_indices,
                &host_functions,
                &static_data,
            )?
            .emit()?;
            code.function(&body);
        }

        let minimum_pages = (u64::from(static_data.heap_base).div_ceil(65_536)).max(1);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: minimum_pages,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: false,
                shared: false,
            },
            &ConstExpr::i32_const(static_data.heap_base as i32),
        );
        exports.export("memory", ExportKind::Memory, 0);
        exports.export("__heap_base", ExportKind::Global, 0);

        let mut wasm = Module::new();
        wasm.section(&types);
        if !imports.is_empty() {
            wasm.section(&imports);
        }
        wasm.section(&functions);
        wasm.section(&memories);
        wasm.section(&globals);
        wasm.section(&exports);
        wasm.section(&code);
        if !static_data.bytes.is_empty() {
            let mut data = DataSection::new();
            data.active(
                0,
                &ConstExpr::i32_const(STATIC_DATA_BASE as i32),
                static_data.bytes.clone(),
            );
            wasm.section(&data);
        }

        Ok(BackendArtifact {
            format: ArtifactFormat::WasmModule,
            target,
            bytes: wasm.finish(),
        })
    }
}

fn wasm_signature(
    params: &[NirTy],
    ret: &Ty,
) -> Result<(Vec<ValType>, Vec<ValType>), BackendError> {
    let params = params
        .iter()
        .map(|ty| wasm_val_type(&ty.inner))
        .collect::<Result<Vec<_>, _>>()?;
    let results = match wasm_val_type(ret) {
        Ok(ty) => vec![ty],
        Err(_) if matches!(ret, Ty::Unit) => Vec::new(),
        Err(error) => return Err(error),
    };
    Ok((params, results))
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum RuntimeImport {
    Alloc,
    ConcatUtf8,
    FromI64,
    FromF64,
    FromBool,
    FromChar,
    WriteUtf8,
    WriteI64,
    WriteF64,
    WriteBool,
    WriteChar,
}

impl RuntimeImport {
    const ALL: [Self; 11] = [
        Self::Alloc,
        Self::ConcatUtf8,
        Self::FromI64,
        Self::FromF64,
        Self::FromBool,
        Self::FromChar,
        Self::WriteUtf8,
        Self::WriteI64,
        Self::WriteF64,
        Self::WriteBool,
        Self::WriteChar,
    ];

    fn module(self) -> &'static str {
        match self {
            Self::Alloc => "noctivue:memory",
            Self::ConcatUtf8 | Self::FromI64 | Self::FromF64 | Self::FromBool | Self::FromChar => {
                "noctivue:string"
            }
            Self::WriteUtf8
            | Self::WriteI64
            | Self::WriteF64
            | Self::WriteBool
            | Self::WriteChar => "noctivue:io",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Alloc => "alloc",
            Self::ConcatUtf8 => "concat_utf8",
            Self::FromI64 => "from_i64",
            Self::FromF64 => "from_f64",
            Self::FromBool => "from_bool",
            Self::FromChar => "from_char",
            Self::WriteUtf8 => "write_utf8",
            Self::WriteI64 => "write_i64",
            Self::WriteF64 => "write_f64",
            Self::WriteBool => "write_bool",
            Self::WriteChar => "write_char",
        }
    }

    fn signature(self) -> (Vec<ValType>, Vec<ValType>) {
        match self {
            Self::Alloc => (vec![ValType::I32, ValType::I32], vec![ValType::I32]),
            Self::ConcatUtf8 => (vec![ValType::I32, ValType::I32], vec![ValType::I32]),
            Self::FromI64 => (vec![ValType::I64, ValType::I32], vec![ValType::I32]),
            Self::FromF64 => (vec![ValType::F64], vec![ValType::I32]),
            Self::FromBool | Self::FromChar => (vec![ValType::I32], vec![ValType::I32]),
            Self::WriteUtf8 => (vec![ValType::I32, ValType::I32, ValType::I32], Vec::new()),
            Self::WriteI64 => (vec![ValType::I64, ValType::I32, ValType::I32], Vec::new()),
            Self::WriteF64 => (vec![ValType::F64, ValType::I32], Vec::new()),
            Self::WriteBool | Self::WriteChar => (vec![ValType::I32, ValType::I32], Vec::new()),
        }
    }
}

#[derive(Default)]
struct HostFunctionIndices {
    alloc: Option<u32>,
    concat_utf8: Option<u32>,
    from_i64: Option<u32>,
    from_f64: Option<u32>,
    from_bool: Option<u32>,
    from_char: Option<u32>,
    write_utf8: Option<u32>,
    write_i64: Option<u32>,
    write_f64: Option<u32>,
    write_bool: Option<u32>,
    write_char: Option<u32>,
}

impl HostFunctionIndices {
    fn set(&mut self, import: RuntimeImport, index: u32) {
        match import {
            RuntimeImport::Alloc => self.alloc = Some(index),
            RuntimeImport::ConcatUtf8 => self.concat_utf8 = Some(index),
            RuntimeImport::FromI64 => self.from_i64 = Some(index),
            RuntimeImport::FromF64 => self.from_f64 = Some(index),
            RuntimeImport::FromBool => self.from_bool = Some(index),
            RuntimeImport::FromChar => self.from_char = Some(index),
            RuntimeImport::WriteUtf8 => self.write_utf8 = Some(index),
            RuntimeImport::WriteI64 => self.write_i64 = Some(index),
            RuntimeImport::WriteF64 => self.write_f64 = Some(index),
            RuntimeImport::WriteBool => self.write_bool = Some(index),
            RuntimeImport::WriteChar => self.write_char = Some(index),
        }
    }
}

struct StaticData {
    bytes: Vec<u8>,
    string_descriptors: HashMap<(FuncId, ValueId), u32>,
    heap_base: u32,
}

impl StaticData {
    fn collect(module: &NirModule) -> Result<Self, BackendError> {
        let mut bytes = Vec::new();
        let mut string_descriptors = HashMap::new();
        for function in &module.functions {
            for block in &function.blocks {
                for instruction in &block.instrs {
                    let Instr::Const {
                        dst,
                        value: ConstValue::String(value),
                        ..
                    } = instruction
                    else {
                        continue;
                    };
                    let data_offset = align_up(STATIC_DATA_BASE + bytes.len() as u32, 4)?;
                    bytes.resize((data_offset - STATIC_DATA_BASE) as usize, 0);
                    let data = value.as_bytes();
                    let data_len = u32::try_from(data.len())
                        .map_err(|_| wasm_error("string literal exceeds wasm32 memory"))?;
                    let data_end = data_offset.checked_add(data_len).ok_or_else(|| {
                        wasm_error("WASM static data exceeds wasm32 address space")
                    })?;
                    let descriptor_offset = align_up(data_end, 4)?;
                    bytes.extend_from_slice(data);
                    bytes.resize((descriptor_offset - STATIC_DATA_BASE) as usize, 0);
                    bytes.extend_from_slice(&data_offset.to_le_bytes());
                    bytes.extend_from_slice(&data_len.to_le_bytes());
                    string_descriptors.insert((function.id, *dst), descriptor_offset);
                }
            }
        }
        let heap_base = align_up(STATIC_DATA_BASE + bytes.len() as u32, AGGREGATE_SLOT_SIZE)?;
        Ok(Self {
            bytes,
            string_descriptors,
            heap_base,
        })
    }
}

fn align_up(value: u32, alignment: u32) -> Result<u32, BackendError> {
    value
        .checked_add(alignment - 1)
        .map(|value| value & !(alignment - 1))
        .ok_or_else(|| wasm_error("WASM static data exceeds wasm32 address space"))
}

fn required_runtime_imports(module: &NirModule) -> Result<HashSet<RuntimeImport>, BackendError> {
    let mut imports = HashSet::new();
    for function in module
        .functions
        .iter()
        .filter(|function| !function.is_extern)
    {
        let types = collect_value_types(function)?;
        for block in &function.blocks {
            for instruction in &block.instrs {
                match instruction {
                    Instr::StructNew { .. }
                    | Instr::FieldSet { .. }
                    | Instr::EnumNew { .. }
                    | Instr::OptionNone { .. }
                    | Instr::OptionSome { .. }
                    | Instr::ResultOk { .. }
                    | Instr::ResultErr { .. }
                    | Instr::ListAppend { .. } => {
                        imports.insert(RuntimeImport::Alloc);
                    }
                    Instr::Add { ty, .. } if matches!(ty.inner, Ty::String) => {
                        imports.insert(RuntimeImport::ConcatUtf8);
                    }
                    Instr::ToString { from_ty, .. } => {
                        if matches!(from_ty, Ty::String) {
                            continue;
                        }
                        let import = match from_ty {
                            ty if ty.is_integer() => RuntimeImport::FromI64,
                            ty if ty.is_float() => RuntimeImport::FromF64,
                            Ty::Bool => RuntimeImport::FromBool,
                            Ty::Char => RuntimeImport::FromChar,
                            other => {
                                return Err(wasm_error(format!(
                                    "WASM string conversion does not support `{other}`"
                                )))
                            }
                        };
                        imports.insert(import);
                    }
                    Instr::Print { val, .. } => match types.get(val) {
                        Some(Ty::String) => {
                            imports.insert(RuntimeImport::WriteUtf8);
                        }
                        Some(ty) if ty.is_integer() => {
                            imports.insert(RuntimeImport::WriteI64);
                        }
                        Some(ty) if ty.is_float() => {
                            imports.insert(RuntimeImport::WriteF64);
                        }
                        Some(Ty::Bool) => {
                            imports.insert(RuntimeImport::WriteBool);
                        }
                        Some(Ty::Char) => {
                            imports.insert(RuntimeImport::WriteChar);
                        }
                        Some(ty) => {
                            return Err(wasm_error(format!(
                                "WASM host printing does not support `{ty}`"
                            )))
                        }
                        None => {
                            return Err(wasm_error(format!(
                                "cannot infer printed value type {val} in `{}`",
                                function.name
                            )))
                        }
                    },
                    _ => {}
                }
            }
        }
    }
    Ok(imports)
}

pub fn support_issue(module: &NirModule) -> Option<String> {
    let main_count = module
        .functions
        .iter()
        .filter(|function| function.name == "main")
        .count();
    if main_count != 1 {
        return Some("module must define exactly one `main` function".to_string());
    }

    for function in &module.functions {
        if function.sig.mode != Mode::Native {
            return Some(format!(
                "function `{}` uses managed mode, which the WASM backend does not support",
                function.name
            ));
        }
        if function.sig.params.iter().any(|ty| ty.mode != Mode::Native)
            || function.sig.ret.mode != Mode::Native
        {
            return Some(format!(
                "function `{}` contains a managed-mode signature type",
                function.name
            ));
        }
        for ty in &function.sig.params {
            if wasm_val_type(&ty.inner).is_err() {
                return Some(format!(
                    "function `{}` has unsupported WASM signature type `{ty}`",
                    function.name,
                    ty = ty.inner
                ));
            }
        }
        if !matches!(function.sig.ret.inner, Ty::Unit)
            && wasm_val_type(&function.sig.ret.inner).is_err()
        {
            return Some(format!(
                "function `{}` has unsupported WASM return type `{}`",
                function.name, function.sig.ret.inner
            ));
        }
        if function.name == "main" && !function.sig.params.is_empty() {
            return Some("WASM `main` cannot have parameters".to_string());
        }
        if function.is_extern {
            continue;
        }
        let value_types = match collect_value_types(function) {
            Ok(types) => types,
            Err(error) => return Some(error.message),
        };

        for block in &function.blocks {
            for instruction in block.instrs.iter().chain(block.terminator.iter()) {
                if let Some(ty) = instruction_nir_type(instruction) {
                    if ty.mode != Mode::Native {
                        return Some(format!(
                            "function `{}` contains a managed-mode value",
                            function.name
                        ));
                    }
                }
                if let Instr::ListIndex { src, .. } = instruction {
                    if matches!(value_types.get(src), Some(Ty::String)) {
                        return Some(
                            "WASM string indexing is not supported; string indices are Unicode scalar indices"
                                .to_string(),
                        );
                    }
                }
                if let Instr::ICmp { lhs, .. } = instruction {
                    if let Some(
                        ty @ (Ty::Named(_, _)
                        | Ty::Option(_)
                        | Ty::Result(_, _)
                        | Ty::List(_)
                        | Ty::Tuple(_)),
                    ) = value_types.get(lhs)
                    {
                        return Some(format!(
                            "function `{}` uses WASM equality on aggregate type `{ty}`; handle identity is not value equality",
                            function.name
                        ));
                    }
                }
                if !is_supported_instruction(instruction) {
                    return Some(format!(
                        "instruction `{instruction}` in function `{}` is not supported by the WASM backend",
                        function.name
                    ));
                }
            }
        }

        if function.blocks.is_empty() {
            return Some(format!("function `{}` has no basic blocks", function.name));
        }
        if function.blocks[0].params.len() != function.sig.params.len() {
            return Some(format!(
                "entry block of `{}` has {} parameters but its signature has {}",
                function.name,
                function.blocks[0].params.len(),
                function.sig.params.len()
            ));
        }
        if function
            .blocks
            .iter()
            .skip(1)
            .any(|block| !block.params.is_empty())
        {
            return Some(format!(
                "non-entry block parameters in `{}` are unsupported; use NIR Phi instructions",
                function.name
            ));
        }
        for block in &function.blocks {
            for (value, ty) in &block.params {
                if ty.mode != Mode::Native || wasm_val_type(&ty.inner).is_err() {
                    return Some(format!(
                        "block parameter {value} in `{}` has unsupported type `{}`",
                        function.name, ty.inner
                    ));
                }
            }
        }
    }
    None
}

fn support_issue_span(module: &NirModule, issue: &str) -> Option<crate::diagnostics::Span> {
    for function in &module.functions {
        for instruction in function
            .blocks
            .iter()
            .flat_map(|block| block.instrs.iter().chain(block.terminator.iter()))
        {
            let expected = format!(
                "instruction `{instruction}` in function `{}` is not supported by the WASM backend",
                function.name
            );
            if issue == expected {
                return function.span_for_instr(instruction).cloned();
            }
        }
    }
    module
        .functions
        .iter()
        .find(|function| {
            issue.contains(&format!("function `{}`", function.name))
                || (function.name == "main" && issue.contains("`main`"))
        })
        .and_then(|function| function.first_source_span().cloned())
}

fn wasm_target(options: &BackendOptions) -> Result<String, BackendError> {
    let target = match &options.target {
        TargetSpec::Host => "wasm32-unknown-unknown".to_string(),
        TargetSpec::Triple(target) => target.clone(),
    };
    let triple = target
        .parse::<target_lexicon::Triple>()
        .map_err(|error| wasm_error(format!("invalid target triple `{target}`: {error}")))?;
    if triple.architecture.to_string() != "wasm32" {
        return Err(wasm_error(format!(
            "only wasm32 targets are supported, not `{triple}`"
        )));
    }
    Ok(triple.to_string())
}

fn wasm_val_type(ty: &Ty) -> Result<ValType, BackendError> {
    match ty {
        Ty::Int8
        | Ty::Int16
        | Ty::Int32
        | Ty::UInt8
        | Ty::UInt16
        | Ty::UInt32
        | Ty::Bool
        | Ty::Char => Ok(ValType::I32),
        Ty::Int | Ty::UInt => Ok(ValType::I64),
        Ty::Float32 => Ok(ValType::F32),
        Ty::Float => Ok(ValType::F64),
        Ty::Pointer(_, _) | Ty::Reference(_, _) => Err(wasm_error(format!(
            "native pointer/reference type `{ty}` is not a WASM linear-memory handle"
        ))),
        Ty::Named(name, _) if name == "Ptr" || name == "CFunction" => Err(wasm_error(format!(
            "native pointer or function type `{ty}` is not a WASM linear-memory handle"
        ))),
        Ty::String
        | Ty::Named(_, _)
        | Ty::Option(_)
        | Ty::Result(_, _)
        | Ty::List(_)
        | Ty::Tuple(_) => Ok(ValType::I32),
        _ => Err(wasm_error(format!(
            "type `{ty}` has no supported WebAssembly numeric representation"
        ))),
    }
}

fn wasm_error(message: impl Into<String>) -> BackendError {
    BackendError::new("wasm", message)
}

fn instruction_nir_type(instruction: &Instr) -> Option<&NirTy> {
    match instruction {
        Instr::Const { ty, .. }
        | Instr::Add { ty, .. }
        | Instr::Sub { ty, .. }
        | Instr::Mul { ty, .. }
        | Instr::Div { ty, .. }
        | Instr::Rem { ty, .. }
        | Instr::Neg { ty, .. }
        | Instr::BitNot { ty, .. }
        | Instr::Bitwise { ty, .. }
        | Instr::Cast { to_ty: ty, .. }
        | Instr::Call { ret_ty: ty, .. }
        | Instr::RawAlloc { ty, .. }
        | Instr::RawRealloc { ty, .. }
        | Instr::ByteBuffer { ty, .. }
        | Instr::Phi { ty, .. } => Some(ty),
        Instr::StructNew { ty, .. }
        | Instr::FieldGet { ty, .. }
        | Instr::ListIndex { ty, .. }
        | Instr::EnumPayload { ty, .. }
        | Instr::EnumNew { ty, .. }
        | Instr::OptionSome { ty, .. }
        | Instr::OptionNone { ty, .. }
        | Instr::ResultOk { ty, .. }
        | Instr::ResultErr { ty, .. } => Some(ty),
        Instr::ListAppend { element_ty, .. } => Some(element_ty),
        _ => None,
    }
}

fn is_supported_instruction(instruction: &Instr) -> bool {
    matches!(
        instruction,
        Instr::Const { .. }
            | Instr::LayoutOf { .. }
            | Instr::Add { .. }
            | Instr::Sub { .. }
            | Instr::Mul { .. }
            | Instr::Div { .. }
            | Instr::Rem { .. }
            | Instr::Neg { .. }
            | Instr::BitNot { .. }
            | Instr::Bitwise { .. }
            | Instr::Cast { .. }
            | Instr::Not { .. }
            | Instr::ICmp { .. }
            | Instr::FCmp { .. }
            | Instr::Move { .. }
            | Instr::Call { .. }
            | Instr::StructNew { .. }
            | Instr::FieldGet { .. }
            | Instr::FieldSet { .. }
            | Instr::ListLen { .. }
            | Instr::ListIndex { .. }
            | Instr::ListAppend { .. }
            | Instr::EnumTag { .. }
            | Instr::EnumPayload { .. }
            | Instr::EnumNew { .. }
            | Instr::OptionSome { .. }
            | Instr::OptionNone { .. }
            | Instr::ResultOk { .. }
            | Instr::ResultErr { .. }
            | Instr::ToString { .. }
            | Instr::Print { .. }
            | Instr::Phi { .. }
            | Instr::Branch { .. }
            | Instr::CondBranch { .. }
            | Instr::Switch { .. }
            | Instr::Return { .. }
            | Instr::EarlyReturn { .. }
            | Instr::Unreachable
    )
}

struct WasmFunctionEmitter<'a> {
    function: &'a NirFunction,
    module: &'a NirModule,
    function_indices: &'a HashMap<FuncId, u32>,
    host_functions: &'a HostFunctionIndices,
    static_data: &'a StaticData,
    value_types: HashMap<ValueId, Ty>,
    value_locals: HashMap<ValueId, u32>,
    edge_temps: HashMap<(BlockId, BlockId, ValueId), u32>,
    string_eq_locals: Option<[u32; 5]>,
    list_scratch_local: Option<u32>,
    pc_local: u32,
    locals: Vec<ValType>,
    blocks: HashMap<BlockId, &'a Block>,
}

impl<'a> WasmFunctionEmitter<'a> {
    fn new(
        function: &'a NirFunction,
        module: &'a NirModule,
        function_indices: &'a HashMap<FuncId, u32>,
        host_functions: &'a HostFunctionIndices,
        static_data: &'a StaticData,
    ) -> Result<Self, BackendError> {
        let value_types = collect_value_types(function)?;
        let mut ids: Vec<_> = value_types.keys().copied().collect();
        ids.sort_by_key(|value| value.0);
        let param_count = function.sig.params.len() as u32;
        let mut value_locals = HashMap::new();
        let mut locals = Vec::new();
        for value in ids {
            let ty = &value_types[&value];
            if matches!(ty, Ty::Unit) {
                continue;
            }
            value_locals.insert(value, param_count + locals.len() as u32);
            locals.push(wasm_val_type(ty).map_err(|error| {
                wasm_error(format!(
                    "value {value} in `{}` has unsupported type `{ty}`: {}",
                    function.name, error.message
                ))
            })?);
        }
        let pc_local = param_count + locals.len() as u32;
        locals.push(ValType::I32);
        let needs_string_eq = function.blocks.iter().any(|block| {
            block.instrs.iter().any(|instruction| {
                matches!(
                    instruction,
                    Instr::ICmp { lhs, .. } if matches!(value_types.get(lhs), Some(Ty::String))
                )
            })
        });
        let string_eq_locals = if needs_string_eq {
            let first_local = param_count + locals.len() as u32;
            locals.extend([ValType::I32; 5]);
            Some(std::array::from_fn(|index| first_local + index as u32))
        } else {
            None
        };
        let needs_list_append = function.blocks.iter().any(|block| {
            block
                .instrs
                .iter()
                .any(|instruction| matches!(instruction, Instr::ListAppend { .. }))
        });
        let list_scratch_local = if needs_list_append {
            let local = param_count + locals.len() as u32;
            locals.push(ValType::I32);
            Some(local)
        } else {
            None
        };

        let blocks: HashMap<_, _> = function
            .blocks
            .iter()
            .map(|block| (block.id, block))
            .collect();
        let mut emitter = Self {
            function,
            module,
            function_indices,
            host_functions,
            static_data,
            value_types,
            value_locals,
            edge_temps: HashMap::new(),
            string_eq_locals,
            list_scratch_local,
            pc_local,
            locals,
            blocks,
        };
        emitter.validate_cfg()?;
        emitter.allocate_edge_temps(param_count)?;
        Ok(emitter)
    }

    fn emit(self) -> Result<Function, BackendError> {
        let mut body = Function::new_with_locals_types(self.locals.iter().copied());
        let entry = &self.function.blocks[0];
        for (index, (value, _)) in entry.params.iter().enumerate() {
            body.instruction(&Instruction::LocalGet(index as u32));
            match self.value_type(*value)? {
                Ty::Int8 | Ty::UInt8 | Ty::Int16 | Ty::UInt16 => {
                    self.normalize_integer(&mut body, self.value_type(*value)?)?;
                }
                Ty::Bool => {
                    body.instruction(&Instruction::I32Eqz);
                    body.instruction(&Instruction::I32Eqz);
                }
                _ => {}
            }
            self.local_set(&mut body, *value)?;
        }
        body.instruction(&Instruction::I32Const(entry.id.0 as i32));
        body.instruction(&Instruction::LocalSet(self.pc_local));
        body.instruction(&Instruction::Loop(BlockType::Empty));
        for block in &self.function.blocks {
            body.instruction(&Instruction::LocalGet(self.pc_local));
            body.instruction(&Instruction::I32Const(block.id.0 as i32));
            body.instruction(&Instruction::I32Eq);
            body.instruction(&Instruction::If(BlockType::Empty));
            for instruction in &block.instrs {
                if !matches!(instruction, Instr::Phi { .. }) {
                    self.emit_instruction(&mut body, instruction)?;
                }
            }
            self.emit_terminator(
                &mut body,
                block.id,
                block.terminator.as_ref().ok_or_else(|| {
                    wasm_error(format!(
                        "block {} in `{}` has no terminator",
                        block.id, self.function.name
                    ))
                })?,
            )?;
            body.instruction(&Instruction::End);
        }
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        Ok(body)
    }

    fn validate_cfg(&self) -> Result<(), BackendError> {
        let entry = self.function.blocks[0].id;
        let mut predecessors: HashMap<BlockId, HashSet<BlockId>> = HashMap::new();
        for block in &self.function.blocks {
            let term = block.terminator.as_ref().ok_or_else(|| {
                wasm_error(format!(
                    "block {} in `{}` has no terminator",
                    block.id, self.function.name
                ))
            })?;
            for target in successor_blocks(term) {
                if !self.blocks.contains_key(&target) {
                    return Err(wasm_error(format!(
                        "block {} in `{}` branches to missing block {target}",
                        block.id, self.function.name
                    )));
                }
                predecessors.entry(target).or_default().insert(block.id);
            }
            let mut saw_non_phi = false;
            for instruction in &block.instrs {
                if matches!(instruction, Instr::Phi { .. }) {
                    if saw_non_phi || block.id == entry {
                        return Err(wasm_error(format!(
                            "Phi in block {} of `{}` must be block-leading and outside the entry block",
                            block.id, self.function.name
                        )));
                    }
                } else {
                    saw_non_phi = true;
                }
            }
        }
        for block in &self.function.blocks {
            let preds = predecessors.get(&block.id).cloned().unwrap_or_default();
            for instruction in block
                .instrs
                .iter()
                .take_while(|instruction| matches!(instruction, Instr::Phi { .. }))
            {
                let Instr::Phi { dst, incoming, ty } = instruction else {
                    unreachable!()
                };
                if incoming.len() != preds.len()
                    || incoming.iter().any(|(_, pred)| !preds.contains(pred))
                {
                    return Err(wasm_error(format!(
                        "Phi {dst} in block {} of `{}` does not have one input per predecessor",
                        block.id, self.function.name
                    )));
                }
                let inferred_ty = self.value_types.get(dst).ok_or_else(|| {
                    wasm_error(format!(
                        "Phi {dst} in `{}` has no inferred type",
                        self.function.name
                    ))
                })?;
                if !matches!(ty.inner, Ty::Unknown) && inferred_ty != &ty.inner {
                    return Err(wasm_error(format!(
                        "Phi {dst} in `{}` has an inconsistent result type",
                        self.function.name
                    )));
                }
                for (value, _) in incoming {
                    if self
                        .value_types
                        .get(value)
                        .and_then(|value_ty| merge_phi_types(value_ty, inferred_ty))
                        .as_ref()
                        != Some(inferred_ty)
                    {
                        let incoming_types = incoming
                            .iter()
                            .map(|(value, predecessor)| {
                                format!(
                                    "{value} from {predecessor}: {:?}",
                                    self.value_types.get(value)
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(wasm_error(format!(
                            "Phi {dst} in `{}` merges incompatible value types ({incoming_types})",
                            self.function.name,
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn allocate_edge_temps(&mut self, param_count: u32) -> Result<(), BackendError> {
        let mut next_local = param_count + self.locals.len() as u32;
        for block in &self.function.blocks {
            let phis: Vec<_> = block
                .instrs
                .iter()
                .take_while(|instruction| matches!(instruction, Instr::Phi { .. }))
                .collect();
            for phi in phis {
                let Instr::Phi { dst, ty, incoming } = phi else {
                    unreachable!()
                };
                let resolved_ty = self.value_type(*dst)?;
                if matches!(resolved_ty, Ty::Unit) {
                    continue;
                }
                let wasm_type = wasm_val_type(resolved_ty).map_err(|error| {
                    wasm_error(format!(
                        "Phi {dst} in `{}` has unsupported type `{resolved_ty}`: {}",
                        self.function.name, error.message
                    ))
                })?;
                for (_, predecessor) in incoming {
                    self.edge_temps
                        .insert((*predecessor, block.id, *dst), next_local);
                    self.locals.push(wasm_type);
                    next_local += 1;
                }
            }
        }
        Ok(())
    }

    fn emit_instruction(
        &self,
        body: &mut Function,
        instruction: &Instr,
    ) -> Result<(), BackendError> {
        match instruction {
            Instr::Const { dst, value, ty } => self.emit_constant(body, *dst, value, &ty.inner),
            Instr::Move { dst, src } => {
                if let Some(local) = self.value_locals.get(dst) {
                    self.local_get(body, *src)?;
                    body.instruction(&Instruction::LocalSet(*local));
                }
                Ok(())
            }
            Instr::LayoutOf { dst, ty, alignment } => {
                let (size, align) =
                    crate::nir::layout::type_layout(ty, &self.module.struct_fields, 4).ok_or_else(
                        || wasm_error(format!("layout is unavailable for type `{ty}`")),
                    )?;
                body.instruction(&Instruction::I64Const(if *alignment {
                    align as i64
                } else {
                    size as i64
                }));
                self.local_set(body, *dst)
            }
            Instr::Add { lhs, rhs, ty, dst } if matches!(ty.inner, Ty::String) => {
                let import = self.host_functions.concat_utf8.ok_or_else(|| {
                    wasm_error("missing `noctivue:string.concat_utf8` host import")
                })?;
                self.local_get(body, *lhs)?;
                self.local_get(body, *rhs)?;
                body.instruction(&Instruction::Call(import));
                self.local_set(body, *dst)
            }
            Instr::Add { dst, lhs, rhs, ty }
            | Instr::Sub { dst, lhs, rhs, ty }
            | Instr::Mul { dst, lhs, rhs, ty }
            | Instr::Div { dst, lhs, rhs, ty }
            | Instr::Rem { dst, lhs, rhs, ty } => {
                self.emit_binary(body, *dst, *lhs, *rhs, &ty.inner, instruction)
            }
            Instr::Neg { dst, src, ty } => {
                match &ty.inner {
                    Ty::Float32 => {
                        self.local_get(body, *src)?;
                        body.instruction(&Instruction::F32Neg);
                    }
                    Ty::Float => {
                        self.local_get(body, *src)?;
                        body.instruction(&Instruction::F64Neg);
                    }
                    ty if ty.is_integer() => {
                        let wasm_ty = wasm_val_type(ty)?;
                        match wasm_ty {
                            ValType::I32 => {
                                body.instruction(&Instruction::I32Const(0));
                                self.local_get(body, *src)?;
                                body.instruction(&Instruction::I32Sub);
                            }
                            ValType::I64 => {
                                body.instruction(&Instruction::I64Const(0));
                                self.local_get(body, *src)?;
                                body.instruction(&Instruction::I64Sub);
                            }
                            _ => unreachable!(),
                        };
                        self.normalize_integer(body, ty)?;
                    }
                    other => {
                        return Err(wasm_error(format!("Neg does not support type `{other}`")))
                    }
                };
                self.local_set(body, *dst)
            }
            Instr::Not { dst, src } => {
                let ty = self.value_type(*src)?;
                self.local_get(body, *src)?;
                match ty {
                    Ty::Bool => {
                        body.instruction(&Instruction::I32Eqz);
                    }
                    ty if ty.is_integer() => match wasm_val_type(ty)? {
                        ValType::I32 => {
                            body.instruction(&Instruction::I32Const(-1));
                            body.instruction(&Instruction::I32Xor);
                            self.normalize_integer(body, ty)?;
                        }
                        ValType::I64 => {
                            body.instruction(&Instruction::I64Const(-1));
                            body.instruction(&Instruction::I64Xor);
                        }
                        _ => unreachable!(),
                    },
                    other => {
                        return Err(wasm_error(format!("Not does not support type `{other}`")))
                    }
                }
                self.local_set(body, *dst)
            }
            Instr::BitNot { dst, src, ty } => {
                self.local_get(body, *src)?;
                match wasm_val_type(&ty.inner)? {
                    ValType::I32 => {
                        body.instruction(&Instruction::I32Const(-1));
                        body.instruction(&Instruction::I32Xor);
                    }
                    ValType::I64 => {
                        body.instruction(&Instruction::I64Const(-1));
                        body.instruction(&Instruction::I64Xor);
                    }
                    _ => {
                        return Err(wasm_error(format!(
                            "BitNot does not support `{}`",
                            ty.inner
                        )))
                    }
                }
                self.normalize_integer(body, &ty.inner)?;
                self.local_set(body, *dst)
            }
            Instr::Bitwise {
                dst,
                op,
                lhs,
                rhs,
                ty,
            } => self.emit_bitwise(body, *dst, *lhs, *rhs, *op, &ty.inner),
            Instr::Cast {
                dst,
                src,
                from_ty,
                to_ty,
            } => self.emit_cast(body, *dst, *src, &from_ty.inner, &to_ty.inner),
            Instr::ICmp { dst, op, lhs, rhs } => {
                let ty = self.value_type(*lhs)?;
                if matches!(ty, Ty::String) {
                    self.emit_string_compare(body, *dst, *lhs, *rhs, *op)
                } else {
                    self.local_get(body, *lhs)?;
                    self.local_get(body, *rhs)?;
                    let signed = ty.is_signed_integer();
                    let instruction = match (wasm_val_type(ty)?, op) {
                        (ValType::I32, CmpOp::Eq) => Instruction::I32Eq,
                        (ValType::I32, CmpOp::Ne) => Instruction::I32Ne,
                        (ValType::I32, CmpOp::Lt) if signed => Instruction::I32LtS,
                        (ValType::I32, CmpOp::Lt) => Instruction::I32LtU,
                        (ValType::I32, CmpOp::Le) if signed => Instruction::I32LeS,
                        (ValType::I32, CmpOp::Le) => Instruction::I32LeU,
                        (ValType::I32, CmpOp::Gt) if signed => Instruction::I32GtS,
                        (ValType::I32, CmpOp::Gt) => Instruction::I32GtU,
                        (ValType::I32, CmpOp::Ge) if signed => Instruction::I32GeS,
                        (ValType::I32, CmpOp::Ge) => Instruction::I32GeU,
                        (ValType::I64, CmpOp::Eq) => Instruction::I64Eq,
                        (ValType::I64, CmpOp::Ne) => Instruction::I64Ne,
                        (ValType::I64, CmpOp::Lt) if signed => Instruction::I64LtS,
                        (ValType::I64, CmpOp::Lt) => Instruction::I64LtU,
                        (ValType::I64, CmpOp::Le) if signed => Instruction::I64LeS,
                        (ValType::I64, CmpOp::Le) => Instruction::I64LeU,
                        (ValType::I64, CmpOp::Gt) if signed => Instruction::I64GtS,
                        (ValType::I64, CmpOp::Gt) => Instruction::I64GtU,
                        (ValType::I64, CmpOp::Ge) if signed => Instruction::I64GeS,
                        (ValType::I64, CmpOp::Ge) => Instruction::I64GeU,
                        _ => return Err(wasm_error(format!("ICmp does not support `{ty}`"))),
                    };
                    body.instruction(&instruction);
                    self.local_set(body, *dst)
                }
            }
            Instr::FCmp { dst, op, lhs, rhs } => {
                let ty = self.value_type(*lhs)?;
                self.local_get(body, *lhs)?;
                self.local_get(body, *rhs)?;
                let instruction = match (wasm_val_type(ty)?, op) {
                    (ValType::F32, CmpOp::Eq) => Instruction::F32Eq,
                    (ValType::F32, CmpOp::Ne) => Instruction::F32Ne,
                    (ValType::F32, CmpOp::Lt) => Instruction::F32Lt,
                    (ValType::F32, CmpOp::Le) => Instruction::F32Le,
                    (ValType::F32, CmpOp::Gt) => Instruction::F32Gt,
                    (ValType::F32, CmpOp::Ge) => Instruction::F32Ge,
                    (ValType::F64, CmpOp::Eq) => Instruction::F64Eq,
                    (ValType::F64, CmpOp::Ne) => Instruction::F64Ne,
                    (ValType::F64, CmpOp::Lt) => Instruction::F64Lt,
                    (ValType::F64, CmpOp::Le) => Instruction::F64Le,
                    (ValType::F64, CmpOp::Gt) => Instruction::F64Gt,
                    (ValType::F64, CmpOp::Ge) => Instruction::F64Ge,
                    _ => return Err(wasm_error(format!("FCmp does not support `{ty}`"))),
                };
                body.instruction(&instruction);
                self.local_set(body, *dst)
            }
            Instr::Call {
                dst, func, args, ..
            } => {
                for arg in args {
                    self.local_get(body, *arg)?;
                }
                let index = self.function_indices.get(func).ok_or_else(|| {
                    wasm_error(format!(
                        "call in `{}` references unknown function {func}",
                        self.function.name
                    ))
                })?;
                body.instruction(&Instruction::Call(*index));
                if !matches!(self.value_type(*dst)?, Ty::Unit) {
                    self.local_set(body, *dst)?;
                }
                Ok(())
            }
            Instr::StructNew {
                dst,
                fields,
                field_names,
                ty,
            } => self.emit_struct_new(body, *dst, fields, field_names, &ty.inner),
            Instr::FieldGet {
                dst,
                obj,
                field,
                ty,
            } => self.emit_field_get(body, *dst, *obj, field, &ty.inner),
            Instr::FieldSet {
                dst,
                obj,
                field,
                val,
            } => self.emit_field_set(body, *dst, *obj, field, *val),
            Instr::ListLen { dst, src } => self.emit_list_len(body, *dst, *src),
            Instr::ListAppend {
                dst,
                src,
                value,
                element_ty,
            } => self.emit_list_append(body, *dst, *src, *value, &element_ty.inner),
            Instr::ListIndex {
                dst,
                src,
                index,
                ty,
            } => self.emit_list_index(body, *dst, *src, *index, &ty.inner),
            Instr::EnumTag { dst, src } => self.emit_enum_tag(body, *dst, *src),
            Instr::EnumPayload {
                dst,
                src,
                index,
                ty,
            } => self.emit_enum_payload(body, *dst, *src, *index, &ty.inner),
            Instr::EnumNew {
                dst, tag, fields, ..
            } => self.emit_enum_new(body, *dst, *tag, fields),
            Instr::OptionSome { dst, val, .. } => self.emit_fallible_new(body, *dst, 1, &[*val]),
            Instr::OptionNone { dst, .. } => self.emit_fallible_new(body, *dst, 0, &[]),
            Instr::ResultOk { dst, val, .. } => self.emit_fallible_new(body, *dst, 0, &[*val]),
            Instr::ResultErr { dst, val, .. } => self.emit_fallible_new(body, *dst, 1, &[*val]),
            Instr::Print { val, newline } => self.emit_print(body, *val, *newline),
            Instr::ToString { dst, src, from_ty } => self.emit_to_string(body, *dst, *src, from_ty),
            Instr::Phi { .. } => Ok(()),
            _ => Err(wasm_error(format!(
                "instruction `{instruction}` is not supported by the WASM backend"
            ))),
        }
    }

    fn emit_string_compare(
        &self,
        body: &mut Function,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        op: CmpOp,
    ) -> Result<(), BackendError> {
        if !matches!(op, CmpOp::Eq | CmpOp::Ne) {
            return Err(wasm_error(format!(
                "string comparison does not support `{op:?}`"
            )));
        }
        let [left_data, right_data, length, index, equal] = self
            .string_eq_locals
            .ok_or_else(|| wasm_error("missing temporary locals for string comparison"))?;

        self.local_get(body, lhs)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::LocalSet(left_data));
        self.local_get(body, rhs)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::LocalSet(right_data));

        self.local_get(body, lhs)?;
        body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
        self.local_get(body, rhs)?;
        body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
        body.instruction(&Instruction::I32Ne);
        body.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::Else);

        self.local_get(body, lhs)?;
        body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
        body.instruction(&Instruction::LocalSet(length));
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::LocalSet(index));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::LocalSet(equal));

        body.instruction(&Instruction::Block(BlockType::Empty));
        body.instruction(&Instruction::Loop(BlockType::Empty));
        body.instruction(&Instruction::LocalGet(index));
        body.instruction(&Instruction::LocalGet(length));
        body.instruction(&Instruction::I32GeU);
        body.instruction(&Instruction::BrIf(1));

        body.instruction(&Instruction::LocalGet(left_data));
        body.instruction(&Instruction::LocalGet(index));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Load8U(memory_arg(0, 0)));
        body.instruction(&Instruction::LocalGet(right_data));
        body.instruction(&Instruction::LocalGet(index));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Load8U(memory_arg(0, 0)));
        body.instruction(&Instruction::I32Ne);
        body.instruction(&Instruction::If(BlockType::Empty));
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::LocalSet(equal));
        body.instruction(&Instruction::Br(2));
        body.instruction(&Instruction::End);

        body.instruction(&Instruction::LocalGet(index));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::LocalSet(index));
        body.instruction(&Instruction::Br(0));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::LocalGet(equal));
        body.instruction(&Instruction::End);

        if op == CmpOp::Ne {
            body.instruction(&Instruction::I32Eqz);
        }
        self.local_set(body, dst)
    }

    fn emit_constant(
        &self,
        body: &mut Function,
        dst: ValueId,
        value: &ConstValue,
        ty: &Ty,
    ) -> Result<(), BackendError> {
        match (value, ty) {
            (
                ConstValue::Int(value),
                Ty::Int8 | Ty::Int16 | Ty::Int32 | Ty::UInt8 | Ty::UInt16 | Ty::UInt32,
            ) => {
                body.instruction(&Instruction::I32Const(*value as i32));
                self.normalize_integer(body, ty)?;
            }
            (ConstValue::Int(value), Ty::Int | Ty::UInt) => {
                body.instruction(&Instruction::I64Const(*value as i64));
            }
            (ConstValue::Float(value), Ty::Float32) => {
                body.instruction(&Instruction::F32Const(Ieee32::new(
                    (*value as f32).to_bits(),
                )));
            }
            (ConstValue::Float(value), Ty::Float) => {
                body.instruction(&Instruction::F64Const(Ieee64::new(value.to_bits())));
            }
            (ConstValue::Bool(value), Ty::Bool) => {
                body.instruction(&Instruction::I32Const(i32::from(*value)));
            }
            (ConstValue::Char(value), Ty::Char) => {
                body.instruction(&Instruction::I32Const(*value as u32 as i32));
            }
            (ConstValue::String(_), Ty::String) => {
                let pointer = self
                    .static_data
                    .string_descriptors
                    .get(&(self.function.id, dst))
                    .ok_or_else(|| wasm_error(format!("missing string data for value {dst}")))?;
                body.instruction(&Instruction::I32Const(*pointer as i32));
            }
            (ConstValue::Unit, Ty::Unit) => return Ok(()),
            (_, _) => {
                return Err(wasm_error(format!(
                    "constant `{value}` does not match WASM type `{ty}`"
                )))
            }
        }
        self.local_set(body, dst)
    }

    fn emit_bitwise(
        &self,
        body: &mut Function,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        op: BitwiseOp,
        ty: &Ty,
    ) -> Result<(), BackendError> {
        let value_type = wasm_val_type(ty)?;
        let (and, or, xor, shl, shr_s, shr_u, mask) = match value_type {
            ValType::I32 => (
                Instruction::I32And,
                Instruction::I32Or,
                Instruction::I32Xor,
                Instruction::I32Shl,
                Instruction::I32ShrS,
                Instruction::I32ShrU,
                (ty.integer_width().unwrap_or(32) - 1) as u32,
            ),
            ValType::I64 => (
                Instruction::I64And,
                Instruction::I64Or,
                Instruction::I64Xor,
                Instruction::I64Shl,
                Instruction::I64ShrS,
                Instruction::I64ShrU,
                (ty.integer_width().unwrap_or(64) - 1) as u32,
            ),
            _ => return Err(wasm_error(format!("Bitwise does not support `{ty}`"))),
        };
        self.local_get(body, lhs)?;
        self.local_get(body, rhs)?;
        let instruction = match op {
            BitwiseOp::And => and,
            BitwiseOp::Or => or,
            BitwiseOp::Xor => xor,
            BitwiseOp::Shl | BitwiseOp::Shr => {
                match value_type {
                    ValType::I32 => {
                        body.instruction(&Instruction::I32Const(mask as i32));
                        body.instruction(&Instruction::I32And);
                    }
                    ValType::I64 => {
                        body.instruction(&Instruction::I64Const(mask as i64));
                        body.instruction(&Instruction::I64And);
                    }
                    _ => unreachable!(),
                }
                match op {
                    BitwiseOp::Shl => shl,
                    BitwiseOp::Shr if ty.is_signed_integer() => shr_s,
                    BitwiseOp::Shr => shr_u,
                    _ => unreachable!(),
                }
            }
        };
        body.instruction(&instruction);
        self.normalize_integer(body, ty)?;
        self.local_set(body, dst)
    }

    fn emit_cast(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
        from: &Ty,
        to: &Ty,
    ) -> Result<(), BackendError> {
        let from_type = wasm_val_type(from)?;
        let to_type = wasm_val_type(to)?;
        self.local_get(body, src)?;
        if from.is_integer() {
            self.normalize_integer(body, from)?;
        }
        match (from_type, to_type) {
            (ValType::I32, ValType::I32) | (ValType::I64, ValType::I64) => {}
            (ValType::I64, ValType::I32) => {
                body.instruction(&Instruction::I32WrapI64);
            }
            (ValType::I32, ValType::I64) => {
                body.instruction(if from.is_signed_integer() {
                    &Instruction::I64ExtendI32S
                } else {
                    &Instruction::I64ExtendI32U
                });
            }
            (ValType::F32, ValType::F64) => {
                body.instruction(&Instruction::F64PromoteF32);
            }
            (ValType::F64, ValType::F32) => {
                body.instruction(&Instruction::F32DemoteF64);
            }
            (ValType::I32, ValType::F32) => {
                body.instruction(if from.is_signed_integer() {
                    &Instruction::F32ConvertI32S
                } else {
                    &Instruction::F32ConvertI32U
                });
            }
            (ValType::I64, ValType::F32) => {
                body.instruction(if from.is_signed_integer() {
                    &Instruction::F32ConvertI64S
                } else {
                    &Instruction::F32ConvertI64U
                });
            }
            (ValType::I32, ValType::F64) => {
                body.instruction(if from.is_signed_integer() {
                    &Instruction::F64ConvertI32S
                } else {
                    &Instruction::F64ConvertI32U
                });
            }
            (ValType::I64, ValType::F64) => {
                body.instruction(if from.is_signed_integer() {
                    &Instruction::F64ConvertI64S
                } else {
                    &Instruction::F64ConvertI64U
                });
            }
            (ValType::F32, ValType::I32) => {
                body.instruction(if to.is_signed_integer() {
                    &Instruction::I32TruncF32S
                } else {
                    &Instruction::I32TruncF32U
                });
            }
            (ValType::F64, ValType::I32) => {
                body.instruction(if to.is_signed_integer() {
                    &Instruction::I32TruncF64S
                } else {
                    &Instruction::I32TruncF64U
                });
            }
            (ValType::F32, ValType::I64) => {
                body.instruction(if to.is_signed_integer() {
                    &Instruction::I64TruncF32S
                } else {
                    &Instruction::I64TruncF32U
                });
            }
            (ValType::F64, ValType::I64) => {
                body.instruction(if to.is_signed_integer() {
                    &Instruction::I64TruncF64S
                } else {
                    &Instruction::I64TruncF64U
                });
            }
            _ => {
                return Err(wasm_error(format!(
                    "cast from `{from}` to `{to}` is unsupported"
                )))
            }
        };
        if to.is_integer() {
            self.normalize_integer(body, to)?;
        }
        self.local_set(body, dst)
    }

    fn emit_binary(
        &self,
        body: &mut Function,
        dst: ValueId,
        lhs: ValueId,
        rhs: ValueId,
        ty: &Ty,
        op: &Instr,
    ) -> Result<(), BackendError> {
        self.local_get(body, lhs)?;
        self.local_get(body, rhs)?;
        let instruction = match (wasm_val_type(ty)?, op) {
            (ValType::I32, Instr::Add { .. }) => Instruction::I32Add,
            (ValType::I32, Instr::Sub { .. }) => Instruction::I32Sub,
            (ValType::I32, Instr::Mul { .. }) => Instruction::I32Mul,
            (ValType::I32, Instr::Div { .. }) if ty.is_signed_integer() => Instruction::I32DivS,
            (ValType::I32, Instr::Div { .. }) => Instruction::I32DivU,
            (ValType::I32, Instr::Rem { .. }) if ty.is_signed_integer() => Instruction::I32RemS,
            (ValType::I32, Instr::Rem { .. }) => Instruction::I32RemU,
            (ValType::I64, Instr::Add { .. }) => Instruction::I64Add,
            (ValType::I64, Instr::Sub { .. }) => Instruction::I64Sub,
            (ValType::I64, Instr::Mul { .. }) => Instruction::I64Mul,
            (ValType::I64, Instr::Div { .. }) if ty.is_signed_integer() => Instruction::I64DivS,
            (ValType::I64, Instr::Div { .. }) => Instruction::I64DivU,
            (ValType::I64, Instr::Rem { .. }) if ty.is_signed_integer() => Instruction::I64RemS,
            (ValType::I64, Instr::Rem { .. }) => Instruction::I64RemU,
            (ValType::F32, Instr::Add { .. }) => Instruction::F32Add,
            (ValType::F32, Instr::Sub { .. }) => Instruction::F32Sub,
            (ValType::F32, Instr::Mul { .. }) => Instruction::F32Mul,
            (ValType::F32, Instr::Div { .. }) => Instruction::F32Div,
            (ValType::F64, Instr::Add { .. }) => Instruction::F64Add,
            (ValType::F64, Instr::Sub { .. }) => Instruction::F64Sub,
            (ValType::F64, Instr::Mul { .. }) => Instruction::F64Mul,
            (ValType::F64, Instr::Div { .. }) => Instruction::F64Div,
            _ => {
                return Err(wasm_error(format!(
                    "unsupported arithmetic `{op}` on `{ty}`"
                )))
            }
        };
        body.instruction(&instruction);
        if ty.is_integer() {
            self.normalize_integer(body, ty)?;
        }
        self.local_set(body, dst)
    }

    fn emit_terminator(
        &self,
        body: &mut Function,
        predecessor: BlockId,
        instruction: &Instr,
    ) -> Result<(), BackendError> {
        match instruction {
            Instr::Branch { target } => {
                self.emit_edge(body, predecessor, *target)?;
                body.instruction(&Instruction::Br(1));
            }
            Instr::CondBranch {
                cond,
                then_block,
                else_block,
            } => {
                if !matches!(self.value_type(*cond)?, Ty::Bool) {
                    return Err(wasm_error(format!(
                        "CondBranch in `{}` requires Bool, got `{}`",
                        self.function.name,
                        self.value_type(*cond)?
                    )));
                }
                self.local_get(body, *cond)?;
                body.instruction(&Instruction::If(BlockType::Empty));
                self.emit_edge(body, predecessor, *then_block)?;
                body.instruction(&Instruction::Br(2));
                body.instruction(&Instruction::Else);
                self.emit_edge(body, predecessor, *else_block)?;
                body.instruction(&Instruction::Br(2));
                body.instruction(&Instruction::End);
            }
            Instr::Switch {
                val,
                cases,
                default,
            } => {
                let value_ty = self.value_type(*val)?;
                if !value_ty.is_integer() {
                    return Err(wasm_error(format!(
                        "Switch in `{}` requires an integer tag, got `{value_ty}`",
                        self.function.name
                    )));
                }
                for (tag, target) in cases {
                    self.local_get(body, *val)?;
                    match wasm_val_type(value_ty)? {
                        ValType::I32 => {
                            body.instruction(&Instruction::I32Const(*tag as i32));
                            body.instruction(&Instruction::I32Eq);
                        }
                        ValType::I64 => {
                            body.instruction(&Instruction::I64Const(*tag as i64));
                            body.instruction(&Instruction::I64Eq);
                        }
                        _ => unreachable!(),
                    }
                    body.instruction(&Instruction::If(BlockType::Empty));
                    self.emit_edge(body, predecessor, *target)?;
                    body.instruction(&Instruction::Br(2));
                    body.instruction(&Instruction::End);
                }
                self.emit_edge(body, predecessor, *default)?;
                body.instruction(&Instruction::Br(1));
            }
            Instr::Return { val } => {
                if let Some(value) = val {
                    if !matches!(self.value_type(*value)?, Ty::Unit) {
                        self.local_get(body, *value)?;
                    }
                }
                body.instruction(&Instruction::Return);
            }
            Instr::EarlyReturn { val } => {
                self.local_get(body, *val)?;
                body.instruction(&Instruction::Return);
            }
            Instr::Unreachable => {
                body.instruction(&Instruction::Unreachable);
            }
            _ => {
                return Err(wasm_error(format!(
                    "invalid terminator `{instruction}` in block {predecessor}"
                )))
            }
        }
        Ok(())
    }

    fn emit_edge(
        &self,
        body: &mut Function,
        predecessor: BlockId,
        target: BlockId,
    ) -> Result<(), BackendError> {
        let block = self
            .blocks
            .get(&target)
            .ok_or_else(|| wasm_error(format!("branch to missing block {target}")))?;
        let mut phi_temps = Vec::new();
        for instruction in block
            .instrs
            .iter()
            .take_while(|instruction| matches!(instruction, Instr::Phi { .. }))
        {
            let Instr::Phi {
                dst,
                incoming,
                ty: _,
            } = instruction
            else {
                unreachable!()
            };
            if matches!(self.value_type(*dst)?, Ty::Unit) {
                continue;
            }
            let source = incoming
                .iter()
                .find(|(_, from)| *from == predecessor)
                .map(|(value, _)| *value)
                .ok_or_else(|| {
                    wasm_error(format!(
                        "Phi {dst} in block {target} has no input from {predecessor}"
                    ))
                })?;
            let temp = *self
                .edge_temps
                .get(&(predecessor, target, *dst))
                .ok_or_else(|| {
                    wasm_error(format!("missing temporary local for Phi {dst} on edge"))
                })?;
            self.local_get(body, source)?;
            body.instruction(&Instruction::LocalSet(temp));
            phi_temps.push((*dst, temp));
        }
        for (dst, temp) in phi_temps {
            body.instruction(&Instruction::LocalGet(temp));
            self.local_set(body, dst)?;
        }
        body.instruction(&Instruction::I32Const(target.0 as i32));
        body.instruction(&Instruction::LocalSet(self.pc_local));
        Ok(())
    }

    fn emit_allocate(&self, body: &mut Function, size: u32) -> Result<(), BackendError> {
        let alloc = self
            .host_functions
            .alloc
            .ok_or_else(|| wasm_error("aggregate allocation requires `noctivue:memory.alloc`"))?;
        body.instruction(&Instruction::I32Const(size as i32));
        body.instruction(&Instruction::I32Const(AGGREGATE_SLOT_SIZE as i32));
        body.instruction(&Instruction::Call(alloc));
        Ok(())
    }

    fn emit_struct_new(
        &self,
        body: &mut Function,
        dst: ValueId,
        fields: &[ValueId],
        field_names: &[String],
        ty: &Ty,
    ) -> Result<(), BackendError> {
        let (layout, base_offset, field_slots) = match ty {
            Ty::Named(name, _) => {
                let layout = self.module.struct_fields.get(name).ok_or_else(|| {
                    wasm_error(format!("WASM has no field layout for struct `{name}`"))
                })?;
                if fields.len() != layout.len() || field_names.len() != layout.len() {
                    return Err(wasm_error(format!(
                        "WASM struct `{name}` construction must initialize all {} fields",
                        layout.len()
                    )));
                }
                for (field, value) in fields.iter().zip(field_names) {
                    let Some((_, expected)) = layout.iter().find(|(name, _)| name == value) else {
                        return Err(wasm_error(format!(
                            "WASM struct `{name}` has no field `{value}`"
                        )));
                    };
                    let actual = self.value_type(*field)?;
                    if actual != expected {
                        return Err(wasm_error(format!(
                            "WASM value type `{actual}` does not match field `{value}` of `{name}` (`{expected}`)"
                        )));
                    }
                }
                let mut slots = Vec::with_capacity(field_names.len());
                for field_name in field_names {
                    let slot = layout
                        .iter()
                        .position(|(name, _)| name == field_name)
                        .ok_or_else(|| {
                            wasm_error(format!("WASM struct `{name}` has no field `{field_name}`"))
                        })?;
                    if slots.contains(&slot) {
                        return Err(wasm_error(format!(
                            "WASM struct `{name}` initializes field `{field_name}` more than once"
                        )));
                    }
                    slots.push(slot);
                }
                if slots.len() != layout.len() {
                    return Err(wasm_error(format!(
                        "WASM struct `{name}` construction omits a field"
                    )));
                }
                (layout.clone(), 0, slots)
            }
            Ty::Tuple(items) => {
                if !field_names.is_empty() || fields.len() != items.len() {
                    return Err(wasm_error(
                        "WASM tuple construction has an invalid field count or names",
                    ));
                }
                for (value, expected) in fields.iter().zip(items) {
                    if self.value_type(*value)? != expected {
                        return Err(wasm_error("WASM tuple element type mismatch"));
                    }
                }
                (
                    items
                        .iter()
                        .enumerate()
                        .map(|(i, ty)| (i.to_string(), ty.clone()))
                        .collect(),
                    0,
                    (0..items.len()).collect(),
                )
            }
            Ty::List(element) => {
                if !field_names.is_empty()
                    || fields
                        .iter()
                        .any(|value| self.value_type(*value).ok() != Some(element.as_ref()))
                {
                    return Err(wasm_error(
                        "WASM list construction has an invalid element type",
                    ));
                }
                (
                    fields
                        .iter()
                        .enumerate()
                        .map(|(i, _)| (i.to_string(), element.as_ref().clone()))
                        .collect(),
                    8,
                    (0..fields.len()).collect(),
                )
            }
            other => {
                return Err(wasm_error(format!(
                    "WASM StructNew does not support aggregate type `{other}`"
                )))
            }
        };
        let bytes = aggregate_size(layout.len(), base_offset)?;
        self.emit_allocate(body, bytes)?;
        self.local_set(body, dst)?;
        if base_offset != 0 {
            self.local_get(body, dst)?;
            body.instruction(&Instruction::I32Const(fields.len() as i32));
            body.instruction(&Instruction::I32Store(memory_arg(0, 2)));
        }
        for (value, slot) in fields.iter().zip(field_slots) {
            self.store_slot(
                body,
                dst,
                base_offset + slot as u32 * AGGREGATE_SLOT_SIZE,
                *value,
            )?;
        }
        Ok(())
    }

    fn emit_field_get(
        &self,
        body: &mut Function,
        dst: ValueId,
        obj: ValueId,
        field: &str,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let offset = match self.value_type(obj)? {
            Ty::Named(name, _) => {
                let fields = self.module.struct_fields.get(name).ok_or_else(|| {
                    wasm_error(format!("WASM has no field layout for struct `{name}`"))
                })?;
                let index = fields
                    .iter()
                    .position(|(name, ty)| name == field && ty == result_ty)
                    .ok_or_else(|| {
                        wasm_error(format!(
                            "WASM struct `{name}` has no field `{field}` of type `{result_ty}`"
                        ))
                    })?;
                index as u32 * AGGREGATE_SLOT_SIZE
            }
            Ty::Tuple(items) => {
                let index = field.parse::<usize>().map_err(|_| {
                    wasm_error(format!("WASM tuple field `{field}` is not an index"))
                })?;
                if items.get(index) != Some(result_ty) {
                    return Err(wasm_error(format!(
                        "WASM tuple has no field `{field}` of type `{result_ty}`"
                    )));
                }
                index as u32 * AGGREGATE_SLOT_SIZE
            }
            other => {
                return Err(wasm_error(format!(
                    "WASM FieldGet requires a struct or tuple, got `{other}`"
                )))
            }
        };
        self.load_slot(body, obj, offset, result_ty)?;
        self.local_set(body, dst)
    }

    fn emit_field_set(
        &self,
        body: &mut Function,
        dst: ValueId,
        obj: ValueId,
        field: &str,
        value: ValueId,
    ) -> Result<(), BackendError> {
        let Ty::Named(name, _) = self.value_type(obj)? else {
            return Err(wasm_error("WASM FieldSet supports named structs only"));
        };
        let layout =
            self.module.struct_fields.get(name).ok_or_else(|| {
                wasm_error(format!("WASM has no field layout for struct `{name}`"))
            })?;
        let field_index = layout
            .iter()
            .position(|(field_name, expected)| {
                field_name == field && self.value_type(value).ok() == Some(expected)
            })
            .ok_or_else(|| {
                wasm_error(format!(
                    "WASM struct `{name}` has no field `{field}` matching the assigned value"
                ))
            })?;
        self.emit_allocate(body, aggregate_size(layout.len(), 0)?)?;
        self.local_set(body, dst)?;
        for index in 0..layout.len() {
            let offset = index as u32 * AGGREGATE_SLOT_SIZE;
            self.local_get(body, dst)?;
            body.instruction(&Instruction::I32Const(offset as i32));
            body.instruction(&Instruction::I32Add);
            self.local_get(body, obj)?;
            body.instruction(&Instruction::I64Load(memory_arg(offset as u64, 3)));
            body.instruction(&Instruction::I64Store(memory_arg(0, 3)));
        }
        self.store_slot(body, dst, field_index as u32 * AGGREGATE_SLOT_SIZE, value)
    }

    fn emit_list_len(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
    ) -> Result<(), BackendError> {
        match self.value_type(src)? {
            Ty::String => {
                self.local_get(body, src)?;
                body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
                body.instruction(&Instruction::I64ExtendI32U);
            }
            Ty::List(_) => {
                self.local_get(body, src)?;
                body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
                body.instruction(&Instruction::I64ExtendI32U);
            }
            Ty::Tuple(items) => {
                body.instruction(&Instruction::I64Const(items.len() as i64));
            }
            other => {
                return Err(wasm_error(format!(
                    "WASM ListLen does not support `{other}`"
                )))
            }
        }
        self.local_set(body, dst)
    }

    fn emit_list_append(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
        value: ValueId,
        element_ty: &Ty,
    ) -> Result<(), BackendError> {
        let Ty::List(source_element_ty) = self.value_type(src)? else {
            return Err(wasm_error("WASM ListAppend source is not a list"));
        };
        if source_element_ty.as_ref() != element_ty || self.value_type(value)? != element_ty {
            return Err(wasm_error("WASM ListAppend element type mismatch"));
        }
        let scratch = self
            .list_scratch_local
            .ok_or_else(|| wasm_error("missing temporary local for list append"))?;

        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I32Const(536_870_909));
        body.instruction(&Instruction::I32GtU);
        body.instruction(&Instruction::If(BlockType::Empty));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);

        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Const(AGGREGATE_SLOT_SIZE as i32));
        body.instruction(&Instruction::I32Mul);
        body.instruction(&Instruction::I32Const(8));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Const(AGGREGATE_SLOT_SIZE as i32));
        let alloc = self
            .host_functions
            .alloc
            .ok_or_else(|| wasm_error("list append requires `noctivue:memory.alloc`"))?;
        body.instruction(&Instruction::Call(alloc));
        self.local_set(body, dst)?;

        self.local_get(body, dst)?;
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Store(memory_arg(0, 2)));

        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::LocalSet(scratch));
        body.instruction(&Instruction::Block(BlockType::Empty));
        body.instruction(&Instruction::Loop(BlockType::Empty));
        body.instruction(&Instruction::LocalGet(scratch));
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I32GeU);
        body.instruction(&Instruction::BrIf(1));

        self.local_get(body, dst)?;
        body.instruction(&Instruction::I32Const(8));
        body.instruction(&Instruction::LocalGet(scratch));
        body.instruction(&Instruction::I32Const(3));
        body.instruction(&Instruction::I32Shl);
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Add);
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Const(8));
        body.instruction(&Instruction::LocalGet(scratch));
        body.instruction(&Instruction::I32Const(3));
        body.instruction(&Instruction::I32Shl);
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I64Load(memory_arg(0, 3)));
        body.instruction(&Instruction::I64Store(memory_arg(0, 3)));

        body.instruction(&Instruction::LocalGet(scratch));
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::LocalSet(scratch));
        body.instruction(&Instruction::Br(0));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::End);

        self.local_get(body, dst)?;
        body.instruction(&Instruction::I32Const(8));
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I32Const(3));
        body.instruction(&Instruction::I32Shl);
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I32Add);
        self.local_get(body, value)?;
        self.convert_value_to_slot(body, element_ty)?;
        body.instruction(&Instruction::I64Store(memory_arg(0, 3)));
        Ok(())
    }

    fn emit_list_index(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
        index: ValueId,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        let (length, base_offset) = match self.value_type(src)? {
            Ty::List(element) if element.as_ref() == result_ty => (None, 8),
            Ty::List(_) => return Err(wasm_error("WASM list index result type mismatch")),
            Ty::Tuple(items) if items.iter().all(|ty| ty == result_ty) => {
                (Some(items.len() as u32), 0)
            }
            Ty::Tuple(_) => return Err(wasm_error("WASM tuple index result type mismatch")),
            Ty::String => return Err(wasm_error(
                "WASM string indexing is unsupported because source indices count Unicode scalars",
            )),
            other => {
                return Err(wasm_error(format!(
                    "WASM ListIndex does not support `{other}`"
                )))
            }
        };
        if !self.value_type(index)?.is_integer() {
            return Err(wasm_error("WASM list index must be an integer"));
        }
        if matches!(wasm_val_type(self.value_type(index)?)?, ValType::I64) {
            self.local_get(body, index)?;
            body.instruction(&Instruction::I64Const(u32::MAX as i64));
            body.instruction(&Instruction::I64GtU);
            body.instruction(&Instruction::If(BlockType::Empty));
            body.instruction(&Instruction::Unreachable);
            body.instruction(&Instruction::End);
        }
        if let Some(length) = length {
            self.emit_index_i32(body, index)?;
            body.instruction(&Instruction::I32Const(length as i32));
            body.instruction(&Instruction::I32GeU);
        } else {
            self.emit_index_i32(body, index)?;
            self.local_get(body, src)?;
            body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
            body.instruction(&Instruction::I32GeU);
        }
        body.instruction(&Instruction::If(BlockType::Empty));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);

        self.local_get(body, src)?;
        self.emit_index_i32(body, index)?;
        body.instruction(&Instruction::I32Const(AGGREGATE_SLOT_SIZE as i32));
        body.instruction(&Instruction::I32Mul);
        if base_offset != 0 {
            body.instruction(&Instruction::I32Const(base_offset as i32));
            body.instruction(&Instruction::I32Add);
        }
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::I64Load(memory_arg(0, 3)));
        self.convert_slot_to_value(body, result_ty)?;
        self.local_set(body, dst)
    }

    fn emit_index_i32(&self, body: &mut Function, index: ValueId) -> Result<(), BackendError> {
        self.local_get(body, index)?;
        if matches!(wasm_val_type(self.value_type(index)?)?, ValType::I64) {
            body.instruction(&Instruction::I32WrapI64);
        }
        Ok(())
    }

    fn emit_enum_new(
        &self,
        body: &mut Function,
        dst: ValueId,
        tag: ValueId,
        fields: &[ValueId],
    ) -> Result<(), BackendError> {
        self.emit_fallible_or_enum_new(body, dst, tag, fields)
    }

    fn emit_fallible_new(
        &self,
        body: &mut Function,
        dst: ValueId,
        tag: u32,
        fields: &[ValueId],
    ) -> Result<(), BackendError> {
        self.emit_allocate(body, aggregate_size(fields.len(), 8)?)?;
        self.local_set(body, dst)?;
        self.local_get(body, dst)?;
        body.instruction(&Instruction::I32Const(tag as i32));
        body.instruction(&Instruction::I32Store(memory_arg(0, 2)));
        self.local_get(body, dst)?;
        body.instruction(&Instruction::I32Const(fields.len() as i32));
        body.instruction(&Instruction::I32Store(memory_arg(4, 2)));
        for (index, value) in fields.iter().enumerate() {
            self.store_slot(body, dst, 8 + index as u32 * AGGREGATE_SLOT_SIZE, *value)?;
        }
        Ok(())
    }

    fn emit_fallible_or_enum_new(
        &self,
        body: &mut Function,
        dst: ValueId,
        tag: ValueId,
        fields: &[ValueId],
    ) -> Result<(), BackendError> {
        self.emit_allocate(body, aggregate_size(fields.len(), 8)?)?;
        self.local_set(body, dst)?;
        self.local_get(body, dst)?;
        self.local_get(body, tag)?;
        body.instruction(&Instruction::I32WrapI64);
        body.instruction(&Instruction::I32Store(memory_arg(0, 2)));
        self.local_get(body, dst)?;
        body.instruction(&Instruction::I32Const(fields.len() as i32));
        body.instruction(&Instruction::I32Store(memory_arg(4, 2)));
        for (index, value) in fields.iter().enumerate() {
            self.store_slot(body, dst, 8 + index as u32 * AGGREGATE_SLOT_SIZE, *value)?;
        }
        Ok(())
    }

    fn emit_enum_tag(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
    ) -> Result<(), BackendError> {
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
        body.instruction(&Instruction::I64ExtendI32U);
        self.local_set(body, dst)
    }

    fn emit_enum_payload(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
        index: u32,
        result_ty: &Ty,
    ) -> Result<(), BackendError> {
        self.local_get(body, src)?;
        body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
        body.instruction(&Instruction::I32Const(index as i32));
        body.instruction(&Instruction::I32LeU);
        body.instruction(&Instruction::If(BlockType::Empty));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        self.local_get(body, src)?;
        body.instruction(&Instruction::I64Load(memory_arg(
            (8 + index * AGGREGATE_SLOT_SIZE) as u64,
            3,
        )));
        self.convert_slot_to_value(body, result_ty)?;
        self.local_set(body, dst)
    }

    fn emit_to_string(
        &self,
        body: &mut Function,
        dst: ValueId,
        src: ValueId,
        from_ty: &Ty,
    ) -> Result<(), BackendError> {
        if matches!(from_ty, Ty::String) {
            self.local_get(body, src)?;
            return self.local_set(body, dst);
        }
        let import = match from_ty {
            ty if ty.is_integer() => {
                self.local_get(body, src)?;
                if matches!(wasm_val_type(ty)?, ValType::I32) {
                    body.instruction(if ty.is_signed_integer() {
                        &Instruction::I64ExtendI32S
                    } else {
                        &Instruction::I64ExtendI32U
                    });
                }
                body.instruction(&Instruction::I32Const(i32::from(ty.is_signed_integer())));
                self.host_functions
                    .from_i64
                    .ok_or_else(|| wasm_error("missing `noctivue:string.from_i64` host import"))?
            }
            Ty::Float32 => {
                self.local_get(body, src)?;
                body.instruction(&Instruction::F64PromoteF32);
                self.host_functions
                    .from_f64
                    .ok_or_else(|| wasm_error("missing `noctivue:string.from_f64` host import"))?
            }
            Ty::Float => {
                self.local_get(body, src)?;
                self.host_functions
                    .from_f64
                    .ok_or_else(|| wasm_error("missing `noctivue:string.from_f64` host import"))?
            }
            Ty::Bool => {
                self.local_get(body, src)?;
                self.host_functions
                    .from_bool
                    .ok_or_else(|| wasm_error("missing `noctivue:string.from_bool` host import"))?
            }
            Ty::Char => {
                self.local_get(body, src)?;
                self.host_functions
                    .from_char
                    .ok_or_else(|| wasm_error("missing `noctivue:string.from_char` host import"))?
            }
            other => {
                return Err(wasm_error(format!(
                    "WASM string conversion does not support `{other}`"
                )))
            }
        };
        body.instruction(&Instruction::Call(import));
        self.local_set(body, dst)
    }

    fn emit_print(
        &self,
        body: &mut Function,
        value: ValueId,
        newline: bool,
    ) -> Result<(), BackendError> {
        let ty = self.value_type(value)?;
        let newline = i32::from(newline);
        let import = match ty {
            Ty::String => {
                self.local_get(body, value)?;
                body.instruction(&Instruction::I32Load(memory_arg(0, 2)));
                self.local_get(body, value)?;
                body.instruction(&Instruction::I32Load(memory_arg(4, 2)));
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_utf8
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_utf8` host import"))?
            }
            ty if ty.is_integer() => {
                self.local_get(body, value)?;
                if matches!(wasm_val_type(ty)?, ValType::I32) {
                    body.instruction(if ty.is_signed_integer() {
                        &Instruction::I64ExtendI32S
                    } else {
                        &Instruction::I64ExtendI32U
                    });
                }
                body.instruction(&Instruction::I32Const(i32::from(ty.is_signed_integer())));
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_i64
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_i64` host import"))?
            }
            Ty::Float32 => {
                self.local_get(body, value)?;
                body.instruction(&Instruction::F64PromoteF32);
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_f64
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_f64` host import"))?
            }
            Ty::Float => {
                self.local_get(body, value)?;
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_f64
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_f64` host import"))?
            }
            Ty::Bool => {
                self.local_get(body, value)?;
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_bool
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_bool` host import"))?
            }
            Ty::Char => {
                self.local_get(body, value)?;
                body.instruction(&Instruction::I32Const(newline));
                self.host_functions
                    .write_char
                    .ok_or_else(|| wasm_error("missing `noctivue:io.write_char` host import"))?
            }
            other => return Err(wasm_error(format!("WASM print does not support `{other}`"))),
        };
        body.instruction(&Instruction::Call(import));
        Ok(())
    }

    fn store_slot(
        &self,
        body: &mut Function,
        object: ValueId,
        offset: u32,
        value: ValueId,
    ) -> Result<(), BackendError> {
        self.local_get(body, object)?;
        body.instruction(&Instruction::I32Const(offset as i32));
        body.instruction(&Instruction::I32Add);
        self.local_get(body, value)?;
        self.convert_value_to_slot(body, self.value_type(value)?)?;
        body.instruction(&Instruction::I64Store(memory_arg(0, 3)));
        Ok(())
    }

    fn load_slot(
        &self,
        body: &mut Function,
        object: ValueId,
        offset: u32,
        ty: &Ty,
    ) -> Result<(), BackendError> {
        self.local_get(body, object)?;
        body.instruction(&Instruction::I64Load(memory_arg(offset as u64, 3)));
        self.convert_slot_to_value(body, ty)
    }

    fn convert_value_to_slot(&self, body: &mut Function, ty: &Ty) -> Result<(), BackendError> {
        match wasm_val_type(ty)? {
            ValType::I32 => {
                body.instruction(&Instruction::I64ExtendI32U);
            }
            ValType::I64 => {}
            ValType::F32 => {
                body.instruction(&Instruction::I32ReinterpretF32);
                body.instruction(&Instruction::I64ExtendI32U);
            }
            ValType::F64 => {
                body.instruction(&Instruction::I64ReinterpretF64);
            }
            _ => {
                return Err(wasm_error(format!(
                    "cannot store `{ty}` in an aggregate slot"
                )))
            }
        }
        Ok(())
    }

    fn convert_slot_to_value(&self, body: &mut Function, ty: &Ty) -> Result<(), BackendError> {
        match wasm_val_type(ty)? {
            ValType::I32 => {
                body.instruction(&Instruction::I32WrapI64);
                match ty {
                    Ty::Int8 | Ty::Int16 | Ty::UInt8 | Ty::UInt16 => {
                        self.normalize_integer(body, ty)?;
                    }
                    Ty::Bool => {
                        body.instruction(&Instruction::I32Eqz);
                        body.instruction(&Instruction::I32Eqz);
                    }
                    _ => {}
                }
            }
            ValType::I64 => {}
            ValType::F32 => {
                body.instruction(&Instruction::I32WrapI64);
                body.instruction(&Instruction::F32ReinterpretI32);
            }
            ValType::F64 => {
                body.instruction(&Instruction::F64ReinterpretI64);
            }
            _ => {
                return Err(wasm_error(format!(
                    "cannot load `{ty}` from an aggregate slot"
                )))
            }
        }
        Ok(())
    }

    fn normalize_integer(&self, body: &mut Function, ty: &Ty) -> Result<(), BackendError> {
        match ty {
            Ty::Int8 => {
                body.instruction(&Instruction::I32Extend8S);
            }
            Ty::Int16 => {
                body.instruction(&Instruction::I32Extend16S);
            }
            Ty::UInt8 => {
                body.instruction(&Instruction::I32Const(255));
                body.instruction(&Instruction::I32And);
            }
            Ty::UInt16 => {
                body.instruction(&Instruction::I32Const(65535));
                body.instruction(&Instruction::I32And);
            }
            Ty::Int | Ty::Int32 | Ty::UInt | Ty::UInt32 => {}
            _ => return Err(wasm_error(format!("`{ty}` is not an integer type"))),
        }
        Ok(())
    }

    fn value_type(&self, value: ValueId) -> Result<&Ty, BackendError> {
        self.value_types.get(&value).ok_or_else(|| {
            wasm_error(format!(
                "value {value} has no type in `{}`",
                self.function.name
            ))
        })
    }

    fn local_get(&self, body: &mut Function, value: ValueId) -> Result<(), BackendError> {
        let local = self.value_locals.get(&value).ok_or_else(|| {
            wasm_error(format!(
                "unit or undefined value {value} cannot be read in `{}`",
                self.function.name
            ))
        })?;
        body.instruction(&Instruction::LocalGet(*local));
        Ok(())
    }

    fn local_set(&self, body: &mut Function, value: ValueId) -> Result<(), BackendError> {
        let Some(local) = self.value_locals.get(&value) else {
            if matches!(self.value_type(value)?, Ty::Unit) {
                return Ok(());
            }
            return Err(wasm_error(format!(
                "value {value} has no local in `{}`",
                self.function.name
            )));
        };
        body.instruction(&Instruction::LocalSet(*local));
        Ok(())
    }
}

fn aggregate_size(field_count: usize, header_size: u32) -> Result<u32, BackendError> {
    let payload_size = u32::try_from(field_count)
        .ok()
        .and_then(|count| count.checked_mul(AGGREGATE_SLOT_SIZE))
        .ok_or_else(|| wasm_error("WASM aggregate exceeds wasm32 address space"))?;
    header_size
        .checked_add(payload_size)
        .ok_or_else(|| wasm_error("WASM aggregate exceeds wasm32 address space"))
}

fn memory_arg(offset: u64, align: u32) -> MemArg {
    MemArg {
        offset,
        align,
        target: MemArgTarget::Memory(0),
        ordering: None,
    }
}

fn collect_value_types(function: &NirFunction) -> Result<HashMap<ValueId, Ty>, BackendError> {
    let mut types = HashMap::new();
    let mut pending_moves = Vec::new();
    let mut pending_phis = Vec::new();
    let mut pending_list_appends = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (value, ty) in &block.params {
            types.insert(*value, ty.inner.clone());
        }
        if index == 0 && block.params.len() != function.sig.params.len() {
            return Err(wasm_error(format!(
                "entry block of `{}` has {} parameters but signature has {}",
                function.name,
                block.params.len(),
                function.sig.params.len()
            )));
        }
        for instruction in &block.instrs {
            match instruction {
                Instr::Const { dst, value, ty } => {
                    let inferred = match value {
                        ConstValue::Int(_) => Ty::Int,
                        ConstValue::Float(_) => Ty::Float,
                        ConstValue::Bool(_) => Ty::Bool,
                        ConstValue::Char(_) => Ty::Char,
                        ConstValue::Unit => Ty::Unit,
                        ConstValue::String(_) => Ty::String,
                        ConstValue::Null => ty.inner.clone(),
                    };
                    let ty = match (value, &ty.inner) {
                        (ConstValue::Int(_), ty) if ty.is_integer() => ty.clone(),
                        (ConstValue::Float(_), ty) if ty.is_float() => ty.clone(),
                        _ => inferred,
                    };
                    types.insert(*dst, ty);
                }
                Instr::Add { dst, ty, .. }
                | Instr::Sub { dst, ty, .. }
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
                Instr::StructNew { dst, ty, .. }
                | Instr::EnumNew { dst, ty, .. }
                | Instr::OptionSome { dst, ty, .. }
                | Instr::OptionNone { dst, ty }
                | Instr::ResultOk { dst, ty, .. }
                | Instr::ResultErr { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::RawAlloc { dst, ty, .. } | Instr::RawRealloc { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ByteBuffer { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::FieldGet { dst, ty, .. } | Instr::ListIndex { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::FieldSet { dst, obj, .. } => pending_moves.push((*dst, *obj)),
                Instr::ProcessArgs { dst } => {
                    types.insert(*dst, Ty::List(Box::new(Ty::String)));
                }
                Instr::ListLen { dst, .. } | Instr::EnumTag { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                Instr::EnumPayload { dst, ty, .. } => {
                    types.insert(*dst, ty.inner.clone());
                }
                Instr::ToString { dst, .. } => {
                    types.insert(*dst, Ty::String);
                }
                Instr::Not { dst, src } | Instr::Move { dst, src } => {
                    pending_moves.push((*dst, *src));
                }
                Instr::ICmp { dst, .. } | Instr::FCmp { dst, .. } => {
                    types.insert(*dst, Ty::Bool);
                }
                Instr::Call { dst, ret_ty, .. } => {
                    types.insert(*dst, ret_ty.inner.clone());
                }
                Instr::ListAppend {
                    dst,
                    src,
                    value,
                    element_ty,
                } => {
                    pending_list_appends.push((*dst, *src, *value, element_ty.inner.clone()));
                }
                Instr::Phi { dst, ty, incoming } => {
                    if matches!(ty.inner, Ty::Unknown) {
                        pending_phis.push((
                            *dst,
                            incoming.iter().map(|(value, _)| *value).collect::<Vec<_>>(),
                        ));
                    } else {
                        types.insert(*dst, ty.inner.clone());
                    }
                }
                Instr::LayoutOf { dst, .. } => {
                    types.insert(*dst, Ty::Int);
                }
                _ => {}
            }
        }
    }
    for (index, ty) in function.sig.params.iter().enumerate() {
        if let Some((value, _)) = function.blocks[0].params.get(index) {
            types.insert(*value, ty.inner.clone());
        }
    }
    loop {
        let mut changed = false;
        for (dst, src) in &pending_moves {
            if let Some(ty) = types.get(src).cloned() {
                if refine_value_type(&mut types, *dst, ty) {
                    changed = true;
                }
            }
        }
        for (dst, src, value, element_ty) in &pending_list_appends {
            let mut merged_element_ty = Some(element_ty.clone());
            if let Some(Ty::List(source_element_ty)) = types.get(src) {
                merged_element_ty =
                    merged_element_ty.and_then(|ty| merge_phi_types(&ty, source_element_ty));
            }
            if let Some(value_ty) = types.get(value) {
                merged_element_ty = merged_element_ty.and_then(|ty| merge_phi_types(&ty, value_ty));
            }
            if let Some(element_ty) = merged_element_ty {
                if matches!(element_ty, Ty::Unknown) {
                    continue;
                }
                let list_ty = Ty::List(Box::new(element_ty));
                if refine_value_type(&mut types, *src, list_ty.clone()) {
                    changed = true;
                }
                if refine_value_type(&mut types, *dst, list_ty) {
                    changed = true;
                }
            }
        }
        for (dst, incoming) in &pending_phis {
            let incoming_types: Vec<_> = incoming
                .iter()
                .filter_map(|value| types.get(value))
                .collect();
            if let Some(first) = incoming_types.first() {
                let merged = incoming_types
                    .iter()
                    .skip(1)
                    .try_fold((**first).clone(), |merged, ty| merge_phi_types(&merged, ty));
                if let Some(merged) = merged {
                    if refine_value_type(&mut types, *dst, merged) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for (dst, _) in pending_moves {
        if !types.contains_key(&dst) {
            return Err(wasm_error(format!(
                "cannot infer type of value {dst} in `{}`",
                function.name
            )));
        }
    }
    for (dst, _) in pending_phis {
        if !types.contains_key(&dst) {
            return Err(wasm_error(format!(
                "cannot infer type of Phi {dst} in `{}`",
                function.name
            )));
        }
    }
    Ok(types)
}

fn refine_value_type(types: &mut HashMap<ValueId, Ty>, value: ValueId, inferred: Ty) -> bool {
    let refined = match types.get(&value) {
        Some(existing) => merge_phi_types(existing, &inferred),
        None => Some(inferred),
    };
    if let Some(refined) = refined {
        if types.get(&value) != Some(&refined) {
            types.insert(value, refined);
            return true;
        }
    }
    false
}

fn merge_phi_types(left: &Ty, right: &Ty) -> Option<Ty> {
    match (left, right) {
        (Ty::Unknown, ty) | (ty, Ty::Unknown) => Some(ty.clone()),
        (Ty::Option(left), Ty::Option(right)) => {
            Some(Ty::Option(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::Result(left_ok, left_err), Ty::Result(right_ok, right_err)) => Some(Ty::Result(
            Box::new(merge_phi_types(left_ok, right_ok)?),
            Box::new(merge_phi_types(left_err, right_err)?),
        )),
        (Ty::List(left), Ty::List(right)) => {
            Some(Ty::List(Box::new(merge_phi_types(left, right)?)))
        }
        (Ty::Tuple(left), Ty::Tuple(right)) if left.len() == right.len() => Some(Ty::Tuple(
            left.iter()
                .zip(right)
                .map(|(left, right)| merge_phi_types(left, right))
                .collect::<Option<Vec<_>>>()?,
        )),
        (Ty::Named(left_name, left_args), Ty::Named(right_name, right_args))
            if left_name == right_name && left_args.len() == right_args.len() =>
        {
            Some(Ty::Named(
                left_name.clone(),
                left_args
                    .iter()
                    .zip(right_args)
                    .map(|(left, right)| merge_phi_types(left, right))
                    .collect::<Option<Vec<_>>>()?,
            ))
        }
        (Ty::Fn(left_args, left_ret), Ty::Fn(right_args, right_ret))
            if left_args.len() == right_args.len() =>
        {
            Some(Ty::Fn(
                left_args
                    .iter()
                    .zip(right_args)
                    .map(|(left, right)| merge_phi_types(left, right))
                    .collect::<Option<Vec<_>>>()?,
                Box::new(merge_phi_types(left_ret, right_ret)?),
            ))
        }
        _ if left == right => Some(left.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nir::types::FuncSig;

    #[test]
    fn infers_phi_type_from_function_parameter() {
        let mut function = NirFunction::new(
            FuncId(0),
            "phi_from_parameter".to_string(),
            FuncSig::new(
                vec![NirTy::native(Ty::Int)],
                NirTy::native(Ty::Unit),
                Mode::Native,
            ),
            "phi_from_parameter".to_string(),
            false,
        );

        let mut entry = Block::new(BlockId(0));
        entry.params.push((ValueId(0), NirTy::native(Ty::Unknown)));
        function.add_block(entry);

        let mut merge = Block::new(BlockId(1));
        merge.add_instr(Instr::Phi {
            dst: ValueId(1),
            incoming: vec![(ValueId(0), BlockId(0))],
            ty: NirTy::native(Ty::Unknown),
        });
        function.add_block(merge);

        let value_types = collect_value_types(&function).unwrap();
        assert_eq!(value_types.get(&ValueId(1)), Some(&Ty::Int));
    }

    #[test]
    fn merges_partial_result_types_across_phi_inputs() {
        let mut function = NirFunction::new(
            FuncId(0),
            "partial_result_phi".to_string(),
            FuncSig::new(vec![], NirTy::native(Ty::Unit), Mode::Native),
            "partial_result_phi".to_string(),
            false,
        );
        function.add_block(Block::new(BlockId(0)));

        let mut success = Block::new(BlockId(1));
        success.add_instr(Instr::ResultOk {
            dst: ValueId(0),
            val: ValueId(2),
            ty: NirTy::native(Ty::Result(Box::new(Ty::Int), Box::new(Ty::Unknown))),
        });
        function.add_block(success);

        let mut failure = Block::new(BlockId(2));
        failure.add_instr(Instr::ResultErr {
            dst: ValueId(1),
            val: ValueId(3),
            ty: NirTy::native(Ty::Result(Box::new(Ty::Unknown), Box::new(Ty::String))),
        });
        function.add_block(failure);

        let mut merge = Block::new(BlockId(3));
        merge.add_instr(Instr::Phi {
            dst: ValueId(4),
            incoming: vec![(ValueId(0), BlockId(1)), (ValueId(1), BlockId(2))],
            ty: NirTy::native(Ty::Unknown),
        });
        function.add_block(merge);

        let value_types = collect_value_types(&function).unwrap();
        assert_eq!(
            value_types.get(&ValueId(4)),
            Some(&Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
        );
    }
}

fn successor_blocks(instruction: &Instr) -> Vec<BlockId> {
    match instruction {
        Instr::Branch { target } => vec![*target],
        Instr::CondBranch {
            then_block,
            else_block,
            ..
        } => vec![*then_block, *else_block],
        Instr::Switch { cases, default, .. } => cases
            .iter()
            .map(|(_, block)| *block)
            .chain(std::iter::once(*default))
            .collect(),
        _ => Vec::new(),
    }
}

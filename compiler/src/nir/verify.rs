//! Backend-independent validation for lowered NIR.

use crate::hir::types::Ty;
use crate::nir::instr::{ConstValue, Instr};
use crate::nir::module::{NirFunction, NirModule};
use crate::nir::types::{BlockId, ValueId};
use std::collections::{HashMap, HashSet};

pub fn verify_module(module: &NirModule) -> Result<(), String> {
    for function in &module.functions {
        verify_function(function)?;
    }
    Ok(())
}

fn verify_function(function: &NirFunction) -> Result<(), String> {
    if function.is_extern {
        if !function.blocks.is_empty() {
            return Err(format!(
                "function `{}` is extern but contains NIR blocks",
                function.name
            ));
        }
        return Ok(());
    }

    let Some(entry) = function.blocks.first() else {
        return Err(format!("function `{}` has no entry block", function.name));
    };
    if entry.params.len() != function.sig.params.len() {
        return Err(format!(
            "function `{}` entry has {} parameters but its signature has {}",
            function.name,
            entry.params.len(),
            function.sig.params.len()
        ));
    }

    let mut blocks = HashMap::new();
    for block in &function.blocks {
        if blocks.insert(block.id, block).is_some() {
            return Err(format!(
                "function `{}` repeats block id {}",
                function.name, block.id
            ));
        }
        if block.terminator.is_none() {
            return Err(format!(
                "function `{}` block {} has no terminator",
                function.name, block.id
            ));
        }
        if block.instrs.iter().any(is_terminator) {
            return Err(format!(
                "function `{}` block {} has a terminator in its instruction list",
                function.name, block.id
            ));
        }
    }

    let mut predecessors: HashMap<BlockId, HashSet<BlockId>> = blocks
        .keys()
        .copied()
        .map(|block| (block, HashSet::new()))
        .collect();
    for block in &function.blocks {
        let terminator = block.terminator.as_ref().expect("checked above");
        for target in branch_targets(terminator) {
            let Some(preds) = predecessors.get_mut(&target) else {
                return Err(format!(
                    "function `{}` block {} branches to missing block {}",
                    function.name, block.id, target
                ));
            };
            preds.insert(block.id);
        }
    }

    let mut definitions = HashSet::new();
    let mut types = HashMap::new();
    for block in &function.blocks {
        for (value, ty) in &block.params {
            definitions.insert(*value);
            if !matches!(ty.inner, Ty::Unknown) {
                types.insert(*value, ty.inner.clone());
            }
        }
        for instruction in block.instrs.iter().chain(block.terminator.iter()) {
            if let Some(value) = defined_value(instruction) {
                definitions.insert(value);
            }
            if let Some((value, ty)) = declared_value_type(instruction) {
                if !matches!(ty, Ty::Unknown) {
                    types.insert(value, ty);
                }
            }
        }
    }

    for _ in 0..types.len().saturating_add(1) {
        let before = types.len();
        for block in &function.blocks {
            for instruction in &block.instrs {
                match instruction {
                    Instr::Move { dst, src } => {
                        if let Some(ty) = types.get(src).cloned() {
                            types.entry(*dst).or_insert(ty);
                        }
                    }
                    Instr::FieldSet { dst, obj, .. } => {
                        if let Some(ty) = types.get(obj).cloned() {
                            types.entry(*dst).or_insert(ty);
                        }
                    }
                    Instr::RawAlloc { dst, ty, .. } | Instr::RawRealloc { dst, ty, .. } => {
                        if !matches!(ty.inner, Ty::Unknown) {
                            types.entry(*dst).or_insert_with(|| ty.inner.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        if types.len() == before {
            break;
        }
    }

    for block in &function.blocks {
        for (instruction_index, instruction) in block
            .instrs
            .iter()
            .chain(block.terminator.iter())
            .enumerate()
        {
            for value in used_values(instruction) {
                if !definitions.contains(&value) {
                    return Err(format!(
                        "function `{}` block {} instruction {instruction_index} uses undefined value {value}",
                        function.name, block.id
                    ));
                }
            }
            if let Instr::Phi { incoming, .. } = instruction {
                let expected = predecessors.get(&block.id).expect("known block");
                let actual: HashSet<_> = incoming.iter().map(|(_, pred)| *pred).collect();
                if actual != *expected || actual.len() != incoming.len() {
                    let predecessor_terminators: Vec<_> = expected
                        .iter()
                        .map(|pred| (*pred, blocks[pred].terminator.as_ref()))
                        .collect();
                    return Err(format!(
                        "function `{}` block {} has Phi incoming edges {actual:?} that do not match predecessors {expected:?} (terminators: {predecessor_terminators:?})",
                        function.name, block.id,
                    ));
                }
            }
            if let Instr::ListIndex {
                dst,
                src,
                index,
                ty,
            } = instruction
            {
                let source_ty = types.get(src).ok_or_else(|| {
                    format!(
                        "function `{}` block {} instruction {instruction_index} cannot infer the indexed value's type",
                        function.name, block.id
                    )
                })?;
                let index_ty = types.get(index).ok_or_else(|| {
                    format!(
                        "function `{}` block {} instruction {instruction_index} cannot infer the index's type",
                        function.name, block.id
                    )
                })?;
                if index_ty != &Ty::Int {
                    return Err(format!(
                        "function `{}` block {} indexes with `{index_ty}`, expected `Int`",
                        function.name, block.id
                    ));
                }
                let expected_ty = match source_ty {
                    Ty::String => Ty::Char,
                    Ty::List(element) => element.as_ref().clone(),
                    Ty::Tuple(elements) if !elements.is_empty() => {
                        let first = &elements[0];
                        if elements.iter().any(|element| element != first) {
                            return Err(format!(
                                "function `{}` block {} dynamically indexes a heterogeneous tuple",
                                function.name, block.id
                            ));
                        }
                        first.clone()
                    }
                    other => {
                        return Err(format!(
                            "function `{}` block {} cannot index value of type `{other}`",
                            function.name, block.id
                        ))
                    }
                };
                let actual_ty = if matches!(ty.inner, Ty::Unknown) {
                    types.get(dst).cloned().ok_or_else(|| {
                        format!(
                            "function `{}` block {} has no inferable result type for ListIndex",
                            function.name, block.id
                        )
                    })?
                } else {
                    ty.inner.clone()
                };
                if actual_ty != expected_ty {
                    return Err(format!(
                        "function `{}` block {} ListIndex result is `{actual_ty}`, expected `{expected_ty}`",
                        function.name, block.id
                    ));
                }
            }
            match instruction {
                Instr::ByteBuffer { op, args, ty, .. } => {
                    use crate::nir::instr::ByteBufferOp;
                    let expected_count = match op {
                        ByteBufferOp::New
                        | ByteBufferOp::Clone
                        | ByteBufferOp::Length
                        | ByteBufferOp::Capacity
                        | ByteBufferOp::ViewLength
                        | ByteBufferOp::ViewRelease
                        | ByteBufferOp::Snapshot
                        | ByteBufferOp::Release => 1,
                        ByteBufferOp::Append
                        | ByteBufferOp::Get
                        | ByteBufferOp::ViewGet
                        | ByteBufferOp::Write { .. } => 2,
                        ByteBufferOp::Align => 2,
                        ByteBufferOp::Set | ByteBufferOp::Slice | ByteBufferOp::Patch { .. } => 3,
                    };
                    if args.len() != expected_count {
                        return Err(format!(
                            "function `{}` block {} ByteBuffer {:?} expects {expected_count} operands, got {}",
                            function.name, block.id, op, args.len()
                        ));
                    }
                    let expected_result = match op {
                        ByteBufferOp::New => Ty::Named("ByteBuffer".to_string(), vec![]),
                        ByteBufferOp::Clone => Ty::Named("ByteBuffer".to_string(), vec![]),
                        ByteBufferOp::Slice => Ty::Result(
                            Box::new(Ty::Named("ByteBufferView".to_string(), vec![])),
                            Box::new(Ty::String),
                        ),
                        ByteBufferOp::Snapshot => Ty::List(Box::new(Ty::Int)),
                        ByteBufferOp::Write { .. } => {
                            Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
                        }
                        ByteBufferOp::Patch { scalar, .. } => {
                            Ty::Result(Box::new(scalar.ty()), Box::new(Ty::String))
                        }
                        ByteBufferOp::Align => Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                        ByteBufferOp::Length
                        | ByteBufferOp::Capacity
                        | ByteBufferOp::Append
                        | ByteBufferOp::Get
                        | ByteBufferOp::Set
                        | ByteBufferOp::Release => Ty::Int,
                        ByteBufferOp::ViewLength
                        | ByteBufferOp::ViewGet
                        | ByteBufferOp::ViewRelease => Ty::Int,
                    };
                    if ty.inner != expected_result {
                        return Err(format!(
                            "function `{}` block {} ByteBuffer {:?} result is `{}`, expected `{expected_result}`",
                            function.name, block.id, op, ty.inner
                        ));
                    }
                    let expected_types: Vec<Ty> = match op {
                        ByteBufferOp::New => vec![Ty::Int],
                        ByteBufferOp::Clone => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![])]
                        }
                        ByteBufferOp::Slice => vec![
                            Ty::Named("ByteBuffer".to_string(), vec![]),
                            Ty::Int,
                            Ty::Int,
                        ],
                        ByteBufferOp::ViewLength | ByteBufferOp::ViewRelease => {
                            vec![Ty::Named("ByteBufferView".to_string(), vec![])]
                        }
                        ByteBufferOp::ViewGet => {
                            vec![Ty::Named("ByteBufferView".to_string(), vec![]), Ty::Int]
                        }
                        ByteBufferOp::Append => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![]), Ty::Int]
                        }
                        ByteBufferOp::Get => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![]), Ty::Int]
                        }
                        ByteBufferOp::Write { scalar, .. } => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![]), scalar.ty()]
                        }
                        ByteBufferOp::Set => vec![
                            Ty::Named("ByteBuffer".to_string(), vec![]),
                            Ty::Int,
                            Ty::Int,
                        ],
                        ByteBufferOp::Patch { scalar, .. } => vec![
                            Ty::Named("ByteBuffer".to_string(), vec![]),
                            Ty::Int,
                            scalar.ty(),
                        ],
                        ByteBufferOp::Align => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![]), Ty::Int]
                        }
                        ByteBufferOp::Length
                        | ByteBufferOp::Capacity
                        | ByteBufferOp::Snapshot
                        | ByteBufferOp::Release => {
                            vec![Ty::Named("ByteBuffer".to_string(), vec![])]
                        }
                    };
                    for (arg, expected) in args.iter().zip(expected_types) {
                        let actual = types.get(arg).ok_or_else(|| {
                            format!(
                                "function `{}` block {} ByteBuffer operand {} has no type",
                                function.name, block.id, arg
                            )
                        })?;
                        if actual != &expected {
                            return Err(format!(
                                "function `{}` block {} ByteBuffer {:?} expects `{expected}` operand, got `{actual}`",
                                function.name, block.id, op
                            ));
                        }
                    }
                }
                Instr::OrderedCollection {
                    op,
                    args,
                    ty,
                    key_ty,
                    value_ty,
                    key_kind,
                    compare_func,
                    ..
                } => {
                    use crate::nir::instr::OrderedCollectionOp as Op;
                    let is_map = matches!(
                        op,
                        Op::MapNew
                            | Op::MapLength
                            | Op::MapInsert
                            | Op::MapContains
                            | Op::MapGetOr
                            | Op::MapRemove
                            | Op::MapKeyAt
                            | Op::MapValueAt
                            | Op::MapRelease
                    );
                    let map_ty = Ty::Named(
                        "OrderedMap".to_string(),
                        vec![key_ty.clone(), value_ty.clone().unwrap_or(Ty::Error)],
                    );
                    let set_ty = Ty::Named("OrderedSet".to_string(), vec![key_ty.clone()]);
                    let collection_ty = if is_map { &map_ty } else { &set_ty };
                    let expected_result = match op {
                        Op::MapNew => map_ty.clone(),
                        Op::MapLength | Op::SetLength => Ty::Int,
                        Op::MapInsert
                        | Op::MapContains
                        | Op::MapRemove
                        | Op::SetInsert
                        | Op::SetContains
                        | Op::SetRemove => Ty::Bool,
                        Op::MapGetOr => value_ty.clone().unwrap_or(Ty::Error),
                        Op::MapKeyAt | Op::SetAt => key_ty.clone(),
                        Op::MapValueAt => value_ty.clone().unwrap_or(Ty::Error),
                        Op::MapRelease | Op::SetRelease => Ty::Int,
                        Op::SetNew => set_ty.clone(),
                    };
                    if ty.inner != expected_result {
                        return Err(format!(
                            "function `{}` block {} ordered collection {:?} result is `{}`, expected `{expected_result}`",
                            function.name, block.id, op, ty.inner
                        ));
                    }
                    let expected_types = match op {
                        Op::MapNew | Op::SetNew => vec![],
                        Op::MapLength | Op::MapRelease => vec![map_ty.clone()],
                        Op::SetLength | Op::SetRelease => vec![set_ty.clone()],
                        Op::MapInsert => vec![
                            map_ty.clone(),
                            key_ty.clone(),
                            value_ty.clone().unwrap_or(Ty::Error),
                        ],
                        Op::MapContains | Op::MapRemove => vec![map_ty.clone(), key_ty.clone()],
                        Op::MapGetOr => vec![
                            map_ty.clone(),
                            key_ty.clone(),
                            value_ty.clone().unwrap_or(Ty::Error),
                        ],
                        Op::MapKeyAt | Op::MapValueAt => vec![map_ty.clone(), Ty::Int],
                        Op::SetInsert | Op::SetContains | Op::SetRemove => {
                            vec![set_ty.clone(), key_ty.clone()]
                        }
                        Op::SetAt => vec![set_ty.clone(), Ty::Int],
                    };
                    if args.len() != expected_types.len() {
                        return Err(format!(
                            "function `{}` block {} ordered collection {:?} expects {} operands, got {}",
                            function.name,
                            block.id,
                            op,
                            expected_types.len(),
                            args.len()
                        ));
                    }
                    for (arg, expected) in args.iter().zip(expected_types) {
                        let actual = types.get(arg).ok_or_else(|| {
                            format!(
                                "function `{}` block {} ordered collection operand {} has no type",
                                function.name, block.id, arg
                            )
                        })?;
                        if actual != &expected {
                            return Err(format!(
                                "function `{}` block {} ordered collection {:?} expects `{expected}` operand, got `{actual}`",
                                function.name, block.id, op
                            ));
                        }
                    }
                    let expected_key_kind = match key_ty {
                        Ty::Int | Ty::Int8 | Ty::Int16 | Ty::Int32 => 0,
                        Ty::UInt | Ty::UInt8 | Ty::UInt16 | Ty::UInt32 => 1,
                        Ty::Bool => 2,
                        Ty::Char => 3,
                        Ty::String => 4,
                        Ty::Unit => 5,
                        _ => 6,
                    };
                    if *key_kind != expected_key_kind {
                        return Err(format!(
                            "function `{}` block {} ordered collection key kind {} does not match `{key_ty}`",
                            function.name, block.id, key_kind
                        ));
                    }
                    if expected_key_kind == 6 && compare_func.is_none() {
                        return Err(format!(
                            "function `{}` block {} ordered collection custom key `{key_ty}` has no Ord comparator",
                            function.name, block.id
                        ));
                    }
                    if value_ty.is_none() && is_map {
                        return Err(format!(
                            "function `{}` block {} ordered Map operation has no value type",
                            function.name, block.id
                        ));
                    }
                }
                Instr::RawAlloc { bytes, ty, .. } => {
                    let size_ty = types.get(bytes).ok_or_else(|| {
                        format!(
                            "function `{}` block {} raw allocation has no size type",
                            function.name, block.id
                        )
                    })?;
                    if size_ty != &Ty::Int || !ty.inner.is_raw_ptr() {
                        return Err(format!(
                            "function `{}` block {} raw allocation expects an Int size and pointer result",
                            function.name, block.id
                        ));
                    }
                }
                Instr::RawRealloc { ptr, bytes, ty, .. } => {
                    let pointer_ty = types.get(ptr).ok_or_else(|| {
                        format!(
                            "function `{}` block {} raw reallocation has no pointer type",
                            function.name, block.id
                        )
                    })?;
                    let size_ty = types.get(bytes).ok_or_else(|| {
                        format!(
                            "function `{}` block {} raw reallocation has no size type",
                            function.name, block.id
                        )
                    })?;
                    if !pointer_ty.is_raw_ptr() || size_ty != &Ty::Int || !ty.inner.is_raw_ptr() {
                        return Err(format!(
                            "function `{}` block {} raw reallocation expects pointer and Int operands with pointer result",
                            function.name, block.id
                        ));
                    }
                }
                Instr::RawFree { ptr } => {
                    let pointer_ty = types.get(ptr).ok_or_else(|| {
                        format!(
                            "function `{}` block {} raw free has no pointer type",
                            function.name, block.id
                        )
                    })?;
                    if !pointer_ty.is_raw_ptr() {
                        return Err(format!(
                            "function `{}` block {} raw free expects a pointer",
                            function.name, block.id
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    Ok(())
}

fn declared_value_type(instruction: &Instr) -> Option<(ValueId, Ty)> {
    let ty = match instruction {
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
        | Instr::Bitwise { dst, ty, .. }
        | Instr::StackAlloc { dst, ty }
        | Instr::Load { dst, ty, .. }
        | Instr::RawAlloc { dst, ty, .. }
        | Instr::RawRealloc { dst, ty, .. }
        | Instr::ByteBuffer { dst, ty, .. }
        | Instr::OrderedCollection { dst, ty, .. }
        | Instr::HeapAlloc { dst, ty, .. }
        | Instr::ArcLoad { dst, ty, .. }
        | Instr::WeakCreate { dst, ty, .. }
        | Instr::WeakLoad { dst, ty, .. }
        | Instr::UnownedCreate { dst, ty, .. }
        | Instr::UnownedLoad { dst, ty, .. }
        | Instr::StructNew { dst, ty, .. }
        | Instr::FieldGet { dst, ty, .. }
        | Instr::ListIndex { dst, ty, .. }
        | Instr::EnumPayload { dst, ty, .. }
        | Instr::EnumNew { dst, ty, .. }
        | Instr::FuncRef { dst, ty, .. }
        | Instr::Call {
            dst, ret_ty: ty, ..
        }
        | Instr::CallIndirect {
            dst, ret_ty: ty, ..
        }
        | Instr::StaticLoad { dst, ty, .. }
        | Instr::ResultOk { dst, ty, .. }
        | Instr::ResultErr { dst, ty, .. }
        | Instr::TryUnwrap { dst, ty, .. }
        | Instr::OptionSome { dst, ty, .. }
        | Instr::OptionNone { dst, ty }
        | Instr::Phi { dst, ty, .. }
        | Instr::ClosureNew { dst, ty, .. }
        | Instr::ClosureCall {
            dst, ret_ty: ty, ..
        } => (*dst, ty.inner.clone()),
        Instr::ClosureEnvGet { dst, ty, .. } => (*dst, ty.inner.clone()),
        Instr::Cast { dst, to_ty, .. } => (*dst, to_ty.inner.clone()),
        Instr::PointerDifference { dst, .. } => (*dst, Ty::Int),
        Instr::Const { dst, value, ty } => {
            let ty = match &ty.inner {
                Ty::Unknown => match value {
                    ConstValue::Int(_) => Ty::Int,
                    ConstValue::Float(_) => Ty::Float,
                    ConstValue::Bool(_) => Ty::Bool,
                    ConstValue::Char(_) => Ty::Char,
                    ConstValue::String(_) => Ty::String,
                    ConstValue::Null => Ty::Pointer(Box::new(Ty::Unknown), false),
                    ConstValue::Unit => Ty::Unit,
                },
                known => known.clone(),
            };
            (*dst, ty)
        }
        Instr::Not { dst, .. } | Instr::ICmp { dst, .. } | Instr::FCmp { dst, .. } => {
            (*dst, Ty::Bool)
        }
        Instr::ListLen { dst, .. } | Instr::EnumTag { dst, .. } => (*dst, Ty::Int),
        Instr::LayoutOf { dst, .. } => (*dst, Ty::Int),
        Instr::ListAppend {
            dst, element_ty, ..
        } => (*dst, Ty::List(Box::new(element_ty.inner.clone()))),
        Instr::ProcessArgs { dst } => (*dst, Ty::List(Box::new(Ty::String))),
        Instr::FsExists { dst, .. } => (*dst, Ty::Bool),
        Instr::FsReadBytes { dst, .. } => (
            *dst,
            Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String)),
        ),
        Instr::FsWriteBytes { dst, .. } => {
            (*dst, Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)))
        }
        Instr::TimeMonoMs { dst }
        | Instr::TimeUnixMs { dst }
        | Instr::RngSeed { dst, .. }
        | Instr::RngNext { dst, .. } => (*dst, Ty::Int),
        Instr::Move { .. }
        | Instr::FieldSet { .. }
        | Instr::Store { .. }
        | Instr::RawFree { .. } => return None,
        Instr::ArcId { dst, .. } => (*dst, Ty::Int),
        _ => return None,
    };
    Some(ty)
}

pub(crate) fn defined_value(instruction: &Instr) -> Option<ValueId> {
    match instruction {
        Instr::Add { dst, .. }
        | Instr::Sub { dst, .. }
        | Instr::PointerOffset { dst, .. }
        | Instr::PointerDifference { dst, .. }
        | Instr::Mul { dst, .. }
        | Instr::Div { dst, .. }
        | Instr::Rem { dst, .. }
        | Instr::ICmp { dst, .. }
        | Instr::FCmp { dst, .. }
        | Instr::Neg { dst, .. }
        | Instr::Not { dst, .. }
        | Instr::BitNot { dst, .. }
        | Instr::Bitwise { dst, .. }
        | Instr::Cast { dst, .. }
        | Instr::Const { dst, .. }
        | Instr::StackAlloc { dst, .. }
        | Instr::Load { dst, .. }
        | Instr::RawAlloc { dst, .. }
        | Instr::RawRealloc { dst, .. }
        | Instr::ByteBuffer { dst, .. }
        | Instr::OrderedCollection { dst, .. }
        | Instr::Move { dst, .. }
        | Instr::HeapAlloc { dst, .. }
        | Instr::ArcLoad { dst, .. }
        | Instr::StaticLoad { dst, .. }
        | Instr::ArcId { dst, .. }
        | Instr::WeakCreate { dst, .. }
        | Instr::WeakLoad { dst, .. }
        | Instr::UnownedCreate { dst, .. }
        | Instr::UnownedLoad { dst, .. }
        | Instr::StructNew { dst, .. }
        | Instr::FieldGet { dst, .. }
        | Instr::FieldSet { dst, .. }
        | Instr::ListLen { dst, .. }
        | Instr::ListIndex { dst, .. }
        | Instr::ListAppend { dst, .. }
        | Instr::EnumTag { dst, .. }
        | Instr::EnumPayload { dst, .. }
        | Instr::EnumNew { dst, .. }
        | Instr::LayoutOf { dst, .. }
        | Instr::FuncRef { dst, .. }
        | Instr::Call { dst, .. }
        | Instr::CallIndirect { dst, .. }
        | Instr::FsExists { dst, .. }
        | Instr::HttpSend { dst, .. }
        | Instr::HttpServerListen { dst, .. }
        | Instr::DbOpen { dst, .. }
        | Instr::DbExec { dst, .. }
        | Instr::DbQuery { dst, .. }
        | Instr::DbClose { dst, .. }
        | Instr::FsRead { dst, .. }
        | Instr::FsWrite { dst, .. }
        | Instr::FsReadBytes { dst, .. }
        | Instr::FsWriteBytes { dst, .. }
        | Instr::FsListDir { dst, .. }
        | Instr::FsModifiedMillis { dst, .. }
        | Instr::EnvGet { dst, .. }
        | Instr::ProcessArgs { dst }
        | Instr::ConfigGet { dst, .. }
        | Instr::DotenvLoad { dst, .. }
        | Instr::TimeMonoMs { dst }
        | Instr::TimeUnixMs { dst }
        | Instr::RngSeed { dst, .. }
        | Instr::RngNext { dst, .. }
        | Instr::ResultOk { dst, .. }
        | Instr::ResultErr { dst, .. }
        | Instr::TryUnwrap { dst, .. }
        | Instr::OptionSome { dst, .. }
        | Instr::OptionNone { dst, .. }
        | Instr::ToString { dst, .. }
        | Instr::Phi { dst, .. }
        | Instr::ClosureNew { dst, .. }
        | Instr::ClosureCall { dst, .. }
        | Instr::ClosureEnvGet { dst, .. } => Some(*dst),
        Instr::Store { .. }
        | Instr::RawFree { .. }
        | Instr::ArcRetain { .. }
        | Instr::ArcRelease { .. }
        | Instr::StaticStore { .. }
        | Instr::Print { .. }
        | Instr::Sleep { .. }
        | Instr::ProcessExit { .. }
        | Instr::IoWrite { .. }
        | Instr::IoWriteLn { .. }
        | Instr::EnvSet { .. }
        | Instr::LogEmit { .. }
        | Instr::HttpServerRegister { .. }
        | Instr::HttpServerShutdown { .. }
        | Instr::HttpServerServeLoop { .. }
        | Instr::TaskCancel { .. }
        | Instr::Branch { .. }
        | Instr::CondBranch { .. }
        | Instr::Switch { .. }
        | Instr::Return { .. }
        | Instr::Unreachable
        | Instr::EarlyReturn { .. }
        | Instr::ClosureRetain { .. }
        | Instr::WeakRetain { .. }
        | Instr::UnownedRetain { .. }
        | Instr::WeakRelease { .. }
        | Instr::UnownedRelease { .. }
        | Instr::ClosureRelease { .. } => None,
    }
}

fn used_values(instruction: &Instr) -> Vec<ValueId> {
    match instruction {
        Instr::Add { lhs, rhs, .. }
        | Instr::Sub { lhs, rhs, .. }
        | Instr::PointerDifference { lhs, rhs, .. }
        | Instr::Mul { lhs, rhs, .. }
        | Instr::Div { lhs, rhs, .. }
        | Instr::Rem { lhs, rhs, .. }
        | Instr::ICmp { lhs, rhs, .. }
        | Instr::FCmp { lhs, rhs, .. } => vec![*lhs, *rhs],
        Instr::Bitwise { lhs, rhs, .. } => vec![*lhs, *rhs],
        Instr::PointerOffset { base, elements, .. } => vec![*base, *elements],
        Instr::RawAlloc { bytes, .. } => vec![*bytes],
        Instr::RawRealloc { ptr, bytes, .. } => vec![*ptr, *bytes],
        Instr::ByteBuffer { args, .. } => args.clone(),
        Instr::OrderedCollection { args, .. } => args.clone(),
        Instr::Neg { src, .. }
        | Instr::Not { src, .. }
        | Instr::BitNot { src, .. }
        | Instr::Cast { src, .. }
        | Instr::Load { src, .. }
        | Instr::Move { src, .. }
        | Instr::HeapAlloc { src, .. }
        | Instr::ArcLoad { src, .. }
        | Instr::ArcId { src, .. }
        | Instr::ArcRetain { src }
        | Instr::ArcRelease { src }
        | Instr::StaticStore { src, .. }
        | Instr::WeakCreate { src, .. }
        | Instr::WeakLoad { src, .. }
        | Instr::UnownedCreate { src, .. }
        | Instr::UnownedLoad { src, .. }
        | Instr::ListLen { src, .. }
        | Instr::EnumTag { src, .. }
        | Instr::EnumPayload { src, .. }
        | Instr::HttpServerShutdown { server: src }
        | Instr::HttpServerServeLoop { server: src }
        | Instr::DbOpen { path: src, .. }
        | Instr::DbClose { handle: src, .. }
        | Instr::FsRead { path: src, .. }
        | Instr::FsReadBytes { path: src, .. }
        | Instr::FsListDir { path: src, .. }
        | Instr::FsModifiedMillis { path: src, .. }
        | Instr::EnvGet { name: src, .. }
        | Instr::DotenvLoad { path: src, .. }
        | Instr::RngNext { handle: src, .. }
        | Instr::TaskCancel { handle: src }
        | Instr::TryUnwrap { src, .. }
        | Instr::ToString { src, .. }
        | Instr::Print { val: src, .. }
        | Instr::Sleep { ms: src }
        | Instr::ProcessExit { code: src }
        | Instr::IoWrite { src }
        | Instr::IoWriteLn { src } => vec![*src],
        Instr::Store { val, ptr } => vec![*val, *ptr],
        Instr::RawFree { ptr } => vec![*ptr],
        Instr::FieldGet { obj, .. } => vec![*obj],
        Instr::FieldSet { obj, val, .. } => vec![*obj, *val],
        Instr::ListIndex { src, index, .. } => vec![*src, *index],
        Instr::ListAppend { src, value, .. } => vec![*src, *value],
        Instr::StructNew { fields, .. } => fields.clone(),
        Instr::EnumNew { tag, fields, .. } => {
            let mut values = Vec::with_capacity(fields.len() + 1);
            values.push(*tag);
            values.extend(fields.iter().copied());
            values
        }
        Instr::Call { args, .. } => args.clone(),
        Instr::CallIndirect { func_ptr, args, .. } => {
            let mut values = Vec::with_capacity(args.len() + 1);
            values.push(*func_ptr);
            values.extend(args.iter().copied());
            values
        }
        Instr::EnvSet { name, value } => vec![*name, *value],
        Instr::LogEmit { level, message } => vec![*level, *message],
        Instr::HttpServerRegister {
            server,
            method,
            path,
            handler,
        } => vec![*server, *method, *path, *handler],
        Instr::HttpSend {
            method,
            url,
            headers,
            body,
            ..
        } => vec![*method, *url, *headers, *body],
        Instr::HttpServerListen { port, .. } => vec![*port],
        Instr::DbExec {
            handle,
            sql,
            params,
            ..
        }
        | Instr::DbQuery {
            handle,
            sql,
            params,
            ..
        } => vec![*handle, *sql, *params],
        Instr::FsExists { path, .. } => vec![*path],
        Instr::FsWrite { path, contents, .. } => vec![*path, *contents],
        Instr::FsWriteBytes { path, bytes, .. } => vec![*path, *bytes],
        Instr::ConfigGet { path, key, .. } => vec![*path, *key],
        Instr::RngSeed { seed, .. } => vec![*seed],
        Instr::CondBranch { cond, .. } => vec![*cond],
        Instr::Switch { val, .. } => vec![*val],
        Instr::Return { val } => val.iter().copied().collect(),
        Instr::EarlyReturn { val } => vec![*val],
        Instr::ResultOk { val, .. }
        | Instr::ResultErr { val, .. }
        | Instr::OptionSome { val, .. } => vec![*val],
        Instr::Phi { incoming, .. } => incoming.iter().map(|(value, _)| *value).collect(),
        Instr::ClosureNew { captured, .. } => captured.clone(),
        Instr::ClosureCall { closure, args, .. } => {
            let mut values = Vec::with_capacity(args.len() + 1);
            values.push(*closure);
            values.extend(args.iter().copied());
            values
        }
        Instr::ClosureEnvGet { env, .. } => vec![*env],
        Instr::ClosureRetain { closure } | Instr::ClosureRelease { closure } => vec![*closure],
        Instr::WeakRetain { weak } | Instr::WeakRelease { weak } => vec![*weak],
        Instr::UnownedRetain { unowned } | Instr::UnownedRelease { unowned } => vec![*unowned],
        Instr::Const { .. }
        | Instr::ProcessArgs { .. }
        | Instr::StaticLoad { .. }
        | Instr::StackAlloc { .. }
        | Instr::LayoutOf { .. }
        | Instr::FuncRef { .. }
        | Instr::OptionNone { .. }
        | Instr::TimeMonoMs { .. }
        | Instr::TimeUnixMs { .. }
        | Instr::Branch { .. }
        | Instr::Unreachable => vec![],
    }
}

fn is_terminator(instruction: &Instr) -> bool {
    matches!(
        instruction,
        Instr::Branch { .. }
            | Instr::CondBranch { .. }
            | Instr::Switch { .. }
            | Instr::Return { .. }
            | Instr::Unreachable
            | Instr::EarlyReturn { .. }
    )
}

fn branch_targets(instruction: &Instr) -> Vec<BlockId> {
    match instruction {
        Instr::Branch { target } => vec![*target],
        Instr::CondBranch {
            then_block,
            else_block,
            ..
        } => vec![*then_block, *else_block],
        Instr::Switch { cases, default, .. } => cases
            .iter()
            .map(|(_, target)| *target)
            .chain(std::iter::once(*default))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nir::module::{Block, NirFunction};
    use crate::nir::types::{FuncId, FuncSig, Mode, NirTy};

    fn function_with_params(param_types: Vec<Ty>, return_ty: Ty) -> (NirFunction, Block) {
        let mode = Mode::Native;
        let params: Vec<_> = param_types
            .iter()
            .cloned()
            .map(|ty| NirTy::new(ty, mode))
            .collect();
        let function = NirFunction::new(
            FuncId(0),
            "probe".to_string(),
            FuncSig::new(params, NirTy::new(return_ty, mode), mode),
            "probe".to_string(),
            false,
        );
        (function, Block::new(BlockId(0)))
    }

    #[test]
    fn rejects_undefined_operands_with_function_and_instruction_location() {
        let (mut function, mut entry) = function_with_params(vec![], Ty::Int);
        entry.add_instr(Instr::Move {
            dst: ValueId(0),
            src: ValueId(99),
        });
        entry.set_terminator(Instr::Return {
            val: Some(ValueId(0)),
        });
        function.add_block(entry);

        let error = verify_function(&function).expect_err("undefined operand must be rejected");
        assert!(error.contains("probe"), "{error}");
        assert!(error.contains("instruction 0"), "{error}");
        assert!(error.contains("%99"), "{error}");
    }

    #[test]
    fn accepts_typed_unicode_string_index() {
        let (mut function, mut entry) = function_with_params(vec![Ty::String, Ty::Int], Ty::Char);
        entry.params = vec![
            (ValueId(0), NirTy::native(Ty::String)),
            (ValueId(1), NirTy::native(Ty::Int)),
        ];
        entry.add_instr(Instr::ListIndex {
            dst: ValueId(2),
            src: ValueId(0),
            index: ValueId(1),
            ty: NirTy::native(Ty::Char),
        });
        entry.set_terminator(Instr::Return {
            val: Some(ValueId(2)),
        });
        function.add_block(entry);

        verify_function(&function).expect("well-typed string indexing should verify");
    }

    #[test]
    fn rejects_string_index_with_unknown_result_type() {
        let (mut function, mut entry) = function_with_params(vec![Ty::String, Ty::Int], Ty::Char);
        entry.params = vec![
            (ValueId(0), NirTy::native(Ty::String)),
            (ValueId(1), NirTy::native(Ty::Int)),
        ];
        entry.add_instr(Instr::ListIndex {
            dst: ValueId(2),
            src: ValueId(0),
            index: ValueId(1),
            ty: NirTy::native(Ty::Unknown),
        });
        entry.set_terminator(Instr::Return {
            val: Some(ValueId(2)),
        });
        function.add_block(entry);

        let error = verify_function(&function).expect_err("unknown result type must be rejected");
        assert!(error.contains("ListIndex"), "{error}");
    }

    #[test]
    fn rejects_list_index_with_non_integer_index() {
        let list_ty = Ty::List(Box::new(Ty::Int));
        let (mut function, mut entry) =
            function_with_params(vec![list_ty.clone(), Ty::Bool], Ty::Int);
        entry.params = vec![
            (ValueId(0), NirTy::native(list_ty)),
            (ValueId(1), NirTy::native(Ty::Bool)),
        ];
        entry.add_instr(Instr::ListIndex {
            dst: ValueId(2),
            src: ValueId(0),
            index: ValueId(1),
            ty: NirTy::native(Ty::Int),
        });
        entry.set_terminator(Instr::Return {
            val: Some(ValueId(2)),
        });
        function.add_block(entry);

        let error = verify_function(&function).expect_err("non-Int indices must be rejected");
        assert!(
            error.contains("indexes with `Bool`, expected `Int`"),
            "{error}"
        );
    }

    #[test]
    fn rejects_list_index_with_mismatched_result_type() {
        let list_ty = Ty::List(Box::new(Ty::Int));
        let (mut function, mut entry) =
            function_with_params(vec![list_ty.clone(), Ty::Int], Ty::String);
        entry.params = vec![
            (ValueId(0), NirTy::native(list_ty)),
            (ValueId(1), NirTy::native(Ty::Int)),
        ];
        entry.add_instr(Instr::ListIndex {
            dst: ValueId(2),
            src: ValueId(0),
            index: ValueId(1),
            ty: NirTy::native(Ty::String),
        });
        entry.set_terminator(Instr::Return {
            val: Some(ValueId(2)),
        });
        function.add_block(entry);

        let error =
            verify_function(&function).expect_err("incorrect result types must be rejected");
        assert!(
            error.contains("ListIndex result is `String`, expected `Int`"),
            "{error}"
        );
    }
}

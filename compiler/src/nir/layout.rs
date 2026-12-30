use crate::hir::types::Ty;
use std::collections::{HashMap, HashSet};

/// Return the native size and alignment of a type in bytes.
pub fn type_layout(
    ty: &Ty,
    struct_fields: &HashMap<String, Vec<(String, Ty)>>,
    pointer_size: u64,
) -> Option<(u64, u64)> {
    fn layout(
        ty: &Ty,
        fields: &HashMap<String, Vec<(String, Ty)>>,
        pointer_size: u64,
        visiting: &mut HashSet<String>,
    ) -> Option<(u64, u64)> {
        let scalar = match ty {
            Ty::Bool | Ty::Unit | Ty::Int8 | Ty::UInt8 => Some((1, 1)),
            Ty::Int16 | Ty::UInt16 => Some((2, 2)),
            Ty::Int32 | Ty::UInt32 | Ty::Float32 | Ty::Char => Some((4, 4)),
            Ty::Int | Ty::UInt | Ty::Float | Ty::String | Ty::TaskHandle(_) => Some((8, 8)),
            Ty::Pointer(_, _) | Ty::Reference(_, _) | Ty::Fn(_, _) => {
                Some((pointer_size, pointer_size))
            }
            Ty::FixedArray(inner, len) => {
                layout(inner, fields, pointer_size, visiting).map(|(size, align)| {
                    (size.saturating_mul(*len as u64), align)
                })
            }
            Ty::Named(name, args)
                if name == "Ptr" && args.len() == 1
                    || name == "CFunction" && matches!(args.as_slice(), [Ty::Fn(_, _)]) =>
            {
                Some((pointer_size, pointer_size))
            }
            Ty::List(_) | Ty::Tuple(_) | Ty::Option(_) | Ty::Result(_, _) => Some((8, 8)),
            Ty::Named(name, _) => {
                let Some(fields_for_type) = fields.get(name) else {
                    return Some((pointer_size, pointer_size));
                };
                if !visiting.insert(name.clone()) {
                    return None;
                }
                let mut offset = 0u64;
                let mut max_alignment = 1u64;
                for (_, field_ty) in fields_for_type {
                    let (size, alignment) = layout(field_ty, fields, pointer_size, visiting)?;
                    offset = align_up(offset, alignment)?;
                    offset = offset.checked_add(size)?;
                    max_alignment = max_alignment.max(alignment);
                }
                visiting.remove(name);
                return Some((align_up(offset.max(1), max_alignment)?, max_alignment));
            }
            Ty::Unknown | Ty::Error => return None,
        };
        scalar
    }

    fn align_up(value: u64, alignment: u64) -> Option<u64> {
        value
            .checked_add(alignment.checked_sub(1)?)
            .map(|value| value & !(alignment - 1))
    }

    layout(ty, struct_fields, pointer_size, &mut HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_out_scalars_and_pointers() {
        let fields = HashMap::new();
        assert_eq!(type_layout(&Ty::Bool, &fields, 8), Some((1, 1)));
        assert_eq!(type_layout(&Ty::Float32, &fields, 8), Some((4, 4)));
        assert_eq!(
            type_layout(&Ty::Pointer(Box::new(Ty::Int), false), &fields, 4),
            Some((4, 4))
        );
    }

    #[test]
    fn lays_out_structs_with_padding_and_rejects_recursive_layouts() {
        let fields = HashMap::from([
            (
                "Point".to_string(),
                vec![
                    ("tag".to_string(), Ty::Int8),
                    ("x".to_string(), Ty::Float),
                ],
            ),
            (
                "Recursive".to_string(),
                vec![("next".to_string(), Ty::Named("Recursive".to_string(), vec![]))],
            ),
        ]);
        assert_eq!(
            type_layout(&Ty::Named("Point".to_string(), vec![]), &fields, 8),
            Some((16, 8))
        );
        assert_eq!(
            type_layout(&Ty::Named("Recursive".to_string(), vec![]), &fields, 8),
            None
        );
    }
}

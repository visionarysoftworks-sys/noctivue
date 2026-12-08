use std::fmt::Write as _;
use std::path::Path;

use wit_parser::{Resolve, Type, TypeDefKind, WorldItem, WorldKey};

#[derive(Debug)]
pub(crate) struct GeneratedBindings {
    pub noct: String,
    pub rust: String,
}

#[derive(Clone, Copy)]
enum ScalarType {
    Bool,
    S8,
    U8,
    S16,
    U16,
    S32,
    U32,
    S64,
    U64,
    F32,
    F64,
}

impl ScalarType {
    fn noct(self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::S8 => "Int8",
            Self::U8 => "UInt8",
            Self::S16 => "Int16",
            Self::U16 => "UInt16",
            Self::S32 => "Int32",
            Self::U32 => "UInt32",
            Self::S64 => "Int",
            Self::U64 => "UInt",
            Self::F32 => "Float32",
            Self::F64 => "Float",
        }
    }

    fn rust(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::S8 => "i8",
            Self::U8 => "u8",
            Self::S16 => "i16",
            Self::U16 => "u16",
            Self::S32 => "i32",
            Self::U32 => "u32",
            Self::S64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    fn value(self, expression: &str) -> String {
        let variant = match self {
            Self::Bool => "Bool",
            Self::S8 => "S8",
            Self::U8 => "U8",
            Self::S16 => "S16",
            Self::U16 => "U16",
            Self::S32 => "S32",
            Self::U32 => "U32",
            Self::S64 => "S64",
            Self::U64 => "U64",
            Self::F32 => "F32",
            Self::F64 => "F64",
        };
        format!("runtime_native::wasm::Value::{variant}({expression})")
    }

    fn value_type(self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::S8 => "S8",
            Self::U8 => "U8",
            Self::S16 => "S16",
            Self::U16 => "U16",
            Self::S32 => "S32",
            Self::U32 => "U32",
            Self::S64 => "S64",
            Self::U64 => "U64",
            Self::F32 => "F32",
            Self::F64 => "F64",
        }
    }
}

struct Binding {
    symbol: String,
    export: String,
    parameters: Vec<ScalarType>,
    result: Option<ScalarType>,
}

pub(crate) fn generate(
    wit_path: &Path,
    world_name: Option<&str>,
    expected_package: Option<&str>,
    dependency_name: &str,
    component_file: &str,
) -> Result<GeneratedBindings, String> {
    let mut resolve = Resolve::default();
    let (package_id, _) = resolve.push_path(wit_path).map_err(|error| {
        format!(
            "cannot parse WIT descriptor {}: {error}",
            wit_path.display()
        )
    })?;
    let actual_package = resolve.packages[package_id].name.to_string();
    if let Some(expected_package) = expected_package {
        let expected = normalize_package_name(expected_package);
        if expected != actual_package {
            return Err(format!(
                "WIT package mismatch: descriptor names `{expected_package}`, file declares `{actual_package}`"
            ));
        }
    }
    let world_id = resolve
        .select_world(&[package_id], world_name)
        .map_err(|error| format!("cannot select WIT world: {error}"))?;
    let world = &resolve.worlds[world_id];
    if !world.imports.is_empty() {
        return Err(format!(
            "WIT world `{}` imports host items; WASM package imports are not supported yet",
            world.name
        ));
    }

    let mut bindings = Vec::new();
    for (key, item) in &world.exports {
        let (export, function) = match (key, item) {
            (WorldKey::Name(name), WorldItem::Function(function)) => (name.as_str(), function),
            (_, WorldItem::Function(_)) => {
                return Err(format!(
                    "WIT world `{}` has an unnamed direct function export",
                    world.name
                ));
            }
            (WorldKey::Name(name), WorldItem::Interface { .. }) => {
                return Err(format!(
                    "WIT world `{}` exports interface `{name}`; only direct world functions are supported yet",
                    world.name
                ));
            }
            (_, WorldItem::Interface { .. }) => {
                return Err(format!(
                    "WIT world `{}` exports an unnamed interface; only direct world functions are supported yet",
                    world.name
                ));
            }
            (_, WorldItem::Type { .. }) => {
                return Err(format!(
                    "WIT world `{}` exports a type without a callable function",
                    world.name
                ));
            }
        };
        let parameters = function
            .params
            .iter()
            .map(|parameter| {
                scalar_type(&resolve, parameter.ty).map_err(|error| {
                    format!(
                        "WIT function `{}::{}` parameter `{}`: {error}",
                        world.name, export, parameter.name
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let result = function
            .result
            .map(|ty| {
                scalar_type(&resolve, ty).map_err(|error| {
                    format!("WIT function `{}::{}` result: {error}", world.name, export)
                })
            })
            .transpose()?;
        bindings.push(Binding {
            symbol: format!(
                "noct_wasm_{}_{}",
                encode_identifier(dependency_name),
                encode_identifier(export)
            ),
            export: export.to_string(),
            parameters,
            result,
        });
    }
    if bindings.is_empty() {
        return Err(format!(
            "WIT world `{}` has no supported direct function exports",
            world.name
        ));
    }

    Ok(GeneratedBindings {
        noct: generate_noct(&bindings),
        rust: generate_rust(&bindings, component_file),
    })
}

pub(crate) fn encode_identifier(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() {
            encoded.push(byte as char);
        } else {
            write!(encoded, "_{byte:02x}").expect("write to string");
        }
    }
    encoded
}

fn normalize_package_name(value: &str) -> String {
    match value.rsplit_once('/') {
        Some((name, version)) => format!("{name}@{version}"),
        None => value.to_string(),
    }
}

fn scalar_type(resolve: &Resolve, ty: Type) -> Result<ScalarType, String> {
    match ty {
        Type::Bool => Ok(ScalarType::Bool),
        Type::S8 => Ok(ScalarType::S8),
        Type::U8 => Ok(ScalarType::U8),
        Type::S16 => Ok(ScalarType::S16),
        Type::U16 => Ok(ScalarType::U16),
        Type::S32 => Ok(ScalarType::S32),
        Type::U32 => Ok(ScalarType::U32),
        Type::S64 => Ok(ScalarType::S64),
        Type::U64 => Ok(ScalarType::U64),
        Type::F32 => Ok(ScalarType::F32),
        Type::F64 => Ok(ScalarType::F64),
        Type::Id(id) => match &resolve.types[id].kind {
            TypeDefKind::Type(ty) => scalar_type(resolve, *ty),
            kind => Err(format!(
                "type `{}` is not a supported scalar (found {})",
                resolve.types[id].name.as_deref().unwrap_or("<anonymous>"),
                kind.as_str()
            )),
        },
        other => Err(format!("type `{other:?}` is not a supported scalar")),
    }
}

fn generate_noct(bindings: &[Binding]) -> String {
    let mut output = String::new();
    for binding in bindings {
        let parameters = binding
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("arg{index}: {}", ty.noct()))
            .collect::<Vec<_>>()
            .join(", ");
        let result = binding.result.map_or("Unit", ScalarType::noct);
        writeln!(
            output,
            "extern \"C\" fn {}({parameters}) -> {result}",
            binding.symbol
        )
        .expect("write to string");
    }
    output
}

fn generate_rust(bindings: &[Binding], component_file: &str) -> String {
    let mut output = String::new();
    for binding in bindings {
        let parameters = binding
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("arg{index}: {}", ty.rust()))
            .collect::<Vec<_>>()
            .join(", ");
        let argument_values = binding
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| ty.value(&format!("arg{index}")))
            .collect::<Vec<_>>()
            .join(", ");
        let result_types = binding
            .result
            .map(|ty| format!("runtime_native::wasm::ValueType::{}", ty.value_type()))
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let rust_result = binding.result.map_or("()", ScalarType::rust);
        writeln!(
            output,
            "#[no_mangle]\npub extern \"C\" fn {}({parameters}) -> {rust_result} {{",
            binding.symbol
        )
        .expect("write to string");
        writeln!(
            output,
            "    let results = runtime_native::wasm::invoke_sibling({component_file:?}, {:?}, &[{argument_values}], &[{result_types}])",
            binding.export
        )
        .expect("write to string");
        writeln!(
            output,
            "        .unwrap_or_else(|error| runtime_native::wasm::abort(error));"
        )
        .expect("write to string");
        if let Some(result) = binding.result {
            let variant = result.value_type();
            writeln!(
                output,
                "    match results.as_slice() {{ [runtime_native::wasm::Value::{variant}(value)] => *value, _ => runtime_native::wasm::abort(\"component result did not match declared WIT type\") }}"
            )
            .expect("write to string");
        } else {
            writeln!(
                output,
                "    if !results.is_empty() {{ runtime_native::wasm::abort(\"component returned an undeclared WIT result\"); }}"
            )
            .expect("write to string");
        }
        writeln!(output, "}}\n").expect("write to string");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("noctivue-wit-bindings-{}-{id}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_wit(source: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new();
        let path = scratch.0.join("world.wit");
        std::fs::write(&path, source).unwrap();
        (scratch, path)
    }

    #[test]
    fn generates_bindings_for_direct_scalar_world_functions() {
        let (_scratch, path) = write_wit(
            "package test:math@1.0.0;\nworld api {\n    export add: func(left: u32, right: u32) -> u32;\n}\n",
        );
        let generated = generate(
            &path,
            Some("api"),
            Some("test:math/1.0.0"),
            "math",
            "math.wasm",
        )
        .expect("generate WIT binding");
        assert!(generated
            .noct
            .contains("extern \"C\" fn noct_wasm_math_add(arg0: UInt32, arg1: UInt32) -> UInt32"));
        assert!(generated
            .rust
            .contains("runtime_native::wasm::Value::U32(arg0)"));
        assert!(generated.rust.contains("\"math.wasm\", \"add\""));
    }

    #[test]
    fn rejects_composite_types_and_interface_exports() {
        let (_scratch, path) = write_wit(
            "package test:types;\nworld api {\n    export values: func() -> list<u32>;\n}\n",
        );
        assert!(generate(&path, Some("api"), None, "types", "types.wasm")
            .expect_err("lists are unsupported")
            .contains("not a supported scalar"));

        let (_scratch, path) = write_wit(
            "package test:types;\ninterface api {\n    get: func() -> u32;\n}\nworld api-world {\n    export api;\n}\n",
        );
        assert!(
            generate(&path, Some("api-world"), None, "types", "types.wasm")
                .expect_err("nested interface exports are unsupported")
                .contains("only direct world functions")
        );
    }

    #[test]
    fn rejects_world_imports() {
        let (_scratch, path) = write_wit(
            "package test:imports;\nworld api {\n    import host: func();\n    export run: func();\n}\n",
        );
        assert!(
            generate(&path, Some("api"), None, "imports", "imports.wasm")
                .expect_err("host imports are unsupported")
                .contains("imports host items")
        );
    }

    #[test]
    fn rejects_a_descriptor_package_that_does_not_match_wit() {
        let (_scratch, path) = write_wit(
            "package test:math;\nworld api {\n    export add: func(left: u32, right: u32) -> u32;\n}\n",
        );
        assert!(
            generate(&path, Some("api"), Some("other:math"), "math", "math.wasm")
                .expect_err("package mismatch must be explicit")
                .contains("WIT package mismatch")
        );
    }
}

use serde::Deserialize;
use std::collections::HashSet;
use std::fmt::Write as _;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingSpec {
    version: u32,
    functions: Vec<FunctionSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FunctionSpec {
    name: String,
    export: String,
    #[serde(default)]
    parameters: Vec<ParameterSpec>,
    #[serde(default)]
    returns: Option<ValueType>,
    #[serde(default)]
    nullable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterSpec {
    name: String,
    ty: ValueType,
    #[serde(default)]
    nullable: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ValueType {
    Unit,
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    String,
}

impl ValueType {
    fn noct(self) -> &'static str {
        match self {
            Self::Unit => "Unit",
            Self::Bool => "Bool",
            Self::I8 => "Int8",
            Self::U8 => "UInt8",
            Self::I16 => "Int16",
            Self::U16 => "UInt16",
            Self::I32 => "Int32",
            Self::U32 => "UInt32",
            Self::I64 => "Int",
            Self::U64 => "UInt",
            Self::F32 => "Float32",
            Self::F64 => "Float",
            Self::String => "String",
        }
    }

    fn rust(self) -> &'static str {
        match self {
            Self::Unit => "()",
            Self::Bool => "bool",
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::String => "*mut u8",
        }
    }

    fn foreign_variant(self) -> &'static str {
        match self {
            Self::Unit => "Unit",
            Self::Bool => "Bool",
            Self::I8 => "I8",
            Self::U8 => "U8",
            Self::I16 => "I16",
            Self::U16 => "U16",
            Self::I32 => "I32",
            Self::U32 => "U32",
            Self::I64 => "I64",
            Self::U64 => "U64",
            Self::F32 => "F32",
            Self::F64 => "F64",
            Self::String => "String",
        }
    }

    fn protocol(self) -> &'static str {
        match self {
            Self::Unit => "unit",
            Self::Bool => "bool",
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::String => "string",
        }
    }
}

struct ValidatedBindings {
    spec: BindingSpec,
}

pub(crate) struct GeneratedBindings {
    pub noct: String,
    pub rust: String,
}

pub(crate) fn validate_bindings(json: &str) -> Result<(), String> {
    parse_bindings(json).map(|_| ())
}

pub(crate) fn generate_bindings(
    json: &str,
    package_name: &str,
    module: &str,
) -> Result<GeneratedBindings, String> {
    let bindings = parse_bindings(json)?;
    let package_id = crate::wasm_component::encode_identifier(package_name);
    let mut noct = String::new();
    let mut rust = String::new();
    for function in &bindings.spec.functions {
        let public_name = format!("noct_foreign_{}_{}", package_id, function.name);
        generate_noct_function(&mut noct, function, &public_name)?;
        generate_rust_function(&mut rust, function, &public_name, module)?;
    }
    Ok(GeneratedBindings { noct, rust })
}

fn parse_bindings(json: &str) -> Result<ValidatedBindings, String> {
    let spec: BindingSpec = serde_json::from_str(json)
        .map_err(|error| format!("invalid foreign-runtime bindings JSON: {error}"))?;
    if spec.version != 1 {
        return Err(format!(
            "unsupported foreign-runtime bindings version {}; only version 1 is supported",
            spec.version
        ));
    }
    if spec.functions.is_empty() {
        return Err("foreign-runtime bindings must declare at least one function".to_string());
    }

    let mut names = HashSet::new();
    for function in &spec.functions {
        validate_identifier(&function.name, "function name")?;
        if !names.insert(&function.name) {
            return Err(format!(
                "duplicate foreign-runtime binding function `{}`",
                function.name
            ));
        }
        if function.export.is_empty()
            || function
                .export
                .chars()
                .any(|character| character.is_control())
        {
            return Err(format!(
                "invalid JavaScript export name for `{}`",
                function.name
            ));
        }
        if function.nullable && function.returns.is_none() {
            return Err(format!(
                "foreign-runtime binding `{}` cannot declare a nullable Unit result",
                function.name
            ));
        }

        let mut parameter_names = HashSet::new();
        for parameter in &function.parameters {
            validate_identifier(&parameter.name, "parameter name")?;
            if !parameter_names.insert(&parameter.name) {
                return Err(format!(
                    "duplicate parameter `{}` in foreign-runtime binding `{}`",
                    parameter.name, function.name
                ));
            }
            if matches!(parameter.ty, ValueType::Unit) {
                return Err(format!(
                    "foreign-runtime binding `{}` parameter `{}` cannot have type Unit",
                    function.name, parameter.name
                ));
            }
        }
    }

    Ok(ValidatedBindings { spec })
}

fn validate_identifier(value: &str, description: &str) -> Result<(), String> {
    let mut characters = value.chars();
    let starts_valid = characters
        .next()
        .map(|character| character == '_' || character.is_ascii_alphabetic())
        .unwrap_or(false);
    if !starts_valid
        || !characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
    {
        return Err(format!("invalid foreign-runtime {description} `{value}`"));
    }
    Ok(())
}

fn result_noct_type(function: &FunctionSpec) -> String {
    let value = function
        .returns
        .map(ValueType::noct)
        .unwrap_or("Unit")
        .to_string();
    if function.nullable {
        format!("Result<Option<{value}>, String>")
    } else {
        format!("Result<{value}, String>")
    }
}

fn generate_noct_function(
    output: &mut String,
    function: &FunctionSpec,
    public_name: &str,
) -> Result<(), String> {
    let call_symbol = format!("{public_name}_call");
    let value_symbol = format!("{public_name}_value");
    let error_symbol = format!("{public_name}_error");
    let mut parameters = Vec::new();
    let mut call_parameters = Vec::new();
    for parameter in &function.parameters {
        let name = format!("arg_{}", parameter.name);
        let ty = if parameter.nullable {
            format!("Option<{}>", parameter.ty.noct())
        } else {
            parameter.ty.noct().to_string()
        };
        parameters.push(format!("{name}: {ty}"));
        if parameter.nullable {
            call_parameters.push(format!("{name}_present: Bool"));
            call_parameters.push(format!("{name}_value: {}", parameter.ty.noct()));
        } else {
            call_parameters.push(format!("{name}: {}", parameter.ty.noct()));
        }
    }

    writeln!(
        output,
        "extern \"C\" fn {call_symbol}({}) -> Int32",
        call_parameters.join(", ")
    )
    .expect("write to string");
    let return_type = function.returns.unwrap_or(ValueType::Unit);
    writeln!(
        output,
        "extern \"C\" fn {value_symbol}() -> {}",
        return_type.noct()
    )
    .expect("write to string");
    writeln!(output, "extern \"C\" fn {error_symbol}() -> String").expect("write to string");
    let safe_call_symbol = format!("{call_symbol}_safe");
    let safe_value_symbol = format!("{value_symbol}_safe");
    let safe_error_symbol = format!("{error_symbol}_safe");
    writeln!(
        output,
        "fn {safe_call_symbol}({}) -> Int32:",
        call_parameters.join(", ")
    )
    .expect("write to string");
    write_indented(output, 1, "var foreign_status: Int32 = 0");
    write_indented(output, 1, "unsafe:");
    let c_call_args = call_parameters
        .iter()
        .map(|parameter| parameter.split(':').next().unwrap_or(parameter).trim())
        .collect::<Vec<_>>()
        .join(", ");
    write_indented(
        output,
        2,
        &format!("foreign_status = {call_symbol}({c_call_args})"),
    );
    write_indented(output, 1, "foreign_status");
    writeln!(
        output,
        "fn {safe_value_symbol}() -> {}:",
        return_type.noct()
    )
    .expect("write to string");
    write_indented(
        output,
        1,
        &format!(
            "var foreign_value: {} = {}",
            return_type.noct(),
            default_value(return_type)
        ),
    );
    write_indented(output, 1, "unsafe:");
    write_indented(output, 2, &format!("foreign_value = {value_symbol}()"));
    write_indented(output, 1, "foreign_value");
    writeln!(output, "fn {safe_error_symbol}() -> String:").expect("write to string");
    write_indented(output, 1, "var foreign_error: String = \"\"");
    write_indented(output, 1, "unsafe:");
    write_indented(output, 2, &format!("foreign_error = {error_symbol}()"));
    write_indented(output, 1, "foreign_error");
    writeln!(
        output,
        "fn {public_name}({}) -> {}:",
        parameters.join(", "),
        result_noct_type(function)
    )
    .expect("write to string");
    generate_noct_dispatch(
        output,
        function,
        &safe_call_symbol,
        &safe_value_symbol,
        &safe_error_symbol,
        1,
        0,
    );
    output.push('\n');
    Ok(())
}

fn generate_noct_dispatch(
    output: &mut String,
    function: &FunctionSpec,
    call_symbol: &str,
    value_symbol: &str,
    error_symbol: &str,
    indent: usize,
    parameter_index: usize,
) {
    if parameter_index < function.parameters.len() {
        let parameter = &function.parameters[parameter_index];
        let name = format!("arg_{}", parameter.name);
        if parameter.nullable {
            let present = format!("foreign_arg_{parameter_index}_present");
            let value = format!("foreign_arg_{parameter_index}_value");
            write_indented(output, indent, &format!("match {name}:"));
            write_indented(output, indent + 1, &format!("Some({value}):"));
            let mut bindings = vec![(parameter_index, present.clone(), value.clone())];
            generate_noct_dispatch_with_bindings(
                output,
                function,
                call_symbol,
                value_symbol,
                error_symbol,
                indent + 2,
                parameter_index + 1,
                &mut bindings,
            );
            write_indented(output, indent + 1, "None:");
            bindings[0] = (
                parameter_index,
                "false".to_string(),
                default_value(parameter.ty),
            );
            generate_noct_dispatch_with_bindings(
                output,
                function,
                call_symbol,
                value_symbol,
                error_symbol,
                indent + 2,
                parameter_index + 1,
                &mut bindings,
            );
        } else {
            generate_noct_dispatch_with_bindings(
                output,
                function,
                call_symbol,
                value_symbol,
                error_symbol,
                indent,
                parameter_index + 1,
                &mut Vec::new(),
            );
        }
    } else {
        generate_noct_leaf(
            output,
            function,
            call_symbol,
            value_symbol,
            error_symbol,
            indent,
            &[],
        );
    }
}

fn generate_noct_dispatch_with_bindings(
    output: &mut String,
    function: &FunctionSpec,
    call_symbol: &str,
    value_symbol: &str,
    error_symbol: &str,
    indent: usize,
    parameter_index: usize,
    bindings: &mut Vec<(usize, String, String)>,
) {
    if parameter_index == function.parameters.len() {
        generate_noct_leaf(
            output,
            function,
            call_symbol,
            value_symbol,
            error_symbol,
            indent,
            bindings,
        );
        return;
    }
    let parameter = &function.parameters[parameter_index];
    if parameter.nullable {
        let name = format!("arg_{}", parameter.name);
        let present = format!("foreign_arg_{parameter_index}_present");
        let value = format!("foreign_arg_{parameter_index}_value");
        write_indented(output, indent, &format!("match {name}:"));
        write_indented(output, indent + 1, &format!("Some({value}):"));
        bindings.push((parameter_index, present.clone(), value.clone()));
        generate_noct_dispatch_with_bindings(
            output,
            function,
            call_symbol,
            value_symbol,
            error_symbol,
            indent + 2,
            parameter_index + 1,
            bindings,
        );
        bindings.pop();
        write_indented(output, indent + 1, "None:");
        bindings.push((
            parameter_index,
            "false".to_string(),
            default_value(parameter.ty),
        ));
        generate_noct_dispatch_with_bindings(
            output,
            function,
            call_symbol,
            value_symbol,
            error_symbol,
            indent + 2,
            parameter_index + 1,
            bindings,
        );
        bindings.pop();
    } else {
        generate_noct_dispatch_with_bindings(
            output,
            function,
            call_symbol,
            value_symbol,
            error_symbol,
            indent,
            parameter_index + 1,
            bindings,
        );
    }
}

fn generate_noct_leaf(
    output: &mut String,
    function: &FunctionSpec,
    call_symbol: &str,
    value_symbol: &str,
    error_symbol: &str,
    indent: usize,
    bindings: &[(usize, String, String)],
) {
    let mut call_args = Vec::new();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if parameter.nullable {
            let (present, value) = bindings
                .iter()
                .find(|(bound_index, _, _)| *bound_index == index)
                .map(|(_, present, value)| (present.as_str(), value.as_str()))
                .expect("nullable parameter binding is generated");
            call_args.push(if present == "false" {
                "false".to_string()
            } else {
                "true".to_string()
            });
            call_args.push(value.to_string());
        } else {
            call_args.push(format!("arg_{}", parameter.name));
        }
    }
    write_indented(
        output,
        indent,
        &format!("let status = {call_symbol}({})", call_args.join(", ")),
    );
    if function.nullable {
        write_indented(output, indent, "match status:");
        write_indented(output, indent + 1, "0:");
        write_indented(
            output,
            indent + 2,
            &format!("return Ok(Some({value_symbol}()))"),
        );
        write_indented(output, indent + 1, "1:");
        write_indented(output, indent + 2, "return Ok(None)");
        write_indented(output, indent + 1, "_:");
        write_indented(output, indent + 2, &format!("return Err({error_symbol}())"));
    } else {
        write_indented(output, indent, "if status == 0:");
        write_indented(output, indent + 1, &format!("return Ok({value_symbol}())"));
        write_indented(output, indent, "else:");
        write_indented(output, indent + 1, &format!("return Err({error_symbol}())"));
    }
}

fn default_value(ty: ValueType) -> String {
    match ty {
        ValueType::Bool => "false".to_string(),
        ValueType::I8
        | ValueType::U8
        | ValueType::I16
        | ValueType::U16
        | ValueType::I32
        | ValueType::U32
        | ValueType::I64
        | ValueType::U64
        | ValueType::F32
        | ValueType::F64 => "0".to_string(),
        ValueType::String => "\"\"".to_string(),
        ValueType::Unit => "()".to_string(),
    }
}

fn write_indented(output: &mut String, indent: usize, line: &str) {
    for _ in 0..indent {
        output.push_str("    ");
    }
    writeln!(output, "{line}").expect("write to string");
}

fn generate_rust_function(
    output: &mut String,
    function: &FunctionSpec,
    public_name: &str,
    module: &str,
) -> Result<(), String> {
    let call_symbol = format!("{public_name}_call");
    let value_symbol = format!("{public_name}_value");
    let error_symbol = format!("{public_name}_error");
    let return_type = function.returns.unwrap_or(ValueType::Unit);
    let mut parameters = Vec::new();
    let mut argument_builders = Vec::new();
    let mut conversions = String::new();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if parameter.nullable {
            parameters.push(format!("arg_{index}_present: u8"));
            parameters.push(format!("arg_{index}_value: {}", parameter.ty.rust()));
            let converted = rust_argument_value(parameter.ty, &format!("arg_{index}_value"));
            writeln!(
                conversions,
                "    let arg_{index} = if arg_{index}_present == 0 {{\n\
                 \x20       runtime_native::foreign_runtime::ForeignValue::Null\n\
                 \x20   }} else {{\n\
                 \x20       {converted}\n\
                 \x20   }};"
            )
            .expect("write to string");
        } else {
            parameters.push(format!("arg_{index}: {}", parameter.ty.rust()));
            let converted = rust_argument_value(parameter.ty, &format!("arg_{index}"));
            writeln!(conversions, "    let arg_{index} = {converted};").expect("write to string");
        }
        argument_builders.push(format!("arg_{index}"));
    }

    writeln!(
        output,
        "#[no_mangle]\npub extern \"C\" fn {call_symbol}({}) -> i32 {{",
        parameters.join(", ")
    )
    .expect("write to string");
    output.push_str(&conversions);
    writeln!(
        output,
        "    let arguments: [runtime_native::foreign_runtime::ForeignValue; {}] = [{}];",
        function.parameters.len(),
        argument_builders.join(", ")
    )
    .expect("write to string");
    writeln!(
        output,
        "    let result = runtime_native::foreign_runtime::invoke({:?}, {:?}, &arguments, {:?});\n\
         \x20   runtime_native::foreign_runtime::record_result(result)\n\
         }}",
        module,
        function.export,
        return_type.protocol()
    )
    .expect("write to string");

    writeln!(
        output,
        "#[no_mangle]\npub extern \"C\" fn {value_symbol}() -> {} {{",
        return_type.rust()
    )
    .expect("write to string");
    let getter = match return_type {
        ValueType::Unit => {
            "Ok(runtime_native::foreign_runtime::ForeignValue::Unit) => ()".to_string()
        }
        ValueType::String => {
            "Ok(runtime_native::foreign_runtime::ForeignValue::String(value)) => runtime_native::make_noct_string(&value)".to_string()
        }
        _ => format!(
            "Ok(runtime_native::foreign_runtime::ForeignValue::{}(value)) => value",
            return_type.foreign_variant()
        ),
    };
    writeln!(
        output,
        "    match runtime_native::foreign_runtime::last_value() {{\n\
         \x20       {},\n\
         \x20       Ok(_) => runtime_native::foreign_runtime::fail(\"foreign-runtime result type mismatch\"),\n\
         \x20       Err(error) => runtime_native::foreign_runtime::fail(&error),\n\
         \x20   }}\n\
         }}",
        getter
    )
    .expect("write to string");
    writeln!(
        output,
        "#[no_mangle]\npub extern \"C\" fn {error_symbol}() -> *mut u8 {{\n\
         \x20   runtime_native::make_noct_string(&runtime_native::foreign_runtime::last_error())\n\
         }}"
    )
    .expect("write to string");
    Ok(())
}

fn rust_argument_value(ty: ValueType, value: &str) -> String {
    if ty == ValueType::String {
        return format!(
            "match unsafe {{ runtime_native::read_noct_string({value}) }} {{\n\
             \x20       Ok(value) => runtime_native::foreign_runtime::ForeignValue::String(value),\n\
             \x20       Err(error) => return runtime_native::foreign_runtime::record_result(Err(error)),\n\
             \x20   }}"
        );
    }
    if ty == ValueType::Bool {
        return format!("runtime_native::foreign_runtime::ForeignValue::Bool({value})");
    }
    format!(
        "runtime_native::foreign_runtime::ForeignValue::{}({value})",
        ty.foreign_variant()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"{
        "version": 1,
        "functions": [
            {
                "name": "compare_versions",
                "export": "compare",
                "parameters": [
                    {"name": "left", "ty": "string"},
                    {"name": "right", "ty": "string"}
                ],
                "returns": "i32"
            }
        ]
    }"#;

    #[test]
    fn validates_versioned_scalar_bindings() {
        validate_bindings(VALID).expect("valid v1 bindings");
    }

    #[test]
    fn generates_typed_noct_and_rust_glue() {
        let generated = generate_bindings(VALID, "semver-js", "./noct_modules/semver-js/index.js")
            .expect("valid bindings");
        assert!(generated
            .noct
            .contains("fn noct_foreign_semver_2djs_compare_versions"));
        assert!(generated.noct.contains("Result<Int32, String>"));
        assert!(generated
            .rust
            .contains("runtime_native::foreign_runtime::invoke"));
        assert!(generated.rust.contains("\"compare\""));
        assert!(generated.rust.contains("ForeignValue::String(value)"));
    }

    #[test]
    fn nullable_inputs_and_results_use_option_and_null_protocol() {
        let json = r#"{"version":1,"functions":[{"name":"lookup","export":"lookup","parameters":[{"name":"key","ty":"string","nullable":true}],"returns":"string","nullable":true}]}"#;
        let generated = generate_bindings(json, "optional", "./optional.js").unwrap();
        assert!(generated.noct.contains("Option<String>"));
        assert!(generated.noct.contains("Result<Option<String>, String>"));
        assert!(generated.noct.contains("Some(foreign_arg_0_value)"));
        assert!(generated.rust.contains("ForeignValue::Null"));
    }

    #[test]
    fn rejects_unknown_fields_versions_types_and_duplicate_names() {
        let unknown_field = r#"{"version":1,"functions":[],"entrypoint":"./main.js"}"#;
        assert!(validate_bindings(unknown_field)
            .unwrap_err()
            .contains("unknown field"));

        let wrong_version = r#"{"version":2,"functions":[{"name":"valid","export":"valid"}]}"#;
        assert!(validate_bindings(wrong_version)
            .unwrap_err()
            .contains("only version 1"));

        let unsupported_type =
            r#"{"version":1,"functions":[{"name":"valid","export":"valid","returns":"promise"}]}"#;
        assert!(validate_bindings(unsupported_type)
            .unwrap_err()
            .contains("unknown variant"));

        let duplicate_name = r#"{"version":1,"functions":[{"name":"valid","export":"valid"},{"name":"valid","export":"other"}]}"#;
        assert!(validate_bindings(duplicate_name)
            .unwrap_err()
            .contains("duplicate foreign-runtime binding"));
    }

    #[test]
    fn rejects_invalid_identifiers_duplicate_parameters_and_nullable_unit() {
        let invalid_name = r#"{"version":1,"functions":[{"name":"not-valid","export":"valid"}]}"#;
        assert!(validate_bindings(invalid_name)
            .unwrap_err()
            .contains("invalid foreign-runtime function name"));

        let duplicate_parameter = r#"{"version":1,"functions":[{"name":"valid","export":"valid","parameters":[{"name":"value","ty":"string"},{"name":"value","ty":"string"}]}]}"#;
        assert!(validate_bindings(duplicate_parameter)
            .unwrap_err()
            .contains("duplicate parameter"));

        let nullable_unit =
            r#"{"version":1,"functions":[{"name":"valid","export":"valid","nullable":true}]}"#;
        assert!(validate_bindings(nullable_unit)
            .unwrap_err()
            .contains("nullable Unit"));
    }
}

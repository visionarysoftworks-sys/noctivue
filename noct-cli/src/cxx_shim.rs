use serde::Deserialize;
use std::collections::HashSet;
use std::fmt::Write as _;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingSpec {
    version: u32,
    library: String,
    headers: Vec<String>,
    #[serde(default)]
    functions: Vec<FunctionSpec>,
    #[serde(default)]
    classes: Vec<ClassSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FunctionSpec {
    name: String,
    cpp_name: String,
    #[serde(default)]
    parameters: Vec<ParameterSpec>,
    returns: CxxType,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClassSpec {
    name: String,
    cpp_type: String,
    #[serde(default)]
    constructor: Vec<ParameterSpec>,
    #[serde(default)]
    methods: Vec<MethodSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MethodSpec {
    name: String,
    #[serde(default)]
    cpp_name: Option<String>,
    #[serde(default)]
    parameters: Vec<ParameterSpec>,
    returns: CxxType,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterSpec {
    name: String,
    ty: CxxType,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CxxType {
    Void,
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
}

impl CxxType {
    fn cpp(self) -> &'static str {
        match self {
            Self::Void => "void",
            Self::Bool => "bool",
            Self::I8 => "std::int8_t",
            Self::U8 => "std::uint8_t",
            Self::I16 => "std::int16_t",
            Self::U16 => "std::uint16_t",
            Self::I32 => "std::int32_t",
            Self::U32 => "std::uint32_t",
            Self::I64 => "std::int64_t",
            Self::U64 => "std::uint64_t",
            Self::F32 => "float",
            Self::F64 => "double",
        }
    }

    fn noct(self) -> &'static str {
        match self {
            Self::Void => "Unit",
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
        }
    }

    fn is_void(self) -> bool {
        matches!(self, Self::Void)
    }
}

#[derive(Debug)]
pub struct GeneratedShim {
    pub library: String,
    pub headers: Vec<String>,
    pub cpp: String,
    pub noct: String,
}

pub fn generate(json: &str) -> Result<GeneratedShim, String> {
    let spec: BindingSpec =
        serde_json::from_str(json).map_err(|error| format!("invalid binding JSON: {error}"))?;
    validate(&spec)?;
    Ok(GeneratedShim {
        library: spec.library.clone(),
        headers: spec.headers.clone(),
        cpp: generate_cpp(&spec),
        noct: generate_noct(&spec),
    })
}

fn validate(spec: &BindingSpec) -> Result<(), String> {
    if spec.version != 1 {
        return Err(format!(
            "unsupported binding version {}; only version 1 is supported",
            spec.version
        ));
    }
    validate_identifier(&spec.library, "library name")?;
    if spec.headers.is_empty() {
        return Err("at least one C++ header is required".to_string());
    }
    let mut headers = HashSet::new();
    for header in &spec.headers {
        if header.is_empty()
            || header
                .chars()
                .any(|c| matches!(c, '"' | '\r' | '\n' | '\0' | '<' | '>'))
            || !headers.insert(header)
        {
            return Err(format!("invalid or duplicate header path `{header}`"));
        }
    }
    if spec.functions.is_empty() && spec.classes.is_empty() {
        return Err("binding JSON must declare at least one function or class".to_string());
    }

    let mut class_names = HashSet::new();
    let mut symbols = HashSet::new();
    for function in &spec.functions {
        validate_identifier(&function.name, "function name")?;
        validate_qualified_identifier(&function.cpp_name, "C++ function name")?;
        validate_parameters(&function.parameters)?;
        add_symbol(
            &mut symbols,
            &format!("noct_cxx_{}_{}", spec.library, function.name),
        )?;
    }
    for class in &spec.classes {
        validate_identifier(&class.name, "binding class name")?;
        validate_qualified_identifier(&class.cpp_type, "C++ class name")?;
        if !class_names.insert(&class.name) {
            return Err(format!("duplicate binding class `{}`", class.name));
        }
        validate_parameters(&class.constructor)?;
        add_symbol(
            &mut symbols,
            &format!("noct_cxx_{}_{}_create", spec.library, class.name),
        )?;
        add_symbol(
            &mut symbols,
            &format!("noct_cxx_{}_{}_destroy", spec.library, class.name),
        )?;
        let mut methods = HashSet::new();
        for method in &class.methods {
            validate_identifier(&method.name, "method name")?;
            validate_identifier(
                method.cpp_name.as_deref().unwrap_or(&method.name),
                "C++ method name",
            )?;
            if !methods.insert(&method.name) {
                return Err(format!(
                    "duplicate method `{}` on binding class `{}`",
                    method.name, class.name
                ));
            }
            validate_parameters(&method.parameters)?;
            add_symbol(
                &mut symbols,
                &format!("noct_cxx_{}_{}_{}", spec.library, class.name, method.name),
            )?;
        }
    }
    add_symbol(
        &mut symbols,
        &format!("noct_cxx_{}_last_error", spec.library),
    )?;
    Ok(())
}

fn validate_parameters(parameters: &[ParameterSpec]) -> Result<(), String> {
    let mut names = HashSet::new();
    for parameter in parameters {
        validate_identifier(&parameter.name, "parameter name")?;
        if parameter.ty.is_void() {
            return Err(format!(
                "parameter `{}` cannot have type void",
                parameter.name
            ));
        }
        if !names.insert(&parameter.name) {
            return Err(format!("duplicate parameter `{}`", parameter.name));
        }
    }
    Ok(())
}

fn add_symbol(symbols: &mut HashSet<String>, symbol: &str) -> Result<(), String> {
    validate_identifier(symbol, "generated C symbol")?;
    if !symbols.insert(symbol.to_string()) {
        return Err(format!("generated C symbol collision `{symbol}`"));
    }
    Ok(())
}

fn validate_identifier(value: &str, description: &str) -> Result<(), String> {
    const KEYWORDS: &[&str] = &[
        "alignas",
        "alignof",
        "and",
        "and_eq",
        "asm",
        "auto",
        "bitand",
        "bitor",
        "bool",
        "break",
        "case",
        "catch",
        "char",
        "char8_t",
        "char16_t",
        "char32_t",
        "class",
        "compl",
        "concept",
        "const",
        "consteval",
        "constexpr",
        "constinit",
        "continue",
        "co_await",
        "co_return",
        "co_yield",
        "default",
        "delete",
        "decltype",
        "do",
        "double",
        "else",
        "enum",
        "explicit",
        "export",
        "extern",
        "false",
        "float",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "namespace",
        "new",
        "noexcept",
        "not",
        "not_eq",
        "nullptr",
        "operator",
        "or",
        "or_eq",
        "override",
        "private",
        "protected",
        "public",
        "register",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "static_assert",
        "struct",
        "switch",
        "template",
        "this",
        "thread_local",
        "throw",
        "true",
        "try",
        "typedef",
        "typename",
        "union",
        "unsigned",
        "using",
        "virtual",
        "void",
        "volatile",
        "wchar_t",
        "while",
        "xor",
        "xor_eq",
        "final",
        "mutable",
        "requires",
        "typeid",
    ];
    let mut chars = value.chars();
    let valid_first = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_first
        || !valid_rest
        || value.starts_with('_')
        || value.contains("__")
        || KEYWORDS.contains(&value)
    {
        return Err(format!("invalid {description} `{value}`"));
    }
    Ok(())
}

fn validate_qualified_identifier(value: &str, description: &str) -> Result<(), String> {
    for component in value.split("::") {
        validate_identifier(component, description)?;
    }
    Ok(())
}

fn generate_cpp(spec: &BindingSpec) -> String {
    let mut out = String::new();
    for header in &spec.headers {
        writeln!(out, "#include \"{}\"", header.replace('\\', "/")).unwrap();
    }
    out.push_str("#include <cstdint>\n#include <type_traits>\n\n");
    writeln!(
        out,
        "namespace {{ thread_local std::int32_t {}_error = 0; }}",
        spec.library
    )
    .unwrap();
    out.push_str("\nextern \"C\" {\n");
    writeln!(
        out,
        "std::int32_t noct_cxx_{}_last_error() noexcept {{",
        spec.library
    )
    .unwrap();
    writeln!(
        out,
        "    const auto value = {}_error; {}_error = 0; return value;",
        spec.library, spec.library
    )
    .unwrap();
    out.push_str("}\n");

    for function in &spec.functions {
        emit_function_wrapper(&mut out, spec, function);
    }
    for class in &spec.classes {
        emit_class_wrappers(&mut out, spec, class);
    }
    out.push_str("}\n");
    out
}

fn emit_function_wrapper(out: &mut String, spec: &BindingSpec, function: &FunctionSpec) {
    let symbol = format!("noct_cxx_{}_{}", spec.library, function.name);
    let return_type = if function.returns.is_void() {
        "std::int32_t"
    } else {
        function.returns.cpp()
    };
    let parameters = cpp_parameters(&function.parameters, false);
    writeln!(out, "{return_type} {symbol}({parameters}) noexcept {{").unwrap();
    writeln!(out, "    {}_error = 0;", spec.library).unwrap();
    let args = cpp_arguments(&function.parameters);
    if function.returns.is_void() {
        writeln!(
            out,
            "    try {{ {}({args}); return 0; }}",
            function.cpp_name
        )
        .unwrap();
        writeln!(
            out,
            "    catch (...) {{ {}_error = 1; return 1; }}",
            spec.library
        )
        .unwrap();
    } else {
        writeln!(out, "    try {{ return {}({args}); }}", function.cpp_name).unwrap();
        writeln!(
            out,
            "    catch (...) {{ {}_error = 1; return {{}}; }}",
            spec.library
        )
        .unwrap();
    }
    out.push_str("}\n");
}

fn emit_class_wrappers(out: &mut String, spec: &BindingSpec, class: &ClassSpec) {
    let prefix = format!("noct_cxx_{}_{}", spec.library, class.name);
    let constructor_params = cpp_parameters(&class.constructor, false);
    let constructor_args = cpp_arguments(&class.constructor);
    writeln!(
        out,
        "void* {prefix}_create({constructor_params}) noexcept {{"
    )
    .unwrap();
    writeln!(out, "    {}_error = 0;", spec.library).unwrap();
    writeln!(
        out,
        "    try {{ return new {}({constructor_args}); }}",
        class.cpp_type
    )
    .unwrap();
    writeln!(
        out,
        "    catch (...) {{ {}_error = 1; return nullptr; }}",
        spec.library
    )
    .unwrap();
    out.push_str("}\n");

    writeln!(out, "void {prefix}_destroy(void* opaque) noexcept {{").unwrap();
    writeln!(out, "    {}_error = 0;", spec.library).unwrap();
    writeln!(
        out,
        "    static_assert(std::is_nothrow_destructible_v<{}>);",
        class.cpp_type
    )
    .unwrap();
    writeln!(out, "    delete static_cast<{}*>(opaque);", class.cpp_type).unwrap();
    out.push_str("}\n");

    for method in &class.methods {
        emit_method_wrapper(out, spec, class, method);
    }
}

fn emit_method_wrapper(
    out: &mut String,
    spec: &BindingSpec,
    class: &ClassSpec,
    method: &MethodSpec,
) {
    let symbol = format!("noct_cxx_{}_{}_{}", spec.library, class.name, method.name);
    let return_type = if method.returns.is_void() {
        "std::int32_t"
    } else {
        method.returns.cpp()
    };
    let parameters = cpp_parameters(&method.parameters, true);
    writeln!(out, "{return_type} {symbol}({parameters}) noexcept {{").unwrap();
    writeln!(out, "    {}_error = 0;", spec.library).unwrap();
    if method.returns.is_void() {
        writeln!(
            out,
            "    if (!opaque) {{ {}_error = 2; return 2; }}",
            spec.library
        )
        .unwrap();
        writeln!(
            out,
            "    try {{ static_cast<{}*>(opaque)->{}({}); return 0; }}",
            class.cpp_type,
            method.cpp_name.as_deref().unwrap_or(&method.name),
            cpp_arguments(&method.parameters)
        )
        .unwrap();
        writeln!(
            out,
            "    catch (...) {{ {}_error = 1; return 1; }}",
            spec.library
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    if (!opaque) {{ {}_error = 2; return {{}}; }}",
            spec.library
        )
        .unwrap();
        writeln!(
            out,
            "    try {{ return static_cast<{}*>(opaque)->{}({}); }}",
            class.cpp_type,
            method.cpp_name.as_deref().unwrap_or(&method.name),
            cpp_arguments(&method.parameters)
        )
        .unwrap();
        writeln!(
            out,
            "    catch (...) {{ {}_error = 1; return {{}}; }}",
            spec.library
        )
        .unwrap();
    }
    out.push_str("}\n");
}

fn cpp_parameters(parameters: &[ParameterSpec], include_handle: bool) -> String {
    let mut rendered = Vec::new();
    if include_handle {
        rendered.push("void* opaque".to_string());
    }
    rendered.extend(
        parameters
            .iter()
            .map(|parameter| format!("{} {}", parameter.ty.cpp(), parameter.name)),
    );
    rendered.join(", ")
}

fn cpp_arguments(parameters: &[ParameterSpec]) -> String {
    parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn generate_noct(spec: &BindingSpec) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "extern \"C\" fn noct_cxx_{}_last_error() -> Int32",
        spec.library
    )
    .unwrap();
    for function in &spec.functions {
        let symbol = format!("noct_cxx_{}_{}", spec.library, function.name);
        let ret = if function.returns.is_void() {
            "Int32"
        } else {
            function.returns.noct()
        };
        writeln!(
            out,
            "extern \"C\" fn {symbol}({}) -> {ret}",
            noct_parameters(&function.parameters, false)
        )
        .unwrap();
    }
    for class in &spec.classes {
        let prefix = format!("noct_cxx_{}_{}", spec.library, class.name);
        writeln!(
            out,
            "extern \"C\" fn {prefix}_create({}) -> Ptr<Char>",
            noct_parameters(&class.constructor, false)
        )
        .unwrap();
        writeln!(
            out,
            "extern \"C\" fn {prefix}_destroy(opaque: Ptr<Char>) -> Unit"
        )
        .unwrap();
        for method in &class.methods {
            let symbol = format!("{prefix}_{}", method.name);
            let mut params = vec!["opaque: Ptr<Char>".to_string()];
            params.extend(
                noct_parameters(&method.parameters, false)
                    .split(", ")
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            );
            let ret = if method.returns.is_void() {
                "Int32"
            } else {
                method.returns.noct()
            };
            writeln!(
                out,
                "extern \"C\" fn {symbol}({}) -> {ret}",
                params.join(", ")
            )
            .unwrap();
        }
    }
    out
}

fn noct_parameters(parameters: &[ParameterSpec], include_handle: bool) -> String {
    let mut rendered = Vec::new();
    if include_handle {
        rendered.push("opaque: Ptr<Char>".to_string());
    }
    rendered.extend(
        parameters
            .iter()
            .map(|parameter| format!("{}: {}", parameter.name, parameter.ty.noct())),
    );
    rendered.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = r#"{
        "version": 1,
        "library": "sample",
        "headers": ["record.hpp"],
        "functions": [{
            "name": "combine",
            "cpp_name": "fixture::combine",
            "returns": "i64",
            "parameters": [
                {"name": "left", "ty": "i64"},
                {"name": "right", "ty": "i64"}
            ]
        }],
        "classes": [{
            "name": "Record",
            "cpp_type": "fixture::Record",
            "constructor": [{"name": "initial", "ty": "i64"}],
            "methods": [
                {"name": "add", "returns": "void", "parameters": [{"name": "amount", "ty": "i64"}]},
                {"name": "value", "returns": "i64"}
            ]
        }]
    }"#;

    #[test]
    fn emits_opaque_c_wrappers_and_matching_noct_declarations() {
        let generated = generate(SPEC).expect("binding should generate");
        assert!(generated
            .cpp
            .contains("noct_cxx_sample_combine(std::int64_t left, std::int64_t right)"));
        assert!(generated
            .cpp
            .contains("return fixture::combine(left, right)"));
        assert!(generated
            .noct
            .contains("noct_cxx_sample_combine(left: Int, right: Int) -> Int"));
        assert!(generated.cpp.contains("new fixture::Record(initial)"));
        assert!(generated.cpp.contains("catch (...)"));
        assert!(generated
            .cpp
            .contains("static_cast<fixture::Record*>(opaque)->add(amount)"));
        assert!(generated
            .noct
            .contains("noct_cxx_sample_Record_create(initial: Int) -> Ptr<Char>"));
        assert!(generated
            .noct
            .contains("noct_cxx_sample_Record_add(opaque: Ptr<Char>, amount: Int) -> Int32"));
        assert!(generated
            .noct
            .contains("noct_cxx_sample_Record_value(opaque: Ptr<Char>) -> Int"));
    }

    #[test]
    fn rejects_templates_and_unsafe_generated_identifiers() {
        let template = SPEC.replace("fixture::Record", "fixture::Record<int>");
        assert!(generate(&template).unwrap_err().contains("C++ class name"));
        let keyword = SPEC.replace("fixture::Record", "class");
        assert!(generate(&keyword).unwrap_err().contains("C++ class name"));
        let injected = SPEC.replace("record.hpp", "record.hpp\\n#error injected");
        assert!(generate(&injected).unwrap_err().contains("header path"));
    }

    #[test]
    fn rejects_unknown_schema_fields() {
        let unknown = SPEC.replace("\"version\": 1,", "\"version\": 1, \"extra\": true,");
        assert!(generate(&unknown).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn maps_fixed_width_and_boolean_scalar_types() {
        let json = r#"{
            "version": 1,
            "library": "types",
            "headers": ["types.hpp"],
            "functions": [{
                "name": "convert",
                "cpp_name": "fixture::convert",
                "returns": "f32",
                "parameters": [
                    {"name": "enabled", "ty": "bool"},
                    {"name": "amount", "ty": "u16"}
                ]
            }]
        }"#;
        let generated = generate(json).expect("scalar binding should generate");
        assert!(generated
            .cpp
            .contains("float noct_cxx_types_convert(bool enabled, std::uint16_t amount)"));
        assert!(generated
            .noct
            .contains("noct_cxx_types_convert(enabled: Bool, amount: UInt16) -> Float32"));
    }
}

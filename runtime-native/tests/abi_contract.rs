use std::collections::HashMap;

const ABI_SOURCE: &str = include_str!("../../compiler/src/backends/cranelift/abi.rs");
const ABI_DOC: &str = include_str!("../../trial/RUNTIME_ABI.md");
const RUNTIME_SOURCE: &str = include_str!("../src/lib.rs");

fn clif_type(rust_type: &str) -> &'static str {
    let ty = rust_type.trim();
    if ty.starts_with("*const ") || ty.starts_with("*mut ") {
        "I64"
    } else {
        match ty {
            "i8" | "u8" => "I8",
            "i16" | "u16" => "I16",
            "i32" | "u32" => "I32",
            "i64" | "u64" | "usize" => "I64",
            "f32" => "F32",
            "f64" => "F64",
            other => panic!("unmapped runtime ABI Rust type: {other}"),
        }
    }
}

fn runtime_signature(symbol: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let declaration = format!("fn {symbol}(");
    let start = RUNTIME_SOURCE
        .find(&declaration)
        .unwrap_or_else(|| panic!("runtime import `{symbol}` has no Rust implementation"));
    let declaration_line = RUNTIME_SOURCE[..start].rfind('\n').unwrap_or(0);
    let preceding = &RUNTIME_SOURCE[..declaration_line];
    let export = preceding
        .rfind("#[no_mangle]")
        .unwrap_or_else(|| panic!("runtime import `{symbol}` is not exported"));
    assert!(
        !preceding[export..].contains("fn "),
        "runtime import `{symbol}` is not immediately preceded by #[no_mangle]"
    );
    let args_start = start + declaration.len();
    let signature = &RUNTIME_SOURCE[args_start..];
    let args_end = signature
        .find(')')
        .unwrap_or_else(|| panic!("unterminated parameters for `{symbol}`"));
    let params = signature[..args_end]
        .split(',')
        .filter_map(|param| {
            let param = param.trim();
            if param.is_empty() {
                None
            } else {
                Some(clif_type(
                    param
                        .split_once(':')
                        .unwrap_or_else(|| panic!("invalid parameter `{param}` for `{symbol}`"))
                        .1,
                ))
            }
        })
        .collect();
    let after_args = signature[args_end + 1..].trim_start();
    let return_type = if let Some(after_arrow) = after_args.strip_prefix("->") {
        after_arrow
            .split_once('{')
            .unwrap_or_else(|| panic!("missing body for `{symbol}`"))
            .0
            .trim()
    } else {
        "()"
    };
    let returns = match return_type {
        "()" | "!" => Vec::new(),
        other => vec![clif_type(other)],
    };
    (params, returns)
}

#[test]
fn every_cranelift_runtime_import_is_exported_with_its_declared_signature() {
    let symbols = ABI_SOURCE
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let declaration = line.strip_prefix("pub const ")?;
            let (name, value) = declaration.split_once(": &str = ")?;
            let symbol = value.trim().strip_prefix('"')?.strip_suffix("\";")?;
            Some((name.trim().to_owned(), symbol.to_owned()))
        })
        .collect::<HashMap<_, _>>();
    let table = ABI_SOURCE
        .split_once("pub const RUNTIME_IMPORTS:")
        .expect("ABI import table exists")
        .1
        .split_once("= &[")
        .expect("ABI import rows start")
        .1
        .split_once("];")
        .expect("ABI import rows end")
        .0;

    let mut checked = 0;
    for row in table.split("),") {
        let row = row.trim();
        let Some(row) = row.strip_prefix('(') else {
            continue;
        };
        let name = row
            .split_once(',')
            .expect("import row has a symbol")
            .0
            .trim();
        let symbol = symbols
            .get(name)
            .unwrap_or_else(|| panic!("ABI row references unknown symbol constant `{name}`"));
        let arrays = row.split("&[").collect::<Vec<_>>();
        assert_eq!(arrays.len(), 3, "invalid ABI row for `{symbol}`");
        let expected = arrays[1..]
            .iter()
            .map(|array| {
                array
                    .split_once(']')
                    .expect("ABI type array is closed")
                    .0
                    .split("clif_types::")
                    .skip(1)
                    .map(|ty| {
                        ty.split(|ch: char| !ch.is_ascii_alphanumeric())
                            .next()
                            .unwrap()
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let actual = runtime_signature(symbol);
        assert_eq!(actual.0, expected[0], "parameter signature for `{symbol}`");
        assert_eq!(actual.1, expected[1], "return signature for `{symbol}`");
        let parameters = expected[0]
            .iter()
            .map(|ty| ty.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(", ");
        let returns = match expected[1].as_slice() {
            [] => "()".to_string(),
            [ty] => ty.to_ascii_lowercase(),
            _ => panic!("multiple return values are not documented for `{symbol}`"),
        };
        let documented_row = format!("| `{symbol}` | `({parameters}) -> {returns}` |");
        assert!(
            ABI_DOC
                .lines()
                .any(|line| line.trim().starts_with(&documented_row)),
            "runtime ABI documentation is missing signature row `{documented_row}`"
        );
        checked += 1;
    }
    assert!(checked > 0, "no runtime imports were checked");
}

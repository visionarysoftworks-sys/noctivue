#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection {
    Legacy,
    New,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeAdapter {
    Win32,
    Unsupported,
}

pub fn native_adapter_status() -> NativeAdapter {
    if cfg!(windows) {
        NativeAdapter::Win32
    } else {
        NativeAdapter::Unsupported
    }
}

pub fn selection_adapter(selection: Selection) -> Option<NativeAdapter> {
    match selection {
        Selection::Legacy => None,
        Selection::New => match native_adapter_status() {
            NativeAdapter::Win32 => Some(NativeAdapter::Win32),
            NativeAdapter::Unsupported => None,
        },
    }
}

pub fn parse_selector(args: &[String], command: &str) -> Result<(Selection, Vec<String>), String> {
    let mut selection = None;
    let mut remaining = Vec::with_capacity(args.len());
    let mut args = args.iter();

    while let Some(arg) = args.next() {
        let value = if arg == "--ui-engine" {
            Some(args.next().map(String::as_str).ok_or_else(|| {
                format!("noct {command}: --ui-engine needs a value (expected `legacy` or `new`)")
            })?)
        } else {
            arg.strip_prefix("--ui-engine=")
        };

        if let Some(value) = value {
            if selection.is_some() {
                return Err(format!(
                    "noct {command}: --ui-engine may be specified only once"
                ));
            }
            selection = Some(match value {
                "legacy" => Selection::Legacy,
                "new" => Selection::New,
                other => {
                    return Err(format!(
                        "noct {command}: unknown UI engine `{other}` (expected `legacy` or `new`)"
                    ));
                }
            });
        } else {
            remaining.push(arg.clone());
        }
    }

    Ok((selection.unwrap_or(Selection::Legacy), remaining))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn defaults_to_legacy_and_preserves_other_arguments() {
        assert_eq!(
            parse_selector(&strings(&["--web", "app.nv"]), "run").unwrap(),
            (Selection::Legacy, strings(&["--web", "app.nv"]))
        );
    }

    #[test]
    fn extracts_legacy_and_new_selectors_in_both_forms() {
        assert_eq!(
            parse_selector(&strings(&["app.nv", "--ui-engine", "legacy"]), "run").unwrap(),
            (Selection::Legacy, strings(&["app.nv"]))
        );
        assert_eq!(
            parse_selector(&strings(&["--ui-engine=new", "--web"]), "run").unwrap(),
            (Selection::New, strings(&["--web"]))
        );
    }

    #[test]
    fn rejects_missing_unknown_and_duplicate_selectors() {
        assert!(parse_selector(&strings(&["--ui-engine"]), "run")
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse_selector(&strings(&["--ui-engine", "future"]), "run")
            .unwrap_err()
            .contains("unknown UI engine"));
        assert!(parse_selector(
            &strings(&["--ui-engine", "legacy", "--ui-engine=new"]),
            "run"
        )
        .unwrap_err()
        .contains("only once"));
    }

    #[test]
    fn new_selection_has_no_adapter_on_non_windows_hosts() {
        if cfg!(windows) {
            assert_eq!(
                selection_adapter(Selection::New),
                Some(NativeAdapter::Win32)
            );
        } else {
            assert_eq!(
                selection_adapter(Selection::New),
                None,
                "the new engine must not silently fall back on unsupported hosts"
            );
        }
        assert_eq!(selection_adapter(Selection::Legacy), None);
    }
}

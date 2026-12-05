use std::path::PathBuf;

fn usage() {
    eprintln!("usage: noct cxx-shim <binding.json> --out-dir <directory>");
}

pub fn run(args: &[String]) -> i32 {
    let mut binding = None;
    let mut output_dir = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                usage();
                return 0;
            }
            "--out-dir" => match iter.next() {
                Some(path) => output_dir = Some(PathBuf::from(path)),
                None => {
                    eprintln!("noct cxx-shim: --out-dir needs a directory");
                    usage();
                    return 1;
                }
            },
            other if other.starts_with('-') => {
                eprintln!("noct cxx-shim: unknown option `{other}`");
                usage();
                return 1;
            }
            path if binding.is_none() => binding = Some(PathBuf::from(path)),
            path => {
                eprintln!("noct cxx-shim: unexpected positional argument `{path}`");
                usage();
                return 1;
            }
        }
    }

    let Some(binding_path) = binding else {
        eprintln!("noct cxx-shim: a binding JSON file is required");
        usage();
        return 1;
    };
    let Some(output_dir) = output_dir else {
        eprintln!("noct cxx-shim: --out-dir is required");
        usage();
        return 1;
    };
    let json = match std::fs::read_to_string(&binding_path) {
        Ok(json) => json,
        Err(error) => {
            eprintln!(
                "noct cxx-shim: cannot read `{}`: {error}",
                binding_path.display()
            );
            return 1;
        }
    };
    let generated = match crate::cxx_shim::generate(&json) {
        Ok(generated) => generated,
        Err(error) => {
            eprintln!("noct cxx-shim: {error}");
            return 1;
        }
    };
    if let Err(error) = std::fs::create_dir_all(&output_dir) {
        eprintln!(
            "noct cxx-shim: cannot create `{}`: {error}",
            output_dir.display()
        );
        return 1;
    }

    let cpp_path = output_dir.join(format!("{}_cxx_shim.cpp", generated.library));
    let noct_path = output_dir.join(format!("{}_cxx_bindings.nv", generated.library));
    for (path, content) in [
        (&cpp_path, generated.cpp.as_bytes()),
        (&noct_path, generated.noct.as_bytes()),
    ] {
        if let Err(error) = std::fs::write(path, content) {
            eprintln!("noct cxx-shim: cannot write `{}`: {error}", path.display());
            return 1;
        }
    }
    println!("wrote {}", cpp_path.display());
    println!("wrote {}", noct_path.display());
    0
}

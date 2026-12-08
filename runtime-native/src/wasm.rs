use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use wasmtime::component::{Component, Func, Instance, Linker, Val};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};

const FUEL_PER_CALL: u64 = 10_000_000;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_MEMORIES: usize = 4;
const MAX_INSTANCES: usize = 16;
const MAX_TABLES: usize = 4;
const MAX_TABLE_ELEMENTS: usize = 10_000;

#[derive(Clone, Copy, Debug)]
pub enum Value {
    Bool(bool),
    S8(i8),
    U8(u8),
    S16(i16),
    U16(u16),
    S32(i32),
    U32(u32),
    S64(i64),
    U64(u64),
    F32(f32),
    F64(f64),
}

#[derive(Clone, Copy, Debug)]
pub enum ValueType {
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

impl Value {
    fn into_val(self) -> Val {
        match self {
            Self::Bool(value) => Val::Bool(value),
            Self::S8(value) => Val::S8(value),
            Self::U8(value) => Val::U8(value),
            Self::S16(value) => Val::S16(value),
            Self::U16(value) => Val::U16(value),
            Self::S32(value) => Val::S32(value),
            Self::U32(value) => Val::U32(value),
            Self::S64(value) => Val::S64(value),
            Self::U64(value) => Val::U64(value),
            Self::F32(value) => Val::Float32(value),
            Self::F64(value) => Val::Float64(value),
        }
    }

    fn from_val(value: &Val) -> Result<Self, String> {
        match value {
            Val::Bool(value) => Ok(Self::Bool(*value)),
            Val::S8(value) => Ok(Self::S8(*value)),
            Val::U8(value) => Ok(Self::U8(*value)),
            Val::S16(value) => Ok(Self::S16(*value)),
            Val::U16(value) => Ok(Self::U16(*value)),
            Val::S32(value) => Ok(Self::S32(*value)),
            Val::U32(value) => Ok(Self::U32(*value)),
            Val::S64(value) => Ok(Self::S64(*value)),
            Val::U64(value) => Ok(Self::U64(*value)),
            Val::Float32(value) => Ok(Self::F32(*value)),
            Val::Float64(value) => Ok(Self::F64(*value)),
            other => Err(format!("component returned unsupported value `{other:?}`")),
        }
    }
}

impl ValueType {
    fn default_val(self) -> Val {
        match self {
            Self::Bool => Val::Bool(false),
            Self::S8 => Val::S8(0),
            Self::U8 => Val::U8(0),
            Self::S16 => Val::S16(0),
            Self::U16 => Val::U16(0),
            Self::S32 => Val::S32(0),
            Self::U32 => Val::U32(0),
            Self::S64 => Val::S64(0),
            Self::U64 => Val::U64(0),
            Self::F32 => Val::Float32(0.0),
            Self::F64 => Val::Float64(0.0),
        }
    }
}

struct HostState {
    limits: StoreLimits,
}

struct LoadedComponent {
    store: Store<HostState>,
    instance: Instance,
}

thread_local! {
    static INSTANCES: RefCell<HashMap<PathBuf, LoadedComponent>> = RefCell::new(HashMap::new());
}

static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
static COMPONENTS: OnceLock<Mutex<HashMap<PathBuf, Component>>> = OnceLock::new();

pub fn invoke_sibling(
    component_file: &str,
    export: &str,
    arguments: &[Value],
    result_types: &[ValueType],
) -> Result<Vec<Value>, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("cannot locate native executable: {error}"))?;
    let directory = executable
        .parent()
        .ok_or_else(|| "native executable has no parent directory".to_string())?;
    let component_path = directory.join(component_file);
    let canonical_path = component_path.canonicalize().map_err(|error| {
        format!(
            "cannot locate WASM component {}: {error}",
            component_path.display()
        )
    })?;

    INSTANCES.with(|instances| {
        let mut instances = instances
            .try_borrow_mut()
            .map_err(|_| "reentrant WASM component invocation is unsupported".to_string())?;
        if !instances.contains_key(&canonical_path) {
            instances.insert(canonical_path.clone(), load_component(&canonical_path)?);
        }
        let loaded = instances
            .get_mut(&canonical_path)
            .expect("component inserted above");
        let result = call_export(loaded, export, arguments, result_types);
        if result.is_err() {
            instances.remove(&canonical_path);
        }
        result
    })
}

pub fn abort(message: impl std::fmt::Display) -> ! {
    eprintln!("noct WASM component error: {message}");
    std::process::exit(1)
}

fn load_component(path: &Path) -> Result<LoadedComponent, String> {
    let engine = shared_engine()?;
    let component = compiled_component(path, &engine)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY_BYTES)
        .memories(MAX_MEMORIES)
        .instances(MAX_INSTANCES)
        .tables(MAX_TABLES)
        .table_elements(MAX_TABLE_ELEMENTS)
        .build();
    let mut store = Store::new(&engine, HostState { limits });
    store.limiter(|state| &mut state.limits);
    store
        .set_fuel(FUEL_PER_CALL)
        .map_err(|error| format!("cannot configure WASM fuel limit: {error}"))?;
    let linker = Linker::new(&engine);
    let instance = linker
        .instantiate(&mut store, &component)
        .map_err(|error| {
            format!(
                "cannot instantiate WASM component {} (imports must be host-independent): {error}",
                path.display()
            )
        })?;
    Ok(LoadedComponent { store, instance })
}

fn shared_engine() -> Result<Engine, String> {
    match ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.consume_fuel(true);
        Engine::new(&config).map_err(|error| format!("cannot create Wasmtime engine: {error}"))
    }) {
        Ok(engine) => Ok(engine.clone()),
        Err(error) => Err(error.clone()),
    }
}

fn compiled_component(path: &Path, engine: &Engine) -> Result<Component, String> {
    let components = COMPONENTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut components = components
        .lock()
        .map_err(|_| "WASM component cache lock is poisoned".to_string())?;
    if let Some(component) = components.get(path) {
        return Ok(component.clone());
    }
    let component = Component::from_file(engine, path)
        .map_err(|error| format!("cannot compile WASM component {}: {error}", path.display()))?;
    components.insert(path.to_path_buf(), component.clone());
    Ok(component)
}

fn call_export(
    loaded: &mut LoadedComponent,
    export: &str,
    arguments: &[Value],
    result_types: &[ValueType],
) -> Result<Vec<Value>, String> {
    let function: Func = loaded
        .instance
        .get_func(&mut loaded.store, export)
        .ok_or_else(|| format!("WASM component does not export function `{export}`"))?;
    let arguments = arguments
        .iter()
        .copied()
        .map(Value::into_val)
        .collect::<Vec<_>>();
    let mut results = result_types
        .iter()
        .copied()
        .map(ValueType::default_val)
        .collect::<Vec<_>>();
    loaded
        .store
        .set_fuel(FUEL_PER_CALL)
        .map_err(|error| format!("cannot reset WASM fuel limit: {error}"))?;
    function
        .call(&mut loaded.store, &arguments, &mut results)
        .map_err(|error| format!("WASM component call `{export}` failed: {error}"))?;
    results.iter().map(Value::from_val).collect()
}

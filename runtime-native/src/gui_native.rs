//! Experimental software-rendered host for Linux, macOS, and Android GUI adapters.

#[cfg(target_os = "android")]
use jni::objects::{JClass, JObject, JObjectArray, JString};
#[cfg(target_os = "android")]
use jni::sys::{jboolean, jint, jobjectArray, JNI_FALSE, JNI_TRUE};
#[cfg(target_os = "android")]
use jni::EnvUnowned;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
#[cfg(target_os = "android")]
use std::ffi::c_void;
use std::ffi::CStr;
#[cfg(target_os = "android")]
use std::ffi::CString;
#[cfg(target_os = "android")]
use std::io::Read;
#[cfg(not(feature = "skia-gl"))]
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
#[cfg(target_os = "android")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
#[cfg(target_os = "android")]
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use fontdb::{Database as FontDatabase, Family as FontFamily, Query as FontQuery};
use fontdb::{Stretch as FontStretch, Style as FontStyle, Weight as FontWeight};
use fontdue::{Font, FontSettings};
#[cfg(any(not(feature = "skia"), test))]
use image::Rgba;
use image::RgbaImage;
#[cfg(not(feature = "skia-gl"))]
use softbuffer::{Context, Surface};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
#[cfg(target_os = "android")]
use winit::event_loop::EventLoopProxy;
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
#[cfg(target_os = "android")]
pub use winit::platform::android::activity::AndroidApp;
#[cfg(target_os = "android")]
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{Window, WindowAttributes, WindowId};

enum GuiUserEvent {
    CreateWindow,
    #[cfg(target_os = "android")]
    AndroidAccessibility,
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    AccessKit(accesskit_winit::Event),
}

#[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
impl From<accesskit_winit::Event> for GuiUserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_NOT_SUPPORTED: i32 = 50;
const ERROR_ALREADY_EXISTS: i32 = 183;
const ERROR_INVALID_STATE: i32 = 5023;
const ERROR_EVENT_QUEUE_OVERFLOW: i32 = 1816;
const ERROR_NOT_FOUND: i32 = 1168;
const ERROR_IO: i32 = 1117;
const ERROR_TIMEOUT: i32 = 1460;
const MAX_PENDING_EVENTS: usize = 4096;

const EVENT_WINDOW_OPENED: i32 = 1;
const EVENT_WINDOW_CLOSED: i32 = 2;
const EVENT_WINDOW_RESIZED: i32 = 3;
const EVENT_SCALE_CHANGED: i32 = 4;
const EVENT_CONTROL_ACTIVATED: i32 = 5;
const EVENT_CONTROL_CHANGED: i32 = 6;
const EVENT_KEY_DOWN: i32 = 10;
const EVENT_KEY_REPEAT: i32 = 11;
const EVENT_KEY_UP: i32 = 12;
const EVENT_TEXT_INPUT: i32 = 13;
const EVENT_IME_COMPOSITION: i32 = 14;
const EVENT_POINTER_MOVED: i32 = 20;
const EVENT_POINTER_DOWN: i32 = 21;
const EVENT_POINTER_UP: i32 = 22;
const EVENT_POINTER_CANCELLED: i32 = 23;
const EVENT_POINTER_WHEEL: i32 = 24;
const EVENT_ANIMATION_FRAME: i32 = 25;
const EVENT_CONTROL_VALUE_CHANGED: i32 = 26;
const EVENT_CONTROL_FOCUSED: i32 = 27;

static GUI_EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
#[repr(C)]
struct AChoreographer {
    _private: [u8; 0],
}

#[cfg(target_os = "android")]
#[link(name = "android")]
extern "C" {
    fn AChoreographer_getInstance() -> *mut AChoreographer;
    fn AChoreographer_postFrameCallback(
        choreographer: *mut AChoreographer,
        callback: unsafe extern "C" fn(i64, *mut c_void),
        data: *mut c_void,
    );
}

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_write(
        priority: i32,
        tag: *const std::ffi::c_char,
        text: *const std::ffi::c_char,
    ) -> i32;
}

#[cfg(target_os = "android")]
fn log_android_message(priority: i32, message: &str) {
    if let Ok(message) = CString::new(message) {
        unsafe {
            __android_log_write(
                priority,
                b"NoctivueRuntime\0".as_ptr().cast(),
                message.as_ptr(),
            );
        }
    }
}

#[cfg(target_os = "android")]
fn log_android_error(message: &str) {
    log_android_message(6, message);
}

#[cfg(target_os = "android")]
fn log_android_info(message: &str) {
    log_android_message(4, message);
}

#[cfg(target_os = "android")]
static CHOREOGRAPHER_CALLBACK_PENDING: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "android")]
static CHOREOGRAPHER_FRAME_READY: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "android")]
static ACCESSIBILITY_SNAPSHOT_DIAGNOSTIC: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "android")]
static ACCESSIBILITY_JNI_DIAGNOSTIC: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
unsafe extern "C" fn choreographer_frame_callback(_frame_time_ns: i64, _data: *mut c_void) {
    CHOREOGRAPHER_FRAME_READY.store(true, Ordering::Release);
    CHOREOGRAPHER_CALLBACK_PENDING.store(false, Ordering::Release);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Color(u8, u8, u8);

#[derive(Clone, PartialEq, Eq)]
enum DrawCommand {
    PushClip(i64, i64, i64, i64),
    PopClip,
    FillRect(i64, i64, i64, i64, Color),
    Text(i64, i64, String, Color, Option<i32>),
    Image(i64, i64, i64, i64, i32),
    RoundRect(i64, i64, i64, i64, i64, [u8; 4]),
    Stroke(i64, i64, i64, i64, i64, i64, [u8; 4]),
    Gradient(i64, i64, i64, i64, [u8; 4], [u8; 4], bool, i64),
    Shadow(i64, i64, i64, i64, i64, i64, i64, i64, [u8; 4]),
    Path(i64, i64, String, [u8; 4], i64),
    BackdropBlur(i64, i64, i64, i64, i64, i64),
}

#[derive(Clone, Debug)]
enum NativeEvent {
    WindowOpened,
    WindowClosed,
    WindowResized(i32, i32),
    ScaleChanged(i32),
    ControlActivated(i32),
    ControlChanged(i32),
    ControlValueChanged(i32, String),
    ControlFocused(i32),
    KeyDown(i32),
    KeyRepeat(i32),
    KeyUp(i32),
    TextInput(String),
    ImeComposition(String),
    PointerMoved(i32, i32),
    PointerDown(i32, i32, i32),
    PointerUp(i32, i32, i32),
    PointerCancelled,
    PointerWheel(i32, i32, i32),
    AnimationFrame,
}

impl NativeEvent {
    fn kind(&self) -> i32 {
        match self {
            Self::WindowOpened => EVENT_WINDOW_OPENED,
            Self::WindowClosed => EVENT_WINDOW_CLOSED,
            Self::WindowResized(_, _) => EVENT_WINDOW_RESIZED,
            Self::ScaleChanged(_) => EVENT_SCALE_CHANGED,
            Self::ControlActivated(_) => EVENT_CONTROL_ACTIVATED,
            Self::ControlChanged(_) => EVENT_CONTROL_CHANGED,
            Self::ControlValueChanged(_, _) => EVENT_CONTROL_VALUE_CHANGED,
            Self::ControlFocused(_) => EVENT_CONTROL_FOCUSED,
            Self::KeyDown(_) => EVENT_KEY_DOWN,
            Self::KeyRepeat(_) => EVENT_KEY_REPEAT,
            Self::KeyUp(_) => EVENT_KEY_UP,
            Self::TextInput(_) => EVENT_TEXT_INPUT,
            Self::ImeComposition(_) => EVENT_IME_COMPOSITION,
            Self::PointerMoved(_, _) => EVENT_POINTER_MOVED,
            Self::PointerDown(_, _, _) => EVENT_POINTER_DOWN,
            Self::PointerUp(_, _, _) => EVENT_POINTER_UP,
            Self::PointerCancelled => EVENT_POINTER_CANCELLED,
            Self::PointerWheel(_, _, _) => EVENT_POINTER_WHEEL,
            Self::AnimationFrame => EVENT_ANIMATION_FRAME,
        }
    }

    fn values(&self) -> [i32; 3] {
        match self {
            Self::WindowResized(x, y) | Self::PointerMoved(x, y) => [*x, *y, 0],
            Self::PointerDown(x, y, button) | Self::PointerUp(x, y, button) => [*x, *y, *button],
            Self::ScaleChanged(value)
            | Self::ControlActivated(value)
            | Self::ControlChanged(value)
            | Self::ControlValueChanged(value, _)
            | Self::ControlFocused(value)
            | Self::KeyDown(value)
            | Self::KeyRepeat(value)
            | Self::KeyUp(value) => [*value, 0, 0],
            Self::PointerWheel(x, y, delta) => [*x, *y, *delta],
            Self::WindowOpened
            | Self::WindowClosed
            | Self::TextInput(_)
            | Self::ImeComposition(_)
            | Self::PointerCancelled
            | Self::AnimationFrame => [0, 0, 0],
        }
    }

    fn text(&self) -> String {
        match self {
            Self::KeyDown(key) | Self::KeyRepeat(key) | Self::KeyUp(key) => key_name(*key),
            Self::TextInput(text) | Self::ImeComposition(text) => text.clone(),
            Self::ControlValueChanged(_, text) => text.clone(),
            _ => String::new(),
        }
    }
}

struct FontResource {
    font: Font,
    size: f32,
    weight_delta: i16,
    #[cfg(any(not(feature = "skia"), test))]
    synthetic_italic: bool,
    #[cfg(any(not(feature = "skia"), test))]
    glyph_cache: RefCell<HashMap<(u32, char), (fontdue::Metrics, Vec<u8>)>>,
    #[cfg(feature = "skia")]
    skia_data: Vec<u8>,
    #[cfg(feature = "skia")]
    skia_collection_index: u32,
    #[cfg(feature = "skia")]
    skia_weight: i32,
    #[cfg(feature = "skia")]
    skia_italic: bool,
}

#[derive(Clone)]
struct Control {
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    label: String,
    value: String,
    composition: String,
    composition_cursor: Option<(usize, usize)>,
    visible: bool,
    enabled: bool,
    text_input: bool,
    caret: usize,
    background: [u8; 4],
    corner_radius: i64,
}

impl Control {
    fn contains(&self, x: i32, y: i32) -> bool {
        i64::from(x) >= self.x
            && i64::from(y) >= self.y
            && i64::from(x) < self.x + self.width
            && i64::from(y) < self.y + self.height
    }
}

struct App {
    window_handle_id: i64,
    window: Arc<Window>,
    #[cfg(not(feature = "skia-gl"))]
    _context: Context<Arc<Window>>,
    #[cfg(not(feature = "skia-gl"))]
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    #[cfg(feature = "skia-gl")]
    gpu_surface: Option<crate::skia_gl::GpuSurface>,
    surface_dimensions: Option<(u32, u32)>,
    #[cfg(not(feature = "skia-gl"))]
    backing_pixels: Vec<u32>,
    background: Color,
    commands: Vec<DrawCommand>,
    clip_depth: usize,
    font_database: FontDatabase,
    fonts: HashMap<i32, FontResource>,
    images: HashMap<i32, RgbaImage>,
    controls: Vec<(i32, Control)>,
    focused_control: Option<i32>,
    events: VecDeque<NativeEvent>,
    last_event: Option<NativeEvent>,
    event_error: Option<i32>,
    open: bool,
    pointer_captured: bool,
    pressed_control: Option<i32>,
    redraw_pending: bool,
    animation_running: bool,
    last_animation_tick: Instant,
    cursor: (i32, i32),
    cursor_physical: (f64, f64),
    active_touch: Option<u64>,
    dpi: u32,
    logical_width: i32,
    logical_height: i32,
    next_font_id: i32,
    next_image_id: i32,
    redraw_region: Option<(i64, i64, i64, i64)>,
    default_font: i32,
    #[cfg(any(feature = "a11y", target_os = "android"))]
    accessibility_focus: Option<i32>,
    #[cfg(feature = "skia")]
    skia_renderer: crate::skia_backend::SkiaRenderer,
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    accesskit_adapter: Option<accesskit_winit::Adapter>,
}

impl App {
    #[cfg(any(feature = "a11y", target_os = "android"))]
    fn accessibility_window_id(&self) -> i64 {
        if self.window_handle_id == 0 {
            1
        } else {
            self.window_handle_id
        }
    }
}

struct WindowState {
    event_loop: EventLoop<GuiUserEvent>,
    proxy: winit::event_loop::EventLoopProxy<GuiUserEvent>,
    host: WindowHost,
}

struct WindowHost {
    apps: HashMap<i64, App>,
    window_handles: HashMap<WindowId, i64>,
    selected_id: i64,
    pending_window: Option<WindowBootstrap>,
}

struct WindowBootstrap {
    attributes: WindowAttributes,
    window: Option<Arc<Window>>,
    #[cfg(not(feature = "skia-gl"))]
    context: Option<Context<Arc<Window>>>,
    #[cfg(not(feature = "skia-gl"))]
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    #[cfg(feature = "skia-gl")]
    gpu_surface: Option<crate::skia_gl::GpuSurface>,
    error: Option<i32>,
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    accesskit_proxy: winit::event_loop::EventLoopProxy<GuiUserEvent>,
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    accesskit_adapter: Option<accesskit_winit::Adapter>,
}

thread_local! {
    static WINDOW: RefCell<Option<WindowState>> = const { RefCell::new(None) };
}

#[cfg(target_os = "android")]
thread_local! {
    static ANDROID_APP: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
}

#[cfg(target_os = "android")]
#[derive(Clone)]
struct AndroidAccessibilityAction {
    node_id: i32,
    action: i32,
    value: Option<String>,
}

#[cfg(target_os = "android")]
static ANDROID_ACCESSIBILITY_SNAPSHOT: OnceLock<Mutex<Vec<[String; 10]>>> = OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_ACCESSIBILITY_ACTIONS: OnceLock<Mutex<VecDeque<AndroidAccessibilityAction>>> =
    OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_EVENT_LOOP_PROXY: OnceLock<Mutex<Option<EventLoopProxy<GuiUserEvent>>>> =
    OnceLock::new();

#[cfg(target_os = "android")]
fn android_accessibility_snapshot_cache() -> &'static Mutex<Vec<[String; 10]>> {
    ANDROID_ACCESSIBILITY_SNAPSHOT.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(target_os = "android")]
fn android_accessibility_action_queue() -> &'static Mutex<VecDeque<AndroidAccessibilityAction>> {
    ANDROID_ACCESSIBILITY_ACTIONS.get_or_init(|| Mutex::new(VecDeque::new()))
}

#[cfg(target_os = "android")]
fn android_event_loop_proxy() -> &'static Mutex<Option<EventLoopProxy<GuiUserEvent>>> {
    ANDROID_EVENT_LOOP_PROXY.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "android")]
pub(crate) fn notify_android_accessibility_changed(_window_id: i64) -> Result<(), i32> {
    let proxy = android_event_loop_proxy()
        .lock()
        .map_err(|_| ERROR_INVALID_STATE)?
        .clone();
    if let Some(proxy) = proxy {
        proxy
            .send_event(GuiUserEvent::AndroidAccessibility)
            .map_err(|_| ERROR_INVALID_STATE)?;
    }
    Ok(())
}

#[cfg(target_os = "android")]
pub fn set_android_app(app: AndroidApp) -> Result<(), i32> {
    ANDROID_APP.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        if slot.is_some() {
            return Err(ERROR_ALREADY_EXISTS);
        }
        *slot = Some(app);
        Ok(())
    })
}

#[cfg(target_os = "android")]
pub fn clear_android_app() -> Result<(), i32> {
    let result = ANDROID_APP.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        if slot.take().is_none() {
            return Err(ERROR_INVALID_STATE);
        }
        Ok(())
    });
    if result.is_ok() {
        clear_android_accessibility_snapshot();
        if let Ok(mut proxy) = android_event_loop_proxy().lock() {
            *proxy = None;
        }
        if let Ok(mut actions) = android_accessibility_action_queue().lock() {
            actions.clear();
        }
    }
    result
}

#[cfg(target_os = "android")]
fn collect_android_accessibility_snapshot(app: &App) -> Result<Vec<[String; 10]>, i32> {
    let registered = crate::gui_accessibility::for_window(app.accessibility_window_id())
        .map_err(|_| ERROR_INVALID_STATE)?;
    let mut nodes = HashMap::new();
    for (control_id, control) in &app.controls {
        if *control_id <= 0 || !control.visible {
            continue;
        }
        let semantic = registered
            .iter()
            .find(|node| node.control_id == *control_id);
        let role = semantic
            .map(|node| node.role)
            .filter(|role| (0..=21).contains(role))
            .unwrap_or(if control.text_input { 3 } else { 4 });
        let name = semantic
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| control.label.clone());
        let (x, y, width, height) = semantic.map_or(
            (control.x, control.y, control.width, control.height),
            |node| (node.x, node.y, node.width, node.height),
        );
        let disabled = semantic.map_or(!control.enabled, |node| node.disabled);
        let checked = semantic.and_then(|node| node.checked);
        let selected = semantic.is_some_and(|node| node.selected);
        let value = if role == 21 {
            None
        } else {
            semantic
                .and_then(|node| node.value.clone())
                .or_else(|| control.text_input.then(|| control.value.clone()))
        };
        nodes.insert(
            *control_id,
            (
                semantic.map_or(0, |node| node.parent_id),
                role,
                name,
                value,
                x,
                y,
                width,
                height,
                disabled,
                checked,
                selected,
            ),
        );
    }
    for node in &registered {
        if nodes.contains_key(&node.control_id) {
            continue;
        }
        if !(0..=21).contains(&node.role) {
            continue;
        }
        nodes.insert(
            node.control_id,
            (
                node.parent_id,
                node.role,
                node.name.clone(),
                (node.role != 21).then(|| node.value.clone()).flatten(),
                node.x,
                node.y,
                node.width,
                node.height,
                node.disabled,
                node.checked,
                node.selected,
            ),
        );
    }

    let mut rows = Vec::with_capacity(nodes.len());
    let mut ids: Vec<_> = nodes.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let (parent_id, role, name, value, x, y, width, height, disabled, checked, selected) =
            nodes.remove(&id).ok_or(ERROR_INVALID_STATE)?;
        let flags = i32::from(disabled)
            | match checked {
                Some(false) => 2,
                Some(true) => 4,
                None => 0,
            }
            | (i32::from(selected) << 3)
            | (i32::from(app.accessibility_focus == Some(id)) << 4);
        rows.push([
            id.to_string(),
            parent_id.to_string(),
            role.to_string(),
            name,
            value.unwrap_or_default(),
            x.to_string(),
            y.to_string(),
            width.to_string(),
            height.to_string(),
            flags.to_string(),
        ]);
    }
    Ok(rows)
}

#[cfg(target_os = "android")]
fn update_android_accessibility_snapshot(app: &App) -> Result<(), i32> {
    let snapshot = if app.open {
        collect_android_accessibility_snapshot(app)?
    } else {
        Vec::new()
    };
    let mut cached = android_accessibility_snapshot_cache()
        .lock()
        .map_err(|_| ERROR_INVALID_STATE)?;
    if *cached != snapshot {
        log_android_info(&format!(
            "Accessibility snapshot updated: {} nodes from {} controls",
            snapshot.len(),
            app.controls.len()
        ));
        *cached = snapshot;
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn clear_android_accessibility_snapshot() {
    if let Ok(mut snapshot) = android_accessibility_snapshot_cache().lock() {
        snapshot.clear();
    }
}

#[cfg(target_os = "android")]
fn android_accessibility_snapshot() -> Result<Vec<[String; 10]>, i32> {
    android_accessibility_snapshot_cache()
        .lock()
        .map(|snapshot| snapshot.clone())
        .map_err(|_| ERROR_INVALID_STATE)
}

#[cfg(target_os = "android")]
fn queue_android_accessibility_action(
    node_id: i32,
    action: i32,
    value: Option<String>,
) -> Result<bool, i32> {
    let snapshot = android_accessibility_snapshot()?;
    let Some(node) = snapshot
        .iter()
        .find(|node| node[0].parse::<i32>().ok() == Some(node_id))
    else {
        return Ok(false);
    };
    let role = node[2].parse::<i32>().map_err(|_| ERROR_INVALID_STATE)?;
    let flags = node[9].parse::<i32>().map_err(|_| ERROR_INVALID_STATE)?;
    if flags & 1 != 0
        || !match action {
            1 => matches!(role, 4..=10 | 15..=16),
            2 => matches!(role, 3..=10 | 15..=16 | 21),
            3 => role == 3 && value.is_some(),
            _ => false,
        }
    {
        return Ok(false);
    }

    let proxy = android_event_loop_proxy()
        .lock()
        .map_err(|_| ERROR_INVALID_STATE)?
        .clone()
        .ok_or(ERROR_INVALID_STATE)?;
    android_accessibility_action_queue()
        .lock()
        .map_err(|_| ERROR_INVALID_STATE)?
        .push_back(AndroidAccessibilityAction {
            node_id,
            action,
            value,
        });
    if proxy
        .send_event(GuiUserEvent::AndroidAccessibility)
        .is_err()
    {
        if let Ok(mut actions) = android_accessibility_action_queue().lock() {
            actions.clear();
        }
        return Err(ERROR_INVALID_STATE);
    }
    Ok(true)
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_org_noctivue_runtime_NoctivueActivity_nativeNodeData(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
) -> jobjectArray {
    env.with_env(|env| -> jni::errors::Result<jobjectArray> {
        let rows = match android_accessibility_snapshot() {
            Ok(rows) => rows,
            Err(error) => {
                eprintln!("Noctivue Android accessibility snapshot failed ({error})");
                return Ok(std::ptr::null_mut());
            }
        };
        if !ACCESSIBILITY_JNI_DIAGNOSTIC.swap(true, Ordering::Relaxed) {
            log_android_info(&format!(
                "Accessibility JNI snapshot returned {} nodes",
                rows.len()
            ));
        }
        let values = rows.into_iter().flatten().collect::<Vec<_>>();
        let Ok(length) = i32::try_from(values.len()) else {
            eprintln!("Noctivue Android accessibility tree exceeds JNI limits");
            return Ok(std::ptr::null_mut());
        };
        let string_class = env.find_class(jni::jni_str!("java/lang/String"))?;
        let array: JObjectArray<'_> =
            env.new_object_array(length, string_class, JObject::null())?;
        for (index, value) in values.iter().enumerate() {
            let string = JString::from_str(env, value)?;
            array.set_element(env, index, string)?;
        }
        Ok(array.into_raw())
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_org_noctivue_runtime_NoctivueActivity_nativePerformAction(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    node_id: jint,
    action: jint,
    value: JString<'_>,
) -> jboolean {
    env.with_env(|env| -> jni::errors::Result<jboolean> {
        let value = if value.is_null() {
            None
        } else {
            Some(value.try_to_string(env)?)
        };
        let result = queue_android_accessibility_action(node_id, action, value);
        match result {
            Ok(true) => Ok(JNI_TRUE),
            Ok(false) => Ok(JNI_FALSE),
            Err(error) => {
                eprintln!("Noctivue Android accessibility action failed ({error})");
                Ok(JNI_FALSE)
            }
        }
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[cfg(target_os = "android")]
fn apply_android_accessibility_actions(app: &mut App) {
    let actions = match android_accessibility_action_queue().lock() {
        Ok(mut queue) => queue.drain(..).collect::<Vec<_>>(),
        Err(_) => {
            app.event_error = Some(ERROR_INVALID_STATE);
            return;
        }
    };
    for action in actions {
        let registered =
            crate::gui_accessibility::get(app.accessibility_window_id(), action.node_id);
        let control = app.controls.iter().find(|(id, _)| *id == action.node_id);
        let control_available =
            control.is_some_and(|(_, control)| control.visible && control.enabled);
        let control_text_input = control.is_some_and(|(_, control)| control.text_input);
        let available = control_available || registered.as_ref().is_some_and(|node| !node.disabled);
        if !available {
            continue;
        }
        let role = registered
            .as_ref()
            .map(|node| node.role)
            .unwrap_or(if control_text_input { 3 } else { 4 });
        match action.action {
            1 if matches!(role, 4..=10 | 15..=16) => {
                enqueue_event(app, NativeEvent::ControlActivated(action.node_id));
            }
            2 if matches!(role, 3..=10 | 15..=16 | 21) => {
                app.accessibility_focus = Some(action.node_id);
                if control_text_input {
                    set_focused_control(app, Some(action.node_id));
                }
                enqueue_event(app, NativeEvent::ControlFocused(action.node_id));
                request_redraw(app);
            }
            3 if role == 3 => {
                let Some(value) = action.value else {
                    continue;
                };
                if let Some((_, control)) = app
                    .controls
                    .iter_mut()
                    .find(|(id, control)| *id == action.node_id && control.text_input)
                {
                    control.value = value.clone();
                    control.caret = value.chars().count();
                    control.composition.clear();
                    control.composition_cursor = None;
                    enqueue_event(app, NativeEvent::ControlChanged(action.node_id));
                    request_redraw(app);
                } else if registered.as_ref().is_some_and(|node| node.role == 3) {
                    enqueue_event(app, NativeEvent::ControlValueChanged(action.node_id, value));
                }
            }
            _ => {}
        }
    }
}

static TEXT_INPUT_ERROR: AtomicI32 = AtomicI32::new(0);
static EVENT_QUERY_ERROR: AtomicI32 = AtomicI32::new(0);
static EVENT_DISPATCH_ERROR: AtomicI32 = AtomicI32::new(0);

fn record_dispatch_error(error: i32) {
    let _ = EVENT_DISPATCH_ERROR.compare_exchange(0, error, Ordering::Relaxed, Ordering::Relaxed);
}

fn valid_rect(x: i64, y: i64, width: i64, height: i64) -> bool {
    width > 0
        && height > 0
        && x.checked_add(width).is_some()
        && y.checked_add(height).is_some()
        && width <= 1_000_000
        && height <= 1_000_000
}

#[cfg(any(not(feature = "skia"), test))]
fn intersect_rect(
    first: (i64, i64, i64, i64),
    second: (i64, i64, i64, i64),
) -> Option<(i64, i64, i64, i64)> {
    let left = first.0.max(second.0);
    let top = first.1.max(second.1);
    let right = first
        .0
        .checked_add(first.2)?
        .min(second.0.checked_add(second.2)?);
    let bottom = first
        .1
        .checked_add(first.3)?
        .min(second.1.checked_add(second.3)?);
    (right > left && bottom > top).then_some((left, top, right - left, bottom - top))
}

fn enqueue_event(app: &mut App, event: NativeEvent) {
    if matches!(event, NativeEvent::PointerMoved(_, _)) {
        if let Some(last) = app.events.back_mut() {
            if matches!(last, NativeEvent::PointerMoved(_, _)) {
                *last = event;
                return;
            }
        }
    } else if matches!(event, NativeEvent::WindowResized(_, _)) {
        if let Some(last) = app.events.back_mut() {
            if matches!(last, NativeEvent::WindowResized(_, _)) {
                *last = event;
                return;
            }
        }
    }
    if app.events.len() >= MAX_PENDING_EVENTS {
        app.event_error = Some(ERROR_EVENT_QUEUE_OVERFLOW);
        return;
    }
    app.events.push_back(event);
}

fn request_redraw(app: &mut App) {
    app.redraw_pending = true;
    app.window.request_redraw();
}

fn key_code(key: &PhysicalKey) -> Option<i32> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    Some(match code {
        KeyCode::Backspace => 0x08,
        KeyCode::Tab => 0x09,
        KeyCode::Enter | KeyCode::NumpadEnter => 0x0d,
        KeyCode::Escape => 0x1b,
        KeyCode::Space => 0x20,
        KeyCode::ArrowLeft => 0x25,
        KeyCode::ArrowUp => 0x26,
        KeyCode::ArrowRight => 0x27,
        KeyCode::ArrowDown => 0x28,
        KeyCode::Delete => 0x2e,
        KeyCode::End => 0x23,
        KeyCode::Home => 0x24,
        KeyCode::Digit0 => 0x30,
        KeyCode::Digit1 => 0x31,
        KeyCode::Digit2 => 0x32,
        KeyCode::Digit3 => 0x33,
        KeyCode::Digit4 => 0x34,
        KeyCode::Digit5 => 0x35,
        KeyCode::Digit6 => 0x36,
        KeyCode::Digit7 => 0x37,
        KeyCode::Digit8 => 0x38,
        KeyCode::Digit9 => 0x39,
        KeyCode::KeyA => 0x41,
        KeyCode::KeyB => 0x42,
        KeyCode::KeyC => 0x43,
        KeyCode::KeyD => 0x44,
        KeyCode::KeyE => 0x45,
        KeyCode::KeyF => 0x46,
        KeyCode::KeyG => 0x47,
        KeyCode::KeyH => 0x48,
        KeyCode::KeyI => 0x49,
        KeyCode::KeyJ => 0x4a,
        KeyCode::KeyK => 0x4b,
        KeyCode::KeyL => 0x4c,
        KeyCode::KeyM => 0x4d,
        KeyCode::KeyN => 0x4e,
        KeyCode::KeyO => 0x4f,
        KeyCode::KeyP => 0x50,
        KeyCode::KeyQ => 0x51,
        KeyCode::KeyR => 0x52,
        KeyCode::KeyS => 0x53,
        KeyCode::KeyT => 0x54,
        KeyCode::KeyU => 0x55,
        KeyCode::KeyV => 0x56,
        KeyCode::KeyW => 0x57,
        KeyCode::KeyX => 0x58,
        KeyCode::KeyY => 0x59,
        KeyCode::KeyZ => 0x5a,
        KeyCode::F1 => 0x70,
        KeyCode::F2 => 0x71,
        KeyCode::F3 => 0x72,
        KeyCode::F4 => 0x73,
        KeyCode::F5 => 0x74,
        KeyCode::F6 => 0x75,
        KeyCode::F7 => 0x76,
        KeyCode::F8 => 0x77,
        KeyCode::F9 => 0x78,
        KeyCode::F10 => 0x79,
        KeyCode::F11 => 0x7a,
        KeyCode::F12 => 0x7b,
        _ => return None,
    })
}

fn key_name(code: i32) -> String {
    match code {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0d => "Enter".to_string(),
        0x1b => "Escape".to_string(),
        0x20 => "Space".to_string(),
        0x25 => "ArrowLeft".to_string(),
        0x26 => "ArrowUp".to_string(),
        0x27 => "ArrowRight".to_string(),
        0x28 => "ArrowDown".to_string(),
        0x2e => "Delete".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(code as u32)
            .expect("ASCII key code")
            .to_string(),
        0x70..=0x7b => format!("F{}", code - 0x6f),
        _ => format!("Key{code:04X}"),
    }
}

fn pointer_button(button: MouseButton) -> i32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        MouseButton::Back => 4,
        MouseButton::Forward => 5,
        MouseButton::Other(value) => i32::from(value) + 6,
    }
}

fn logical_position(scale: f64, position: PhysicalPosition<f64>) -> (i32, i32) {
    (
        (position.x / scale).floor() as i32,
        (position.y / scale).floor() as i32,
    )
}

fn dpi_from_scale(scale: f64) -> u32 {
    (scale * 96.0).round().clamp(48.0, 768.0) as u32
}

fn logical_size_from_physical(size: PhysicalSize<u32>, scale: f64) -> (i32, i32) {
    (
        (f64::from(size.width) / scale)
            .round()
            .clamp(0.0, f64::from(i32::MAX)) as i32,
        (f64::from(size.height) / scale)
            .round()
            .clamp(0.0, f64::from(i32::MAX)) as i32,
    )
}

fn physical_size_from_logical(width: i32, height: i32, scale: f64) -> PhysicalSize<u32> {
    PhysicalSize::new(
        (f64::from(width) * scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32,
        (f64::from(height) * scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32,
    )
}

fn byte_index_at_character(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(byte_index, _)| byte_index)
}

fn character_index_at_byte(text: &str, byte_index: usize) -> usize {
    let mut byte_index = byte_index.min(text.len());
    while !text.is_char_boundary(byte_index) {
        byte_index -= 1;
    }
    text[..byte_index].chars().count()
}

fn edit_text_control(control: &mut Control, key: i32) -> (bool, bool) {
    let length = control.value.chars().count();
    control.caret = control.caret.min(length);
    match key {
        0x08 if control.caret > 0 => {
            let start = byte_index_at_character(&control.value, control.caret - 1);
            let end = byte_index_at_character(&control.value, control.caret);
            control.value.drain(start..end);
            control.caret -= 1;
            (true, true)
        }
        0x2e if control.caret < length => {
            let start = byte_index_at_character(&control.value, control.caret);
            let end = byte_index_at_character(&control.value, control.caret + 1);
            control.value.drain(start..end);
            (true, false)
        }
        0x25 if control.caret > 0 => {
            control.caret -= 1;
            (false, true)
        }
        0x27 if control.caret < length => {
            control.caret += 1;
            (false, true)
        }
        0x23 if control.caret != length => {
            control.caret = length;
            (false, true)
        }
        0x24 if control.caret != 0 => {
            control.caret = 0;
            (false, true)
        }
        _ => (false, false),
    }
}

fn insert_text_control(control: &mut Control, text: &str) -> bool {
    if !control.visible || !control.enabled || !control.text_input || text.is_empty() {
        return false;
    }
    control.caret = control.caret.min(control.value.chars().count());
    let byte_index = byte_index_at_character(&control.value, control.caret);
    control.value.insert_str(byte_index, text);
    control.caret += text.chars().count();
    control.composition.clear();
    control.composition_cursor = None;
    true
}

fn displayed_text(control: &Control) -> String {
    let byte_index = byte_index_at_character(&control.value, control.caret);
    let mut text = String::with_capacity(control.value.len() + control.composition.len());
    text.push_str(&control.value[..byte_index]);
    text.push_str(&control.composition);
    text.push_str(&control.value[byte_index..]);
    text
}

fn text_advance_pixels(font: &FontResource, text: &str, scale: f64) -> f64 {
    let px_size = (font.size * scale as f32).max(1.0);
    text.chars()
        .map(|character| {
            f64::from(
                font.font
                    .rasterize(character, px_size)
                    .0
                    .advance_width
                    .round(),
            ) + embolden_pixels(font.weight_delta) as f64
        })
        .sum()
}

fn embolden_pixels(weight_delta: i16) -> i64 {
    if weight_delta > 0 {
        ((i64::from(weight_delta) + 199) / 200).min(3)
    } else {
        0
    }
}

fn text_caret_x(control: &Control, font: &FontResource, scale: f64) -> i64 {
    let prefix = control
        .value
        .chars()
        .take(control.caret)
        .collect::<String>();
    let composition_prefix = control.composition_cursor.map_or("", |(_, end)| {
        let end = byte_index_at_character(
            &control.composition,
            character_index_at_byte(&control.composition, end),
        );
        &control.composition[..end]
    });
    control.x.saturating_add(6).saturating_add(
        ((text_advance_pixels(font, &prefix, scale)
            + text_advance_pixels(font, composition_prefix, scale))
            / scale)
            .round() as i64,
    )
}

fn set_caret_from_x(app: &mut App, id: i32, x: i32) {
    let scale = app.window.scale_factor();
    let Some(font) = app.fonts.get(&app.default_font) else {
        return;
    };
    if let Some((_, control)) = app.controls.iter_mut().find(|(control_id, control)| {
        *control_id == id && control.text_input && control.visible && control.enabled
    }) {
        control.composition.clear();
        control.composition_cursor = None;
        let px_size = (font.size * scale as f32).max(1.0);
        let target =
            (i64::from(x).saturating_sub(control.x).saturating_sub(6) as f64 * scale).max(0.0);
        let mut advance = 0.0;
        let mut caret = control.value.chars().count();
        for (index, character) in control.value.chars().enumerate() {
            let glyph_advance = font
                .font
                .rasterize(character, px_size)
                .0
                .advance_width
                .round();
            let next_advance =
                advance + f64::from(glyph_advance + embolden_pixels(font.weight_delta) as f32);
            if target < (advance + next_advance) / 2.0 {
                caret = index;
                break;
            }
            advance = next_advance;
        }
        control.caret = caret;
    }
}

fn update_ime_cursor_area(app: &App) {
    let Some(id) = app.focused_control else {
        return;
    };
    let Some((_, control)) = app.controls.iter().find(|(control_id, control)| {
        *control_id == id && control.text_input && control.visible && control.enabled
    }) else {
        return;
    };
    if !control.composition.is_empty() && control.composition_cursor.is_none() {
        return;
    }
    let scale = app.window.scale_factor();
    let x = app
        .fonts
        .get(&app.default_font)
        .map(|font| text_caret_x(control, font, scale))
        .unwrap_or(control.x.saturating_add(6));
    let position = PhysicalPosition::new(
        (x as f64 * scale).round() as i32,
        (control.y as f64 * scale).round() as i32,
    );
    let size = PhysicalSize::new(
        1,
        (control.height as f64 * scale)
            .ceil()
            .clamp(1.0, f64::from(u32::MAX)) as u32,
    );
    app.window.set_ime_cursor_area(position, size);
}

fn set_focused_control(app: &mut App, focused: Option<i32>) {
    if app.focused_control == focused {
        return;
    }
    if let Some(previous) = app.focused_control {
        if let Some((_, control)) = app
            .controls
            .iter_mut()
            .find(|(control_id, _)| *control_id == previous)
        {
            control.composition.clear();
            control.composition_cursor = None;
        }
    }
    app.focused_control = focused;
    app.window.set_ime_allowed(focused.is_some());
    if focused.is_some() {
        update_ime_cursor_area(app);
    }
    request_redraw(app);
}

fn update_composition(app: &mut App, text: String, cursor: Option<(usize, usize)>) {
    if let Some(id) = app.focused_control {
        if let Some((_, control)) = app
            .controls
            .iter_mut()
            .find(|(control_id, control)| *control_id == id && control.text_input)
        {
            control.composition.clone_from(&text);
            control.composition_cursor = cursor;
        }
    }
    enqueue_event(app, NativeEvent::ImeComposition(text));
    request_redraw(app);
}

fn on_text_input(app: &mut App, text: String) {
    let mut changed_control = None;
    if let Some(id) = app.focused_control {
        if let Some((_, control)) = app
            .controls
            .iter_mut()
            .find(|(control_id, _)| *control_id == id)
        {
            if insert_text_control(control, &text) {
                changed_control = Some(id);
            }
        }
    }
    if let Some(id) = changed_control {
        enqueue_event(app, NativeEvent::ControlChanged(id));
        update_ime_cursor_area(app);
        request_redraw(app);
    }
    enqueue_event(app, NativeEvent::TextInput(text));
}

fn handle_window_event(app: &mut App, event: WindowEvent) {
    match event {
        WindowEvent::CloseRequested | WindowEvent::Destroyed => close_app(app),
        WindowEvent::Resized(size) => {
            let scale = app.window.scale_factor();
            (app.logical_width, app.logical_height) = logical_size_from_physical(size, scale);
            enqueue_event(
                app,
                NativeEvent::WindowResized(app.logical_width, app.logical_height),
            );
            request_redraw(app);
        }
        WindowEvent::ScaleFactorChanged {
            scale_factor,
            mut inner_size_writer,
        } => {
            app.dpi = dpi_from_scale(scale_factor);
            enqueue_event(app, NativeEvent::ScaleChanged(app.dpi as i32));
            let physical_size =
                physical_size_from_logical(app.logical_width, app.logical_height, scale_factor);
            if inner_size_writer.request_inner_size(physical_size).is_err() {
                app.event_error = Some(ERROR_INVALID_STATE);
            }
            app.cursor = logical_position(
                scale_factor,
                PhysicalPosition::new(app.cursor_physical.0, app.cursor_physical.1),
            );
            update_ime_cursor_area(app);
            request_redraw(app);
        }
        WindowEvent::CursorMoved { position, .. } => {
            app.cursor_physical = (position.x, position.y);
            app.cursor = logical_position(app.window.scale_factor(), position);
            enqueue_event(app, NativeEvent::PointerMoved(app.cursor.0, app.cursor.1));
        }
        WindowEvent::MouseInput { state, button, .. } => {
            handle_pointer_button(
                app,
                app.cursor.0,
                app.cursor.1,
                pointer_button(button),
                state,
            );
        }
        WindowEvent::Touch(touch) => {
            if touch.phase == winit::event::TouchPhase::Started {
                if app.active_touch.is_some() {
                    return;
                }
                app.active_touch = Some(touch.id);
            } else if app.active_touch != Some(touch.id) {
                return;
            }
            app.cursor_physical = (touch.location.x, touch.location.y);
            app.cursor = logical_position(app.window.scale_factor(), touch.location);
            let (x, y) = app.cursor;
            match touch.phase {
                winit::event::TouchPhase::Started => {
                    enqueue_event(app, NativeEvent::PointerMoved(x, y));
                    handle_pointer_button(app, x, y, 1, ElementState::Pressed);
                }
                winit::event::TouchPhase::Moved => {
                    enqueue_event(app, NativeEvent::PointerMoved(x, y));
                }
                winit::event::TouchPhase::Ended => {
                    handle_pointer_button(app, x, y, 1, ElementState::Released);
                    app.active_touch = None;
                }
                winit::event::TouchPhase::Cancelled => {
                    app.pointer_captured = false;
                    app.pressed_control = None;
                    app.active_touch = None;
                    enqueue_event(app, NativeEvent::PointerCancelled);
                }
            }
        }
        WindowEvent::MouseWheel { delta, .. } => {
            let amount = match delta {
                MouseScrollDelta::LineDelta(_, y) => (y * 120.0).round() as i32,
                MouseScrollDelta::PixelDelta(position) => position.y.round() as i32,
            };
            enqueue_event(
                app,
                NativeEvent::PointerWheel(app.cursor.0, app.cursor.1, amount),
            );
        }
        WindowEvent::KeyboardInput { event, .. } => {
            if let Some(code) = key_code(&event.physical_key) {
                match event.state {
                    ElementState::Pressed if event.repeat => {
                        enqueue_event(app, NativeEvent::KeyRepeat(code));
                    }
                    ElementState::Pressed => enqueue_event(app, NativeEvent::KeyDown(code)),
                    ElementState::Released => enqueue_event(app, NativeEvent::KeyUp(code)),
                }
                if event.state == ElementState::Pressed {
                    if let Some(id) = app.focused_control {
                        let result = app
                            .controls
                            .iter_mut()
                            .find(|(control_id, control)| {
                                *control_id == id
                                    && control.visible
                                    && control.enabled
                                    && control.text_input
                            })
                            .map(|(_, control)| edit_text_control(control, code));
                        if let Some((changed, caret_changed)) = result {
                            if changed {
                                enqueue_event(app, NativeEvent::ControlChanged(id));
                            }
                            if caret_changed {
                                update_ime_cursor_area(app);
                                request_redraw(app);
                            }
                        }
                    }
                }
            }
            if event.state == ElementState::Pressed {
                if let Some(text) = event.text {
                    let text = text.to_string();
                    if !text.chars().any(char::is_control) && !text.is_empty() {
                        on_text_input(app, text);
                    }
                }
            }
        }
        WindowEvent::Ime(Ime::Enabled) => {
            if app.focused_control.is_some() {
                app.window.set_ime_allowed(true);
                update_ime_cursor_area(app);
            }
        }
        WindowEvent::Ime(Ime::Preedit(text, cursor)) => update_composition(app, text, cursor),
        WindowEvent::Ime(Ime::Commit(text)) => {
            update_composition(app, String::new(), None);
            on_text_input(app, text);
        }
        WindowEvent::Ime(Ime::Disabled) => {
            update_composition(app, String::new(), None);
            app.window.set_ime_allowed(false);
        }
        WindowEvent::Focused(false) => {
            if app.pointer_captured {
                app.pointer_captured = false;
                app.pressed_control = None;
                enqueue_event(app, NativeEvent::PointerCancelled);
            }
            set_focused_control(app, None);
        }
        _ => {}
    }
}

fn handle_pointer_button(app: &mut App, x: i32, y: i32, button: i32, state: ElementState) {
    let target = app.controls.iter().rev().find_map(|(id, control)| {
        (control.visible && control.enabled && control.contains(x, y)).then_some(*id)
    });
    if state == ElementState::Pressed {
        if button == 1 {
            app.pointer_captured = true;
            app.pressed_control = target;
            let focused = target.filter(|id| {
                app.controls
                    .iter()
                    .any(|(control_id, control)| *control_id == *id && control.text_input)
            });
            set_focused_control(app, focused);
            if let Some(id) = focused {
                set_caret_from_x(app, id, x);
                update_ime_cursor_area(app);
                request_redraw(app);
            }
        }
        enqueue_event(app, NativeEvent::PointerDown(x, y, button));
    } else {
        enqueue_event(app, NativeEvent::PointerUp(x, y, button));
        if button == 1 {
            app.pointer_captured = false;
            if let Some(id) = app.pressed_control.take().filter(|id| target == Some(*id)) {
                if let Some((_, control)) = app
                    .controls
                    .iter()
                    .find(|(control_id, _)| *control_id == id)
                {
                    if !control.text_input {
                        enqueue_event(app, NativeEvent::ControlActivated(id));
                    }
                }
            }
        }
    }
}

fn pump(state: &mut WindowState, timeout: Option<Duration>) {
    let WindowState {
        event_loop, host, ..
    } = state;
    let active = crate::gui_animation::noctivue_gui_animation_has_active();
    if active < 0 {
        #[cfg(target_os = "android")]
        log_android_error("Android animation status query failed");
        for app in host.apps.values_mut() {
            if app.open {
                app.event_error = Some(ERROR_INVALID_STATE);
            }
        }
        return;
    }
    let active = active != 0;
    if active {
        let now = Instant::now();
        for app in host.apps.values_mut().filter(|app| app.open) {
            if !app.animation_running {
                app.animation_running = true;
                app.last_animation_tick = now;
            }
        }
    }
    let frame_interval = Duration::from_millis(16);
    let timeout = if active {
        Some(timeout.map_or(frame_interval, |timeout| timeout.min(frame_interval)))
    } else {
        timeout
    };
    let status = event_loop.pump_app_events(timeout, host);
    if let winit::platform::pump_events::PumpStatus::Exit(code) = status {
        if code != 0 {
            record_dispatch_error(code);
        }
        for app in host.apps.values_mut() {
            close_app(app);
        }
    }
    if active {
        let now = Instant::now();
        let elapsed = host
            .apps
            .values_mut()
            .filter(|app| app.open)
            .map(|app| {
                let elapsed = now.duration_since(app.last_animation_tick).as_secs_f64();
                app.last_animation_tick = now;
                elapsed
            })
            .fold(0.0_f64, f64::max);
        if elapsed > 0.0 {
            let tick_result = crate::gui_animation::noctivue_gui_animation_tick_all(elapsed);
            let animation_state = crate::gui_animation::noctivue_gui_animation_has_active();
            for app in host.apps.values_mut().filter(|app| app.open) {
                if tick_result != 0 || animation_state < 0 {
                    app.event_error = Some(ERROR_INVALID_STATE);
                } else {
                    enqueue_event(app, NativeEvent::AnimationFrame);
                    app.animation_running = animation_state != 0;
                }
            }
        }
        #[cfg(target_os = "android")]
        for app in host.apps.values_mut().filter(|app| app.open) {
            if !app.controls.is_empty()
                && !ACCESSIBILITY_SNAPSHOT_DIAGNOSTIC.swap(true, Ordering::Relaxed)
            {
                log_android_info(&format!(
                    "Native accessibility snapshot source has {} controls",
                    app.controls.len()
                ));
            }
            if let Err(error) = update_android_accessibility_snapshot(app) {
                log_android_error(&format!("Accessibility snapshot update failed ({error})"));
                app.event_error = Some(error);
            }
        }
    }
}

#[cfg(target_os = "android")]
fn post_android_frame_callback() -> bool {
    let choreographer = unsafe { AChoreographer_getInstance() };
    if choreographer.is_null() {
        return false;
    }
    if CHOREOGRAPHER_CALLBACK_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        CHOREOGRAPHER_FRAME_READY.store(false, Ordering::Release);
        unsafe {
            AChoreographer_postFrameCallback(
                choreographer,
                choreographer_frame_callback,
                std::ptr::null_mut(),
            );
        }
    }
    true
}

fn pump_until_frame_or_timeout(state: &mut WindowState, timeout: Duration) {
    #[cfg(target_os = "android")]
    if post_android_frame_callback() {
        let deadline = Instant::now() + timeout;
        let selected_id = state.host.selected_id;
        while state
            .host
            .apps
            .get(&selected_id)
            .is_some_and(|app| app.events.is_empty() && app.open)
            && !CHOREOGRAPHER_FRAME_READY.load(Ordering::Acquire)
        {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            pump(state, Some(remaining.min(Duration::from_millis(8))));
        }
        CHOREOGRAPHER_FRAME_READY.store(false, Ordering::Release);
        return;
    }

    pump(state, Some(timeout));
}

fn close_app(app: &mut App) {
    if app.open {
        app.open = false;
        app.surface_dimensions = None;
        app.redraw_pending = false;
        #[cfg(not(feature = "skia-gl"))]
        {
            app.surface = None;
        }
        #[cfg(feature = "skia-gl")]
        {
            app.gpu_surface = None;
        }
        if app.window_handle_id > 0 {
            crate::gui_window_registry::close(app.window_handle_id);
        }
        #[cfg(target_os = "android")]
        {
            clear_android_accessibility_snapshot();
            if let Ok(mut actions) = android_accessibility_action_queue().lock() {
                actions.clear();
            }
        }
        #[cfg(feature = "skia")]
        {
            for id in app.fonts.keys() {
                app.skia_renderer.unregister_font(*id);
            }
            for id in app.images.keys() {
                app.skia_renderer.unregister_image(*id);
            }
        }
        enqueue_event(app, NativeEvent::WindowClosed);
    }
}

fn load_font_from_database(
    database: &FontDatabase,
    family: Option<&str>,
    size: i64,
    weight: i64,
    italic: i32,
    allow_generic_fallback: bool,
) -> Result<FontResource, i32> {
    if !(6..=192).contains(&size)
        || !(100..=900).contains(&weight)
        || weight % 100 != 0
        || !(0..=1).contains(&italic)
        || family.is_some_and(str::is_empty)
    {
        return Err(ERROR_INVALID_PARAMETER);
    }

    let mut families = Vec::with_capacity(2);
    if let Some(family) = family {
        families.push(FontFamily::Name(family));
    }
    if family.is_none() || allow_generic_fallback {
        families.push(FontFamily::SansSerif);
    }
    let style = if italic == 1 {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    let query = FontQuery {
        families: &families,
        weight: FontWeight(weight as u16),
        stretch: FontStretch::Normal,
        style,
    };
    let id = database.query(&query).ok_or(ERROR_NOT_FOUND)?;
    let face = database.face(id).ok_or(ERROR_NOT_FOUND)?;
    let weight_delta = (weight - i64::from(face.weight.0)).clamp(-800, 800) as i16;
    #[cfg(any(not(feature = "skia"), test))]
    let synthetic_italic = italic == 1 && face.style == FontStyle::Normal;
    let (font, _font_data, _collection_index) = database
        .with_face_data(id, |data, collection_index| {
            let font_data = data.to_vec();
            Font::from_bytes(
                font_data.clone(),
                FontSettings {
                    collection_index,
                    ..FontSettings::default()
                },
            )
            .map(|font| (font, font_data, collection_index))
        })
        .ok_or(ERROR_NOT_FOUND)?
        .map_err(|_| ERROR_INVALID_PARAMETER)?;
    Ok(FontResource {
        font,
        size: size as f32,
        weight_delta,
        #[cfg(any(not(feature = "skia"), test))]
        synthetic_italic,
        #[cfg(any(not(feature = "skia"), test))]
        glyph_cache: RefCell::new(HashMap::new()),
        #[cfg(feature = "skia")]
        skia_data: _font_data,
        #[cfg(feature = "skia")]
        skia_collection_index: _collection_index,
        #[cfg(feature = "skia")]
        skia_weight: weight as i32,
        #[cfg(feature = "skia")]
        skia_italic: italic == 1,
    })
}

fn load_bundled_font(
    family: &str,
    path: &Path,
    size: i64,
    weight: i64,
    italic: i32,
) -> Result<FontResource, i32> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    if !extension.eq_ignore_ascii_case("ttf") && !extension.eq_ignore_ascii_case("otf") {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut database = FontDatabase::new();
    database.load_font_file(path).map_err(|_| ERROR_NOT_FOUND)?;
    load_font_from_database(&database, Some(family), size, weight, italic, false)
}

#[cfg(not(target_os = "android"))]
fn resolve_bundled_asset(path: &str) -> Result<PathBuf, i32> {
    let relative = Path::new(path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let executable = std::env::current_exe().map_err(|_| ERROR_NOT_FOUND)?;
    let root = executable
        .parent()
        .ok_or(ERROR_INVALID_PARAMETER)?
        .join("assets")
        .canonicalize()
        .map_err(|_| ERROR_NOT_FOUND)?;
    let resolved = root
        .join(relative)
        .canonicalize()
        .map_err(|_| ERROR_NOT_FOUND)?;
    if !resolved.starts_with(&root) || !resolved.is_file() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(resolved)
}

#[cfg(target_os = "android")]
fn resolve_bundled_asset(path: &str) -> Result<PathBuf, i32> {
    materialize_android_asset(path)
}

#[cfg(target_os = "android")]
fn materialize_android_asset(path: &str) -> Result<PathBuf, i32> {
    let relative = Path::new(path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let app = ANDROID_APP.with(|slot| {
        slot.try_borrow()
            .map_err(|_| ERROR_INVALID_STATE)?
            .as_ref()
            .cloned()
            .ok_or(ERROR_INVALID_STATE)
    })?;
    let root = app
        .internal_data_path()
        .ok_or(ERROR_NOT_FOUND)?
        .join("noctivue-assets");
    std::fs::create_dir_all(&root).map_err(|_| ERROR_IO)?;
    let root = root.canonicalize().map_err(|_| ERROR_IO)?;
    let destination = root.join(relative);
    let parent = destination.parent().ok_or(ERROR_INVALID_PARAMETER)?;
    std::fs::create_dir_all(parent).map_err(|_| ERROR_IO)?;
    let parent = parent.canonicalize().map_err(|_| ERROR_IO)?;
    if !parent.starts_with(&root) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if destination.is_file() {
        let resolved = destination.canonicalize().map_err(|_| ERROR_IO)?;
        return if resolved.starts_with(&root) {
            Ok(resolved)
        } else {
            Err(ERROR_INVALID_PARAMETER)
        };
    }
    let asset_name = CString::new(path).map_err(|_| ERROR_INVALID_PARAMETER)?;
    let asset_manager = app.asset_manager();
    let mut asset = match asset_manager.open(&asset_name) {
        Some(asset) => asset,
        None => {
            let native_path = path.replace('/', "\\");
            let native_name = CString::new(native_path).map_err(|_| ERROR_INVALID_PARAMETER)?;
            asset_manager.open(&native_name).ok_or(ERROR_NOT_FOUND)?
        }
    };
    let mut contents = Vec::new();
    asset
        .by_ref()
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut contents)
        .map_err(|_| ERROR_IO)?;
    if contents.len() > 64 * 1024 * 1024 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    std::fs::write(&destination, contents).map_err(|_| ERROR_IO)?;
    let resolved = destination.canonicalize().map_err(|_| ERROR_IO)?;
    if !resolved.starts_with(&root) || !resolved.is_file() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(resolved)
}

fn build_window_bootstrap(
    event_loop: &EventLoop<GuiUserEvent>,
    title: &str,
    width: i64,
    height: i64,
) -> WindowBootstrap {
    let _ = event_loop;
    let attributes: WindowAttributes = Window::default_attributes()
        .with_title(title)
        .with_inner_size(LogicalSize::new(width as f64, height as f64));
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    let attributes = attributes.with_visible(false);
    WindowBootstrap {
        attributes,
        window: None,
        #[cfg(not(feature = "skia-gl"))]
        context: None,
        #[cfg(not(feature = "skia-gl"))]
        surface: None,
        #[cfg(feature = "skia-gl")]
        gpu_surface: None,
        error: None,
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        accesskit_proxy: event_loop.create_proxy(),
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        accesskit_adapter: None,
    }
}

fn finish_window_bootstrap(window_handle_id: i64, bootstrap: WindowBootstrap) -> Result<App, i32> {
    if let Some(error) = bootstrap.error {
        return Err(error);
    }
    let window = bootstrap.window.ok_or(ERROR_INVALID_STATE)?;
    #[cfg(not(feature = "skia-gl"))]
    let context = bootstrap.context.ok_or(ERROR_INVALID_STATE)?;
    #[cfg(not(feature = "skia-gl"))]
    let surface = bootstrap.surface.ok_or(ERROR_INVALID_STATE)?;
    #[cfg(feature = "skia-gl")]
    let gpu_surface = bootstrap.gpu_surface.ok_or(ERROR_INVALID_STATE)?;
    let scale = window.scale_factor();
    let dpi = dpi_from_scale(scale);
    let size = window.inner_size();
    let (logical_width, logical_height) = logical_size_from_physical(size, scale);
    let mut font_database = FontDatabase::new();
    font_database.load_system_fonts();
    let default =
        load_font_from_database(&font_database, None, 16, 400, 0, true).or_else(|_| {
            let path = resolve_bundled_asset("gui/fonts/built-in/inter/Inter[opsz,wght].ttf")?;
            load_bundled_font("Inter", &path, 16, 400, 0)
        })?;
    let mut fonts = HashMap::new();
    fonts.insert(1, default);
    let mut app = App {
        window_handle_id,
        window,
        #[cfg(not(feature = "skia-gl"))]
        _context: context,
        #[cfg(not(feature = "skia-gl"))]
        surface: Some(surface),
        #[cfg(feature = "skia-gl")]
        gpu_surface: Some(gpu_surface),
        surface_dimensions: None,
        #[cfg(not(feature = "skia-gl"))]
        backing_pixels: Vec::new(),
        background: Color(0, 0, 0),
        commands: Vec::new(),
        clip_depth: 0,
        font_database,
        fonts,
        images: HashMap::new(),
        controls: Vec::new(),
        focused_control: None,
        events: VecDeque::new(),
        last_event: None,
        event_error: None,
        open: true,
        pointer_captured: false,
        cursor: (0, 0),
        cursor_physical: (0.0, 0.0),
        active_touch: None,
        redraw_pending: false,
        animation_running: false,
        last_animation_tick: Instant::now(),
        dpi,
        logical_width,
        logical_height,
        next_font_id: 2,
        next_image_id: 1,
        redraw_region: None,
        default_font: 1,
        pressed_control: None,
        #[cfg(any(feature = "a11y", target_os = "android"))]
        accessibility_focus: None,
        #[cfg(feature = "skia")]
        skia_renderer: crate::skia_backend::SkiaRenderer::new(),
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        accesskit_adapter: bootstrap.accesskit_adapter,
    };
    request_redraw(&mut app);
    enqueue_event(&mut app, NativeEvent::WindowOpened);
    Ok(app)
}

fn open_app(
    window_handle_id: i64,
    title: &str,
    width: i64,
    height: i64,
) -> Result<WindowState, i32> {
    if title.is_empty() || !valid_rect(0, 0, width, height) || width > 8192 || height > 8192 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    #[cfg(target_os = "android")]
    let mut event_loop = {
        let android_app = ANDROID_APP.with(|slot| {
            slot.try_borrow()
                .map_err(|_| ERROR_INVALID_STATE)?
                .as_ref()
                .cloned()
                .ok_or(ERROR_INVALID_STATE)
        })?;
        let mut builder = EventLoop::<GuiUserEvent>::with_user_event();
        builder.with_android_app(android_app);
        builder.build().map_err(|error| {
            let message = format!("Noctivue Android event-loop creation failed: {error}");
            log_android_error(&message);
            eprintln!("{message}");
            ERROR_INVALID_STATE
        })?
    };
    #[cfg(not(target_os = "android"))]
    let mut event_loop = EventLoop::<GuiUserEvent>::with_user_event()
        .build()
        .map_err(|_| ERROR_INVALID_STATE)?;
    let proxy = event_loop.create_proxy();
    #[cfg(target_os = "android")]
    {
        *android_event_loop_proxy()
            .lock()
            .map_err(|_| ERROR_INVALID_STATE)? = Some(proxy.clone());
    }
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut bootstrap = build_window_bootstrap(&event_loop, title, width, height);
    let startup_deadline = Instant::now() + Duration::from_secs(5);
    while bootstrap.window.is_none()
        && bootstrap.error.is_none()
        && Instant::now() < startup_deadline
    {
        if let winit::platform::pump_events::PumpStatus::Exit(code) =
            event_loop.pump_app_events(Some(Duration::from_millis(100)), &mut bootstrap)
        {
            return Err(if code == 0 {
                ERROR_INVALID_STATE
            } else {
                code.abs()
            });
        }
    }
    let app = finish_window_bootstrap(window_handle_id, bootstrap)?;
    let window_id = app.window.id();
    let apps = HashMap::from([(window_handle_id, app)]);
    let window_handles = HashMap::from([(window_id, window_handle_id)]);
    Ok(WindowState {
        event_loop,
        proxy,
        host: WindowHost {
            apps,
            window_handles,
            selected_id: window_handle_id,
            pending_window: None,
        },
    })
}

fn create_window_on_host(
    state: &mut WindowState,
    window_handle_id: i64,
    title: &str,
    width: i64,
    height: i64,
) -> Result<(), i32> {
    if state.host.apps.contains_key(&window_handle_id) || state.host.pending_window.is_some() {
        return Err(ERROR_ALREADY_EXISTS);
    }

    state.host.pending_window = Some(build_window_bootstrap(
        &state.event_loop,
        title,
        width,
        height,
    ));
    if state.proxy.send_event(GuiUserEvent::CreateWindow).is_err() {
        state.host.pending_window = None;
        return Err(ERROR_INVALID_STATE);
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while state
        .host
        .pending_window
        .as_ref()
        .is_some_and(|bootstrap| bootstrap.window.is_none() && bootstrap.error.is_none())
        && Instant::now() < deadline
    {
        pump(state, Some(Duration::from_millis(100)));
    }
    let bootstrap = state
        .host
        .pending_window
        .take()
        .ok_or(ERROR_INVALID_STATE)?;
    if bootstrap.window.is_none() && bootstrap.error.is_none() {
        return Err(ERROR_TIMEOUT);
    }
    let app = finish_window_bootstrap(window_handle_id, bootstrap)?;
    let native_id = app.window.id();
    state
        .host
        .window_handles
        .insert(native_id, window_handle_id);
    state.host.apps.insert(window_handle_id, app);
    state.host.selected_id = window_handle_id;
    Ok(())
}

impl winit::application::ApplicationHandler<GuiUserEvent> for WindowBootstrap {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = match event_loop.create_window(self.attributes.clone()) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                let message = format!("Noctivue native window creation failed: {error}");
                #[cfg(target_os = "android")]
                log_android_error(&message);
                eprintln!("{message}");
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        window.set_ime_allowed(false);
        #[cfg(not(feature = "skia-gl"))]
        let context = match Context::new(window.clone()) {
            Ok(context) => context,
            Err(_) => {
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        #[cfg(not(feature = "skia-gl"))]
        let surface = match Surface::new(&context, window.clone()) {
            Ok(surface) => surface,
            Err(_) => {
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        #[cfg(feature = "skia-gl")]
        let gpu_surface = match crate::skia_gl::GpuSurface::from_winit_window(&window) {
            Ok(surface) => surface,
            Err(error) => {
                let message = format!("Noctivue GPU initialization failed: {error}");
                #[cfg(target_os = "android")]
                log_android_error(&message);
                eprintln!("{message}");
                self.error = Some(ERROR_NOT_SUPPORTED);
                return;
            }
        };
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        {
            self.accesskit_adapter = Some(accesskit_winit::Adapter::with_event_loop_proxy(
                event_loop,
                &window,
                self.accesskit_proxy.clone(),
            ));
            window.set_visible(true);
        }
        self.window = Some(window);
        #[cfg(not(feature = "skia-gl"))]
        {
            self.context = Some(context);
            self.surface = Some(surface);
        }
        #[cfg(feature = "skia-gl")]
        {
            self.gpu_surface = Some(gpu_surface);
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }
}

#[cfg(any(not(feature = "skia"), test))]
fn blend_pixel(pixel: &mut u32, color: Color, alpha: u8) {
    if alpha == 0 {
        return;
    }
    let alpha = u32::from(alpha);
    let inverse = 255 - alpha;
    let red = (u32::from(color.0) * alpha + ((*pixel >> 16) & 0xff) * inverse) / 255;
    let green = (u32::from(color.1) * alpha + ((*pixel >> 8) & 0xff) * inverse) / 255;
    let blue = (u32::from(color.2) * alpha + (*pixel & 0xff) * inverse) / 255;
    *pixel = (red << 16) | (green << 8) | blue;
}

#[cfg(any(not(feature = "skia"), test))]
fn fill_rect(
    pixels: &mut [u32],
    pixel_width: usize,
    pixel_height: usize,
    scale: f64,
    rect: (i64, i64, i64, i64),
    clip: (i64, i64, i64, i64),
    color: Color,
    offset: crate::gui_render_offset::RenderOffset,
) {
    let Some((x, y, width, height)) = intersect_rect(rect, clip) else {
        return;
    };
    let left = ((x as f64 + offset.x) * scale)
        .max((clip.0 as f64 + offset.x) * scale)
        .max(0.0);
    let top = ((y as f64 + offset.y) * scale)
        .max((clip.1 as f64 + offset.y) * scale)
        .max(0.0);
    let right = (((x + width) as f64 + offset.x) * scale)
        .min(((clip.0 + clip.2) as f64 + offset.x) * scale)
        .min(pixel_width as f64);
    let bottom = (((y + height) as f64 + offset.y) * scale)
        .min(((clip.1 + clip.3) as f64 + offset.y) * scale)
        .min(pixel_height as f64);
    if right <= left || bottom <= top {
        return;
    }
    let packed = Color(color.0, color.1, color.2);
    for row in top.floor() as usize..bottom.ceil() as usize {
        let vertical_coverage =
            (bottom.min(row as f64 + 1.0) - top.max(row as f64)).clamp(0.0, 1.0);
        for column in left.floor() as usize..right.ceil() as usize {
            let horizontal_coverage =
                (right.min(column as f64 + 1.0) - left.max(column as f64)).clamp(0.0, 1.0);
            let coverage = (vertical_coverage * horizontal_coverage * 255.0).round() as u8;
            blend_pixel(&mut pixels[row * pixel_width + column], packed, coverage);
        }
    }
}

#[cfg(any(not(feature = "skia"), test))]
fn draw_image(
    pixels: &mut [u32],
    pixel_width: usize,
    pixel_height: usize,
    scale: f64,
    rect: (i64, i64, i64, i64),
    clip: (i64, i64, i64, i64),
    image: &RgbaImage,
    offset: crate::gui_render_offset::RenderOffset,
) {
    let (x, y, width, height) = rect;
    let Some((clip_x, clip_y, clip_width, clip_height)) = intersect_rect(rect, clip) else {
        return;
    };
    if image.width() == 0 || image.height() == 0 {
        return;
    }
    let origin_x = (x as f64 + offset.x) * scale;
    let origin_y = (y as f64 + offset.y) * scale;
    let scaled_width = width as f64 * scale;
    let scaled_height = height as f64 * scale;
    let left = origin_x
        .max((clip_x as f64 + offset.x) * scale)
        .max(0.0)
        .min(pixel_width as f64)
        .floor() as usize;
    let top = origin_y
        .max((clip_y as f64 + offset.y) * scale)
        .max(0.0)
        .min(pixel_height as f64)
        .floor() as usize;
    let right = (origin_x + scaled_width)
        .min((((clip_x + clip_width) as f64 + offset.x) * scale).ceil())
        .max(0.0)
        .min(pixel_width as f64) as usize;
    let bottom = (origin_y + scaled_height)
        .min((((clip_y + clip_height) as f64 + offset.y) * scale).ceil())
        .max(0.0)
        .min(pixel_height as f64) as usize;
    for py in top..bottom {
        for px in left..right {
            let coverage_x = (origin_x + scaled_width)
                .min(((clip_x + clip_width) as f64 + offset.x) * scale)
                .min(px as f64 + 1.0)
                - origin_x
                    .max((clip_x as f64 + offset.x) * scale)
                    .max(px as f64);
            let coverage_y = (origin_y + scaled_height)
                .min(((clip_y + clip_height) as f64 + offset.y) * scale)
                .min(py as f64 + 1.0)
                - origin_y
                    .max((clip_y as f64 + offset.y) * scale)
                    .max(py as f64);
            if coverage_x <= 0.0 || coverage_y <= 0.0 {
                continue;
            }
            let dx = px as f64 + 0.5 - origin_x;
            let dy = py as f64 + 0.5 - origin_y;
            let sx = (dx / scaled_width * f64::from(image.width()))
                .floor()
                .clamp(0.0, f64::from(image.width() - 1)) as u32;
            let sy = (dy / scaled_height * f64::from(image.height()))
                .floor()
                .clamp(0.0, f64::from(image.height() - 1)) as u32;
            let Rgba([red, green, blue, alpha]) = *image.get_pixel(sx, sy);
            let pixel = &mut pixels[py as usize * pixel_width + px as usize];
            let coverage = (coverage_x * coverage_y).clamp(0.0, 1.0);
            blend_pixel(
                pixel,
                Color(red, green, blue),
                (f64::from(alpha) * coverage).round() as u8,
            );
        }
    }
}

fn rasterize(app: &mut App) -> Result<(), i32> {
    let size = app.window.inner_size();
    if size.width == 0 || size.height == 0 {
        return Ok(());
    }
    #[cfg(not(feature = "skia-gl"))]
    let Some(width) = NonZeroU32::new(size.width) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    #[cfg(not(feature = "skia-gl"))]
    let Some(height) = NonZeroU32::new(size.height) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    let dimensions_changed = app.surface_dimensions != Some((size.width, size.height));
    if dimensions_changed {
        #[cfg(not(feature = "skia-gl"))]
        app.surface
            .as_mut()
            .ok_or(ERROR_INVALID_STATE)?
            .resize(width, height)
            .map_err(|_| ERROR_IO)?;
        app.surface_dimensions = Some((size.width, size.height));
    }
    let scale = app.window.scale_factor();
    let render_offset = crate::gui_render_offset::current();
    #[cfg(not(feature = "skia-gl"))]
    let pixel_width = size.width as usize;
    #[cfg(not(feature = "skia-gl"))]
    let pixel_height = size.height as usize;
    let redraw_region = if dimensions_changed {
        None
    } else {
        app.redraw_region
    };
    let redraw_bounds =
        redraw_region.unwrap_or((0, 0, app.logical_width as i64, app.logical_height as i64));
    #[cfg(not(feature = "skia"))]
    let logical_width = app.logical_width as i64;
    #[cfg(not(feature = "skia"))]
    let logical_height = app.logical_height as i64;
    #[cfg(not(feature = "skia"))]
    let background = app.background;
    #[cfg(not(feature = "skia"))]
    let packed =
        (u32::from(background.0) << 16) | (u32::from(background.1) << 8) | u32::from(background.2);
    #[cfg(not(feature = "skia-gl"))]
    if dimensions_changed {
        app.backing_pixels.resize(pixel_width * pixel_height, 0);
    }
    #[cfg(feature = "skia")]
    render_skia(
        app,
        size.width,
        size.height,
        scale,
        Some(redraw_bounds),
        (render_offset.x, render_offset.y),
    )?;
    #[cfg(feature = "skia-gl")]
    return Ok(());

    #[cfg(not(feature = "skia"))]
    {
        let commands = &app.commands;
        let images = &app.images;
        let controls = &app.controls;
        let default_font = app.default_font;
        let focused_control = app.focused_control;
        let fonts = &app.fonts;
        let pixels = &mut app.backing_pixels;
        if redraw_region.is_none() {
            pixels.fill(packed);
        } else {
            fill_rect(
                pixels,
                pixel_width,
                pixel_height,
                scale,
                redraw_bounds,
                (0, 0, logical_width, logical_height),
                background,
                render_offset,
            );
        }
        let viewport = (0, 0, logical_width, logical_height);
        let mut clip_stack = vec![intersect_rect(viewport, redraw_bounds).unwrap_or((0, 0, 0, 0))];
        for command in commands {
            let clip = *clip_stack
                .last()
                .unwrap_or(&(0, 0, logical_width, logical_height));
            match command {
                DrawCommand::PushClip(x, y, width, height) => {
                    let next =
                        intersect_rect((*x, *y, *width, *height), clip).unwrap_or((0, 0, 0, 0));
                    clip_stack.push(next);
                }
                DrawCommand::PopClip => {
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                }
                DrawCommand::FillRect(x, y, width, height, color) => fill_rect(
                    pixels,
                    pixel_width,
                    pixel_height,
                    scale,
                    (*x, *y, *width, *height),
                    clip,
                    *color,
                    render_offset,
                ),
                DrawCommand::Image(x, y, width, height, id) => {
                    if let Some(image) = images.get(id) {
                        draw_image(
                            pixels,
                            pixel_width,
                            pixel_height,
                            scale,
                            (*x, *y, *width, *height),
                            clip,
                            image,
                            render_offset,
                        );
                    }
                }
                DrawCommand::Text(x, y, text, color, font_id) => {
                    let id = (*font_id).unwrap_or(default_font);
                    if let Some(font) = fonts.get(&id) {
                        draw_text_pixels(
                            pixels,
                            pixel_width,
                            pixel_height,
                            scale,
                            *x,
                            *y,
                            text,
                            *color,
                            font,
                            clip,
                            render_offset,
                        );
                    }
                }
                DrawCommand::RoundRect(..)
                | DrawCommand::Stroke(..)
                | DrawCommand::Gradient(..)
                | DrawCommand::Shadow(..)
                | DrawCommand::Path(..)
                | DrawCommand::BackdropBlur(..) => return Err(ERROR_NOT_SUPPORTED),
            }
        }
        for (control_id, control) in controls {
            if !control.visible {
                continue;
            }
            let control_clip = intersect_rect(
                (control.x, control.y, control.width, control.height),
                redraw_bounds,
            )
            .unwrap_or((0, 0, 0, 0));
            let fill = if control.enabled {
                Color(48, 52, 60)
            } else {
                Color(36, 38, 42)
            };
            fill_rect(
                pixels,
                pixel_width,
                pixel_height,
                scale,
                (control.x, control.y, control.width, control.height),
                control_clip,
                fill,
                render_offset,
            );
            fill_rect(
                pixels,
                pixel_width,
                pixel_height,
                scale,
                (control.x, control.y, control.width, 1),
                control_clip,
                Color(100, 110, 125),
                render_offset,
            );
            if let Some(font) = fonts.get(&default_font) {
                let text = if control.text_input {
                    displayed_text(&control)
                } else {
                    control.label.clone()
                };
                let baseline = control
                    .y
                    .saturating_add(((control.height + font.size as i64) / 2).min(control.height));
                draw_text_pixels(
                    pixels,
                    pixel_width,
                    pixel_height,
                    scale,
                    control.x.saturating_add(6),
                    baseline,
                    &text,
                    Color(235, 238, 242),
                    font,
                    control_clip,
                    render_offset,
                );
                if control.text_input
                    && focused_control == Some(*control_id)
                    && (control.composition.is_empty() || control.composition_cursor.is_some())
                {
                    if !control.composition.is_empty() {
                        let composition_width =
                            (text_advance_pixels(font, &control.composition, scale) / scale)
                                .ceil()
                                .max(1.0) as i64;
                        fill_rect(
                            pixels,
                            pixel_width,
                            pixel_height,
                            scale,
                            (
                                text_caret_x(&control, font, scale),
                                baseline.saturating_add(2),
                                composition_width,
                                1,
                            ),
                            control_clip,
                            Color(235, 238, 242),
                            render_offset,
                        );
                    }
                    let caret_x = text_caret_x(&control, font, scale);
                    let caret_height = control.height.saturating_sub(6).max(1);
                    let caret_y = control
                        .y
                        .saturating_add((control.height - caret_height) / 2);
                    fill_rect(
                        pixels,
                        pixel_width,
                        pixel_height,
                        scale,
                        (caret_x, caret_y, 1, caret_height),
                        control_clip,
                        Color(235, 238, 242),
                        render_offset,
                    );
                }
            }
        }
    }
    #[cfg(not(feature = "skia-gl"))]
    {
        let pixels = &app.backing_pixels;
        let surface = app.surface.as_mut().ok_or(ERROR_INVALID_STATE)?;
        let mut buffer = surface.buffer_mut().map_err(|_| ERROR_IO)?;
        buffer.copy_from_slice(pixels.as_slice());
        buffer.present().map_err(|_| ERROR_IO)
    }
}

#[cfg(feature = "skia")]
fn render_skia(
    app: &mut App,
    width: u32,
    height: u32,
    scale: f64,
    dirty: Option<(i64, i64, i64, i64)>,
    offset: (f64, f64),
) -> Result<(), i32> {
    use crate::skia_backend::Op;

    #[cfg(feature = "skia-gl")]
    let _ = dirty;
    let renderer = &mut app.skia_renderer;
    for (id, font) in &app.fonts {
        if !renderer.has_font(*id) {
            renderer
                .register_font(
                    *id,
                    &font.skia_data,
                    font.skia_collection_index,
                    font.size,
                    font.skia_weight,
                    font.skia_italic,
                )
                .map_err(|_| ERROR_INVALID_STATE)?;
        }
    }
    for (id, image) in &app.images {
        if !renderer.has_image(*id)
            && !renderer.register_image_rgba(*id, image.width(), image.height(), image.as_raw())
        {
            return Err(ERROR_INVALID_STATE);
        }
    }

    let mut ops = Vec::with_capacity(app.commands.len() + app.controls.len() * 6 + 1);
    for command in &app.commands {
        match command {
            DrawCommand::PushClip(x, y, width, height) => {
                ops.push(Op::PushClip((*x, *y, *width, *height)));
            }
            DrawCommand::PopClip => ops.push(Op::PopClip),
            DrawCommand::FillRect(x, y, width, height, color) => {
                ops.push(Op::FillRect(
                    (*x, *y, *width, *height),
                    [color.0, color.1, color.2],
                ));
            }
            DrawCommand::Image(x, y, width, height, id) => {
                ops.push(Op::Image((*x, *y, *width, *height), *id));
            }
            DrawCommand::RoundRect(x, y, width, height, radius, color) => {
                ops.push(Op::RoundRect {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    color: *color,
                });
            }
            DrawCommand::Stroke(x, y, width, height, radius, stroke, color) => {
                ops.push(Op::Stroke {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    width: *stroke as f32,
                    color: *color,
                });
            }
            DrawCommand::Gradient(x, y, width, height, from, to, vertical, radius) => {
                ops.push(Op::Gradient {
                    rect: (*x, *y, *width, *height),
                    from: *from,
                    to: *to,
                    vertical: *vertical,
                    radius: *radius as f32,
                });
            }
            DrawCommand::Shadow(x, y, width, height, radius, blur, dx, dy, color) => {
                ops.push(Op::Shadow {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    blur: *blur as f32,
                    dx: *dx as f32,
                    dy: *dy as f32,
                    color: *color,
                });
            }
            DrawCommand::Path(x, y, path, color, stroke) => ops.push(Op::Path {
                x: *x,
                y: *y,
                svg: path,
                color: *color,
                stroke_width: *stroke as f32,
            }),
            DrawCommand::BackdropBlur(x, y, width, height, radius, sigma) => {
                ops.push(Op::BackdropBlur {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    sigma: *sigma as f32,
                });
            }
            DrawCommand::Text(x, y, text, color, font_id) => {
                ops.push(Op::Text {
                    x: *x,
                    baseline: *y,
                    text,
                    color: [color.0, color.1, color.2],
                    font: font_id.unwrap_or(app.default_font),
                });
            }
        }
    }

    let labels: Vec<String> = app
        .controls
        .iter()
        .map(|(_, control)| {
            if control.text_input {
                displayed_text(control)
            } else {
                control.label.clone()
            }
        })
        .collect();
    let viewport = (0, 0, app.logical_width as i64, app.logical_height as i64);
    ops.insert(0, Op::PushClip(viewport));
    for ((control_id, control), text) in app.controls.iter().zip(&labels) {
        if !control.visible {
            continue;
        }
        let bounds = (control.x, control.y, control.width, control.height);
        ops.push(Op::PushClip(bounds));
        let [red, green, blue, alpha] = control.background;
        let fill = if control.enabled {
            [red, green, blue]
        } else {
            [36, 38, 42]
        };
        if control.corner_radius > 0 || (control.enabled && alpha < 255) {
            ops.push(Op::RoundRect {
                rect: bounds,
                radius: control.corner_radius as f32,
                color: [red, green, blue, if control.enabled { alpha } else { 255 }],
            });
        } else {
            ops.push(Op::FillRect(bounds, fill));
            ops.push(Op::FillRect(
                (control.x, control.y, control.width, 1),
                [100, 110, 125],
            ));
        }
        if let Some(font) = app.fonts.get(&app.default_font) {
            let baseline = control
                .y
                .saturating_add(((control.height + font.size as i64) / 2).min(control.height));
            let text_x = if control.corner_radius > 0 {
                let text_width = text_advance_pixels(font, text, scale) / scale;
                control.x + (((control.width as f64 - text_width) / 2.0).floor() as i64).max(0)
            } else {
                control.x.saturating_add(6)
            };
            ops.push(Op::Text {
                x: text_x,
                baseline,
                text,
                color: [235, 238, 242],
                font: app.default_font,
            });
            if control.text_input
                && app.focused_control == Some(*control_id)
                && (control.composition.is_empty() || control.composition_cursor.is_some())
            {
                if !control.composition.is_empty() {
                    let composition_width = (text_advance_pixels(font, &control.composition, scale)
                        / scale)
                        .ceil()
                        .max(1.0) as i64;
                    ops.push(Op::FillRect(
                        (
                            text_caret_x(control, font, scale),
                            baseline.saturating_add(2),
                            composition_width,
                            1,
                        ),
                        [235, 238, 242],
                    ));
                }
                let caret_height = control.height.saturating_sub(6).max(1);
                let caret_y = control
                    .y
                    .saturating_add((control.height - caret_height) / 2);
                ops.push(Op::FillRect(
                    (text_caret_x(control, font, scale), caret_y, 1, caret_height),
                    [235, 238, 242],
                ));
            }
        }
        ops.push(Op::PopClip);
    }
    ops.push(Op::PopClip);

    #[cfg(feature = "skia-gl")]
    {
        app.gpu_surface
            .as_mut()
            .ok_or(ERROR_INVALID_STATE)?
            .render(
                renderer,
                &ops,
                width,
                height,
                scale,
                [app.background.0, app.background.1, app.background.2],
                offset,
            )
            .map_err(|error| {
                eprintln!("Noctivue GPU rendering failed: {error}");
                ERROR_NOT_SUPPORTED
            })
    }
    #[cfg(not(feature = "skia-gl"))]
    {
        renderer
            .render_raster_with_offset(
                width,
                height,
                &ops,
                scale,
                [app.background.0, app.background.1, app.background.2],
                dirty,
                offset,
            )
            .map_err(|_| ERROR_INVALID_STATE)?;
        renderer
            .read_xrgb(&mut app.backing_pixels)
            .map_err(|_| ERROR_INVALID_STATE)
    }
}

#[cfg(any(not(feature = "skia"), test))]
fn draw_text_pixels(
    pixels: &mut [u32],
    pixel_width: usize,
    pixel_height: usize,
    scale: f64,
    x: i64,
    baseline: i64,
    text: &str,
    color: Color,
    font: &FontResource,
    clip: (i64, i64, i64, i64),
    offset: crate::gui_render_offset::RenderOffset,
) {
    let px_size = (font.size * scale as f32).max(1.0);
    let mut pen_x = (x as f64 + offset.x) * scale;
    let baseline = (baseline as f64 + offset.y) * scale;
    let embolden = embolden_pixels(font.weight_delta);
    let lightening = if font.weight_delta < 0 {
        (u32::from(font.weight_delta.unsigned_abs()) * 96 / 800) as u8
    } else {
        0
    };
    let clip_left = ((clip.0 as f64 + offset.x) * scale).max(0.0);
    let clip_top = ((clip.1 as f64 + offset.y) * scale).max(0.0);
    let clip_right = (((clip.0 + clip.2) as f64 + offset.x) * scale).min(pixel_width as f64);
    let clip_bottom = (((clip.1 + clip.3) as f64 + offset.y) * scale).min(pixel_height as f64);
    let mut glyph_cache = font.glyph_cache.borrow_mut();
    for character in text.chars() {
        let key = (px_size.to_bits(), character);
        if glyph_cache.len() >= 512 && !glyph_cache.contains_key(&key) {
            glyph_cache.clear();
        }
        let (metrics, bitmap) = glyph_cache
            .entry(key)
            .or_insert_with(|| font.font.rasterize(character, px_size));
        let left = pen_x + f64::from(metrics.xmin);
        let top = baseline - f64::from(metrics.height as i32) - f64::from(metrics.ymin);
        for gy in 0..metrics.height {
            let glyph_y = top + gy as f64;
            let first_y = glyph_y.floor().max(clip_top) as usize;
            let end_y = (glyph_y + 1.0).ceil().min(clip_bottom) as usize;
            for gx in 0..metrics.width {
                let shear = if font.synthetic_italic {
                    ((metrics.height - gy) as f32 * 0.2).round() as f64
                } else {
                    0.0
                };
                let glyph_x = left + gx as f64 + shear;
                let coverage = (u16::from(bitmap[gy * metrics.width + gx])
                    * u16::from(255 - lightening)
                    / 255) as f64;
                if coverage == 0.0 {
                    continue;
                }
                for extra in 0..=embolden {
                    let source_x = glyph_x + extra as f64;
                    let first_x = source_x.floor().max(clip_left) as usize;
                    let end_x = (source_x + 1.0).ceil().min(clip_right) as usize;
                    for py in first_y..end_y {
                        let vertical_coverage =
                            (glyph_y + 1.0).min(py as f64 + 1.0) - glyph_y.max(py as f64);
                        for px in first_x..end_x {
                            let horizontal_coverage =
                                (source_x + 1.0).min(px as f64 + 1.0) - source_x.max(px as f64);
                            let alpha = (coverage * horizontal_coverage * vertical_coverage)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            blend_pixel(&mut pixels[py * pixel_width + px], color, alpha);
                        }
                    }
                }
            }
        }
        pen_x += f64::from(metrics.advance_width.round()) + embolden as f64;
    }
}

#[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
fn accesskit_tree_update(app: &App) -> Result<accesskit::TreeUpdate, i32> {
    use crate::gui_a11y::{A11yNode, A11yRole, A11yTree};
    use std::collections::HashMap;

    fn build_children(
        parent_id: i32,
        parent_ids: &HashMap<i32, i32>,
        nodes: &mut HashMap<i32, A11yNode>,
        depth: usize,
    ) -> Result<Vec<A11yNode>, i32> {
        if depth > 256 {
            return Err(ERROR_INVALID_STATE);
        }
        let mut child_ids: Vec<i32> = parent_ids
            .iter()
            .filter_map(|(id, parent)| (*parent == parent_id).then_some(*id))
            .collect();
        child_ids.sort_unstable();
        let mut children = Vec::with_capacity(child_ids.len());
        for id in child_ids {
            let mut node = nodes.remove(&id).ok_or(ERROR_INVALID_STATE)?;
            node.children = build_children(id, parent_ids, nodes, depth + 1)?;
            children.push(node);
        }
        Ok(children)
    }

    fn role_from_code(code: i32) -> Option<A11yRole> {
        Some(match code {
            0 => A11yRole::Group,
            1 => A11yRole::Label,
            2 => A11yRole::Heading,
            3 => A11yRole::TextInput,
            4 => A11yRole::Button,
            5 => A11yRole::Link,
            6 => A11yRole::CheckBox,
            7 => A11yRole::RadioButton,
            8 => A11yRole::Switch,
            9 => A11yRole::Slider,
            10 => A11yRole::ComboBox,
            11 => A11yRole::List,
            12 => A11yRole::ListItem,
            13 => A11yRole::Table,
            14 => A11yRole::ColumnHeader,
            15 => A11yRole::Tab,
            16 => A11yRole::MenuItem,
            17 => A11yRole::Dialog,
            18 => A11yRole::Alert,
            19 => A11yRole::ProgressIndicator,
            20 => A11yRole::Image,
            21 => A11yRole::PasswordInput,
            _ => return None,
        })
    }

    let registered = crate::gui_accessibility::for_window(app.accessibility_window_id())
        .map_err(|_| ERROR_INVALID_STATE)?;
    let root_bounds = (
        0.0,
        0.0,
        f64::from(app.logical_width),
        f64::from(app.logical_height),
    );
    let mut nodes = HashMap::new();
    let mut parent_ids = HashMap::new();
    for (id, control) in &app.controls {
        if !control.visible {
            continue;
        }
        let semantic = registered.iter().find(|node| node.control_id == *id);
        parent_ids.insert(*id, semantic.map_or(0, |node| node.parent_id));
        let role = semantic
            .and_then(|node| role_from_code(node.role))
            .unwrap_or(if control.text_input {
                A11yRole::TextInput
            } else {
                A11yRole::Button
            });
        let name = semantic
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| control.label.clone());
        let bounds = semantic
            .map(|node| {
                (
                    node.x as f64,
                    node.y as f64,
                    node.width as f64,
                    node.height as f64,
                )
            })
            .unwrap_or((
                control.x as f64,
                control.y as f64,
                control.width as f64,
                control.height as f64,
            ));
        nodes.insert(
            *id,
            A11yNode {
                id: *id as u64 + 1,
                role,
                name,
                value: semantic
                    .filter(|node| node.role != 21)
                    .and_then(|node| node.value.clone()),
                bounds: Some(bounds),
                disabled: semantic
                    .map_or(!control.enabled, |node| node.disabled || !control.enabled),
                checked: semantic.and_then(|node| node.checked),
                selected: semantic.is_some_and(|node| node.selected),
                heading_level: None,
                caret: None,
                children: Vec::new(),
            },
        );
    }

    for node in registered
        .iter()
        .filter(|node| !app.controls.iter().any(|(id, _)| *id == node.control_id))
    {
        let Some(role) = role_from_code(node.role) else {
            continue;
        };
        parent_ids.insert(node.control_id, node.parent_id);
        nodes.insert(
            node.control_id,
            A11yNode {
                id: node.control_id as u64 + 1,
                role,
                name: node.name.clone(),
                value: if node.role == 21 {
                    None
                } else {
                    node.value.clone()
                },
                bounds: Some((
                    node.x as f64,
                    node.y as f64,
                    node.width as f64,
                    node.height as f64,
                )),
                disabled: node.disabled,
                checked: node.checked,
                selected: node.selected,
                heading_level: None,
                caret: None,
                children: Vec::new(),
            },
        );
    }
    if parent_ids
        .values()
        .any(|parent_id| *parent_id > 0 && !nodes.contains_key(parent_id))
    {
        return Err(ERROR_INVALID_STATE);
    }
    let children = build_children(0, &parent_ids, &mut nodes, 0)?;
    if !nodes.is_empty() {
        return Err(ERROR_INVALID_STATE);
    }
    let tree = A11yTree {
        root: A11yNode {
            id: 0,
            role: A11yRole::Window,
            name: app.window.title(),
            value: None,
            bounds: Some(root_bounds),
            disabled: false,
            checked: None,
            selected: false,
            heading_level: None,
            caret: None,
            children,
        },
    };
    let focus = app
        .focused_control
        .or(app.accessibility_focus)
        .filter(|id| *id >= 0)
        .map(|id| id as u64 + 1);
    Ok(crate::gui_a11y::kit::to_tree_update(&tree, focus))
}

#[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
fn update_accesskit(app: &mut App) {
    match accesskit_tree_update(app) {
        Ok(update) => {
            if let Some(adapter) = &mut app.accesskit_adapter {
                adapter.update_if_active(|| update);
            }
        }
        Err(error) => app.event_error = Some(error),
    }
}

impl winit::application::ApplicationHandler<GuiUserEvent> for App {
    fn resumed(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(all(target_os = "android", not(feature = "skia-gl")))]
        {
            match Surface::new(&self._context, self.window.clone()) {
                Ok(surface) => {
                    self.surface = Some(surface);
                    self.surface_dimensions = None;
                    request_redraw(self);
                }
                Err(_) => self.event_error = Some(ERROR_IO),
            }
        }
        #[cfg(all(target_os = "android", feature = "skia-gl"))]
        {
            if self.gpu_surface.is_none() {
                match crate::skia_gl::GpuSurface::from_winit_window(&self.window) {
                    Ok(surface) => self.gpu_surface = Some(surface),
                    Err(error) => {
                        eprintln!("Noctivue GPU resume failed: {error}");
                        self.event_error = Some(ERROR_NOT_SUPPORTED);
                        return;
                    }
                }
            }
            self.surface_dimensions = None;
            request_redraw(self);
        }
    }

    fn suspended(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(all(target_os = "android", not(feature = "skia-gl")))]
        {
            self.surface = None;
            self.surface_dimensions = None;
            self.redraw_pending = false;
        }
        #[cfg(all(target_os = "android", feature = "skia-gl"))]
        {
            self.gpu_surface = None;
            self.surface_dimensions = None;
            self.redraw_pending = false;
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if window_id != self.window.id() {
            return;
        }
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        if let Some(adapter) = &mut self.accesskit_adapter {
            adapter.process_event(&self.window, &event);
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            if let Err(error) = rasterize(self) {
                #[cfg(target_os = "android")]
                log_android_error(&format!("Noctivue GPU rendering failed ({error})"));
                self.event_error = Some(error);
            }
            self.redraw_pending = false;
            self.redraw_region = None;
            #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
            update_accesskit(self);
            return;
        }
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        let update_accessibility = matches!(
            &event,
            WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::Ime(_)
                | WindowEvent::Focused(_)
        );
        handle_window_event(self, event);
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        if update_accessibility {
            update_accesskit(self);
        }
    }

    #[cfg(target_os = "android")]
    fn user_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        event: GuiUserEvent,
    ) {
        if matches!(event, GuiUserEvent::AndroidAccessibility) {
            apply_android_accessibility_actions(self);
            if let Err(error) = update_android_accessibility_snapshot(self) {
                self.event_error = Some(error);
            }
        }
    }

    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    fn user_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        event: GuiUserEvent,
    ) {
        let GuiUserEvent::AccessKit(event) = event else {
            return;
        };
        if event.window_id != self.window.id() {
            return;
        }
        match event.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => update_accesskit(self),
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                let Some(control_id) = request.target_node.0.checked_sub(1) else {
                    return;
                };
                let Ok(control_id) = i32::try_from(control_id) else {
                    return;
                };
                let control = self.controls.iter().find(|(id, _)| *id == control_id);
                let control_available =
                    control.is_some_and(|(_, control)| control.enabled && control.visible);
                let control_is_text_input = control.is_some_and(|(_, control)| control.text_input);
                let registered =
                    crate::gui_accessibility::get(self.accessibility_window_id(), control_id);
                let registered_available = registered.as_ref().is_some_and(|node| {
                    !node.disabled && matches!(node.role, 3..=10 | 15..=16 | 21)
                });
                if request.action == accesskit::Action::Click {
                    if control_available || registered_available {
                        enqueue_event(self, NativeEvent::ControlActivated(control_id));
                    }
                } else if request.action == accesskit::Action::Focus {
                    if control_available || registered_available {
                        self.accessibility_focus = Some(control_id);
                        if control_is_text_input {
                            set_focused_control(self, Some(control_id));
                        }
                        enqueue_event(self, NativeEvent::ControlFocused(control_id));
                    }
                } else if request.action == accesskit::Action::SetValue {
                    if let Some(accesskit::ActionData::Value(value)) = request.data {
                        if let Some((_, control)) =
                            self.controls.iter_mut().find(|(id, control)| {
                                *id == control_id
                                    && control.text_input
                                    && control.enabled
                                    && control.visible
                            })
                        {
                            control.value = value.to_string();
                            control.caret = control.value.chars().count();
                            control.composition.clear();
                            control.composition_cursor = None;
                            enqueue_event(self, NativeEvent::ControlChanged(control_id));
                            request_redraw(self);
                        } else if registered
                            .as_ref()
                            .is_some_and(|node| node.role == 3 && !node.disabled)
                        {
                            enqueue_event(
                                self,
                                NativeEvent::ControlValueChanged(control_id, value.to_string()),
                            );
                        }
                    }
                }
                update_accesskit(self);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
        }
    }
}

impl winit::application::ApplicationHandler<GuiUserEvent> for WindowHost {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        for app in self.apps.values_mut().filter(|app| app.open) {
            app.resumed(event_loop);
        }
        if let Some(bootstrap) = &mut self.pending_window {
            if bootstrap.window.is_none() && bootstrap.error.is_none() {
                bootstrap.resumed(event_loop);
            }
        }
    }

    fn suspended(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        for app in self.apps.values_mut().filter(|app| app.open) {
            app.suspended(event_loop);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if let Some(handle_id) = self.window_handles.get(&window_id).copied() {
            if let Some(app) = self.apps.get_mut(&handle_id) {
                let destroyed = matches!(&event, WindowEvent::Destroyed);
                app.window_event(event_loop, window_id, event);
                if !app.open && !destroyed {
                    app.window.set_visible(false);
                }
            }
        } else if let Some(bootstrap) = &mut self.pending_window {
            if bootstrap
                .window
                .as_ref()
                .is_some_and(|window| window.id() == window_id)
            {
                bootstrap.window_event(event_loop, window_id, event);
            }
        }
    }

    fn user_event(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, event: GuiUserEvent) {
        match event {
            GuiUserEvent::CreateWindow => {
                if let Some(bootstrap) = &mut self.pending_window {
                    if bootstrap.window.is_none() && bootstrap.error.is_none() {
                        bootstrap.resumed(event_loop);
                    }
                }
            }
            #[cfg(target_os = "android")]
            GuiUserEvent::AndroidAccessibility => {
                if let Some(app) = self.apps.get_mut(&self.selected_id) {
                    app.user_event(event_loop, GuiUserEvent::AndroidAccessibility);
                }
            }
            #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
            GuiUserEvent::AccessKit(event) => {
                if let Some(handle_id) = self.window_handles.get(&event.window_id).copied() {
                    if let Some(app) = self.apps.get_mut(&handle_id) {
                        app.user_event(event_loop, GuiUserEvent::AccessKit(event));
                    }
                }
            }
        }
    }

    fn exiting(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        for app in self.apps.values_mut() {
            close_app(app);
        }
    }
}

unsafe fn read_c_string(pointer: *const u8) -> Result<String, i32> {
    if pointer.is_null() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    CStr::from_ptr(pointer.cast())
        .to_str()
        .map(str::to_owned)
        .map_err(|_| ERROR_INVALID_PARAMETER)
}

fn with_app<R>(f: impl FnOnce(&mut App) -> Result<R, i32>) -> Result<R, i32> {
    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let state = window.as_mut().ok_or(ERROR_INVALID_STATE)?;
        let selected_id = state.host.selected_id;
        let app = state
            .host
            .apps
            .get_mut(&selected_id)
            .ok_or(ERROR_INVALID_STATE)?;
        let result = f(app)?;
        #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
        update_accesskit(app);
        Ok(result)
    })
}

pub fn render_offset_changed() {
    let _ = with_app(|app| {
        app.redraw_region = None;
        request_redraw(app);
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_window_open(
    title: *const u8,
    width: i64,
    height: i64,
) -> i32 {
    let title = match read_c_string(title) {
        Ok(title) => title,
        Err(error) => return -error,
    };
    WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => return -ERROR_INVALID_STATE,
        };
        if let Some(state) = window.as_mut() {
            if !state.host.apps.is_empty() {
                return -ERROR_ALREADY_EXISTS;
            }
            return create_window_on_host(state, 0, &title, width, height)
                .map_or_else(|error| -error, |_| 0);
        }
        match open_app(0, &title, width, height) {
            Ok(state) => {
                *window = Some(state);
                #[cfg(target_os = "android")]
                log_android_info("Noctivue GUI window opened");
                0
            }
            Err(error) => {
                let message = format!("Noctivue GUI window open failed ({error})");
                #[cfg(target_os = "android")]
                log_android_error(&message);
                eprintln!("{message}");
                -error
            }
        }
    })
}

pub(crate) fn open_window_for_id(
    window_handle_id: i64,
    title: &str,
    width: i64,
    height: i64,
) -> Result<(), i32> {
    if window_handle_id <= 0
        || title.is_empty()
        || !valid_rect(0, 0, width, height)
        || width > 8192
        || height > 8192
    {
        return Err(ERROR_INVALID_PARAMETER);
    }

    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        if window.is_none() {
            *window = Some(open_app(window_handle_id, title, width, height)?);
            return Ok(());
        }

        let state = window.as_mut().ok_or(ERROR_INVALID_STATE)?;
        if state.host.apps.contains_key(&window_handle_id) {
            return Err(ERROR_ALREADY_EXISTS);
        }
        #[cfg(target_os = "android")]
        if !state.host.apps.is_empty() {
            return Err(ERROR_NOT_SUPPORTED);
        }

        create_window_on_host(state, window_handle_id, title, width, height)
    })
}

pub(crate) fn select_window_for_id(window_handle_id: i64) -> Result<bool, i32> {
    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let Some(state) = window.as_mut() else {
            return Ok(false);
        };
        let Some(app) = state.host.apps.get(&window_handle_id) else {
            return Ok(false);
        };
        if !app.open && app.events.is_empty() {
            return Ok(false);
        }
        state.host.selected_id = window_handle_id;
        Ok(true)
    })
}

pub(crate) fn resize_window_for_id(
    window_handle_id: i64,
    width: i64,
    height: i64,
) -> Result<bool, i32> {
    if !valid_rect(0, 0, width, height) || width > 8192 || height > 8192 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let Some(state) = window.as_mut() else {
            return Ok(false);
        };
        let Some(app) = state.host.apps.get_mut(&window_handle_id) else {
            return Ok(false);
        };
        if !app.open {
            return Ok(false);
        }
        let _ = app
            .window
            .request_inner_size(LogicalSize::new(width as f64, height as f64));
        Ok(true)
    })
}

pub(crate) fn close_window_for_id(window_handle_id: i64) -> Result<bool, i32> {
    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let Some(state) = window.as_mut() else {
            return Ok(false);
        };
        let Some(app) = state.host.apps.get_mut(&window_handle_id) else {
            return Ok(false);
        };
        app.window.set_visible(false);
        close_app(app);
        Ok(true)
    })
}

pub(crate) fn destroy_window_for_id(window_handle_id: i64) -> Result<bool, i32> {
    WINDOW.with(|window| {
        let mut window = window.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let Some(state) = window.as_mut() else {
            return Ok(false);
        };
        if let Some(app) = state.host.apps.get_mut(&window_handle_id) {
            app.window.set_visible(false);
            close_app(app);
        } else {
            return Ok(false);
        }
        let Some(app) = state.host.apps.remove(&window_handle_id) else {
            return Ok(false);
        };
        state.host.window_handles.remove(&app.window.id());
        if state.host.selected_id == window_handle_id {
            state.host.selected_id = state
                .host
                .apps
                .iter()
                .filter(|(_, app)| app.open || !app.events.is_empty())
                .map(|(id, _)| *id)
                .min()
                .unwrap_or(0);
        }
        Ok(true)
    })
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_add_button(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    label: *const u8,
) -> i32 {
    let label = match read_c_string(label) {
        Ok(label) => label,
        Err(error) => return -error,
    };
    with_app(|app| {
        add_control(
            app,
            id,
            Control {
                x,
                y,
                width,
                height,
                label,
                value: String::new(),
                composition: String::new(),
                composition_cursor: None,
                visible: true,
                enabled: true,
                text_input: false,
                caret: 0,
                background: [48, 52, 60, 255],
                corner_radius: 0,
            },
        )
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_add_text_input(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    initial: *const u8,
) -> i32 {
    let initial = match read_c_string(initial) {
        Ok(value) => value,
        Err(error) => return -error,
    };
    let caret = initial.chars().count();
    with_app(|app| {
        add_control(
            app,
            id,
            Control {
                x,
                y,
                width,
                height,
                label: String::new(),
                value: initial,
                composition: String::new(),
                composition_cursor: None,
                visible: true,
                enabled: true,
                text_input: true,
                caret,
                background: [48, 52, 60, 255],
                corner_radius: 0,
            },
        )
    })
    .map_or_else(|error| -error, |_| 0)
}

fn add_control(app: &mut App, id: i32, control: Control) -> Result<(), i32> {
    if id <= 0
        || !valid_rect(control.x, control.y, control.width, control.height)
        || app.controls.iter().any(|(existing, _)| *existing == id)
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    app.controls.push((id, control));
    Ok(())
}

#[no_mangle]
pub extern "C" fn noctivue_gui_set_control_visible(id: i32, visible: i32) -> i32 {
    set_control_property(id, |control| control.visible = visible != 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_set_control_enabled(id: i32, enabled: i32) -> i32 {
    set_control_property(id, |control| control.enabled = enabled != 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_set_control_appearance(
    id: i32,
    radius: i64,
    red: i64,
    green: i64,
    blue: i64,
    alpha: i64,
) -> i32 {
    let Some(background) = valid_rgba(red, green, blue, alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    with_app(|app| {
        let (_, control) = app
            .controls
            .iter_mut()
            .find(|(control_id, _)| *control_id == id)
            .ok_or(ERROR_NOT_FOUND)?;
        if control.text_input || radius < 0 || radius > control.width.min(control.height) / 2 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        #[cfg(not(feature = "skia"))]
        if radius > 0 {
            return Err(ERROR_NOT_SUPPORTED);
        }
        control.background = background;
        control.corner_radius = radius;
        request_redraw(app);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

fn set_control_property(id: i32, update: impl FnOnce(&mut Control)) -> i32 {
    with_app(|app| {
        let (_, control) = app
            .controls
            .iter_mut()
            .find(|(control_id, _)| *control_id == id)
            .ok_or(ERROR_NOT_FOUND)?;
        update(control);
        let should_blur = app.focused_control == Some(id) && (!control.visible || !control.enabled);
        if should_blur {
            set_focused_control(app, None);
        }
        request_redraw(app);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_focus_control(id: i32) -> i32 {
    with_app(|app| {
        let (_, control) = app
            .controls
            .iter()
            .find(|(control_id, _)| *control_id == id)
            .ok_or(ERROR_NOT_FOUND)?;
        if !control.enabled || !control.visible || !control.text_input {
            return Err(ERROR_INVALID_PARAMETER);
        }
        set_focused_control(app, Some(id));
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_set_control_bounds(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
) -> i32 {
    if !valid_rect(x, y, width, height) {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        let (_, control) = app
            .controls
            .iter_mut()
            .find(|(control_id, _)| *control_id == id)
            .ok_or(ERROR_NOT_FOUND)?;
        control.x = x;
        control.y = y;
        control.width = width;
        control.height = height;
        if app.focused_control == Some(id) {
            update_ime_cursor_area(app);
        }
        request_redraw(app);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_text_input_value(id: i32) -> *mut u8 {
    let value = with_app(|app| {
        app.controls
            .iter()
            .find(|(control_id, control)| *control_id == id && control.text_input)
            .map(|(_, control)| control.value.clone())
            .ok_or(ERROR_NOT_FOUND)
    });
    match value {
        Ok(value) => {
            TEXT_INPUT_ERROR.store(0, Ordering::Relaxed);
            crate::make_noct_string(&value)
        }
        Err(error) => {
            TEXT_INPUT_ERROR.store(error, Ordering::Relaxed);
            crate::make_noct_string("")
        }
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_text_input_error() -> i32 {
    TEXT_INPUT_ERROR.swap(0, Ordering::Relaxed)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_font_create(
    family: *const u8,
    size: i64,
    weight: i64,
    italic: i32,
) -> i32 {
    let family = match read_c_string(family) {
        Ok(family) => family,
        Err(error) => return -error,
    };
    with_app(|app| {
        let font = load_font_from_database(
            &app.font_database,
            Some(&family),
            size,
            weight,
            italic,
            true,
        )?;
        let id = app.next_font_id;
        app.next_font_id = app.next_font_id.checked_add(1).ok_or(ERROR_INVALID_STATE)?;
        app.fonts.insert(id, font);
        Ok(id)
    })
    .unwrap_or_else(|error| -error)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_font_create_bundled(
    family: *const u8,
    path: *const u8,
    size: i64,
    weight: i64,
    italic: i32,
) -> i32 {
    let family = match read_c_string(family) {
        Ok(family) => family,
        Err(error) => return -error,
    };
    let path = match read_c_string(path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    with_app(|app| {
        let path = resolve_bundled_asset(&path)?;
        let font = load_bundled_font(&family, &path, size, weight, italic)?;
        let id = app.next_font_id;
        app.next_font_id = app.next_font_id.checked_add(1).ok_or(ERROR_INVALID_STATE)?;
        app.fonts.insert(id, font);
        Ok(id)
    })
    .unwrap_or_else(|error| -error)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_font_release(id: i32) -> i32 {
    with_app(|app| {
        if id == app.default_font || !app.fonts.contains_key(&id) {
            return Err(ERROR_NOT_FOUND);
        }
        #[cfg(feature = "skia")]
        app.skia_renderer.unregister_font(id);
        app.fonts.remove(&id);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_image_load(path: *const u8) -> i32 {
    let path = match read_c_string(path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    with_app(|app| {
        let path = resolve_bundled_asset(&path)?;
        let image = image::open(path)
            .map_err(|_| ERROR_INVALID_PARAMETER)?
            .into_rgba8();
        let id = app.next_image_id;
        app.next_image_id = app
            .next_image_id
            .checked_add(1)
            .ok_or(ERROR_INVALID_STATE)?;
        app.images.insert(id, image);
        Ok(id)
    })
    .unwrap_or_else(|error| -error)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_image_release(id: i32) -> i32 {
    with_app(|app| {
        if !app.images.contains_key(&id) {
            return Err(ERROR_NOT_FOUND);
        }
        #[cfg(feature = "skia")]
        app.skia_renderer.unregister_image(id);
        app.images.remove(&id);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_draw_image(id: i32, x: i64, y: i64, width: i64, height: i64) -> i32 {
    if !valid_rect(x, y, width, height) {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        if !app.images.contains_key(&id) {
            return Err(ERROR_NOT_FOUND);
        }
        app.commands
            .push(DrawCommand::Image(x, y, width, height, id));
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_begin_frame(red: i64, green: i64, blue: i64) -> i32 {
    if [red, green, blue]
        .iter()
        .any(|value| !(0..=255).contains(value))
    {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        app.background = Color(red as u8, green as u8, blue as u8);
        app.commands.clear();
        app.clip_depth = 0;
        app.redraw_region = None;
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_push_clip(x: i64, y: i64, width: i64, height: i64) -> i32 {
    if !valid_rect(x, y, width, height) {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        app.clip_depth += 1;
        app.commands
            .push(DrawCommand::PushClip(x, y, width, height));
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_pop_clip() -> i32 {
    with_app(|app| {
        if app.clip_depth == 0 {
            return Err(ERROR_INVALID_STATE);
        }
        app.clip_depth -= 1;
        app.commands.push(DrawCommand::PopClip);
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_fill_rect(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    red: i64,
    green: i64,
    blue: i64,
) -> i32 {
    if !valid_rect(x, y, width, height)
        || [red, green, blue]
            .iter()
            .any(|value| !(0..=255).contains(value))
    {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        app.commands.push(DrawCommand::FillRect(
            x,
            y,
            width,
            height,
            Color(red as u8, green as u8, blue as u8),
        ));
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

fn valid_rgba(red: i64, green: i64, blue: i64, alpha: i64) -> Option<[u8; 4]> {
    [red, green, blue, alpha]
        .iter()
        .all(|value| (0..=255).contains(value))
        .then_some([red as u8, green as u8, blue as u8, alpha as u8])
}

fn push_skia_command(command: DrawCommand) -> i32 {
    #[cfg(feature = "skia")]
    {
        return with_app(|app| {
            app.commands.push(command);
            Ok(())
        })
        .map_or_else(|error| -error, |_| 0);
    }
    #[cfg(not(feature = "skia"))]
    {
        let _ = command;
        -ERROR_NOT_SUPPORTED
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_round_rect(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    radius: i64,
    red: i64,
    green: i64,
    blue: i64,
    alpha: i64,
) -> i32 {
    let Some(color) = valid_rgba(red, green, blue, alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    if !valid_rect(x, y, width, height) || radius < 0 || radius > width.min(height) / 2 {
        return -ERROR_INVALID_PARAMETER;
    }
    push_skia_command(DrawCommand::RoundRect(x, y, width, height, radius, color))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_stroke_rect(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    radius: i64,
    stroke: i64,
    red: i64,
    green: i64,
    blue: i64,
    alpha: i64,
) -> i32 {
    let Some(color) = valid_rgba(red, green, blue, alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    if !valid_rect(x, y, width, height)
        || radius < 0
        || radius > width.min(height) / 2
        || stroke <= 0
        || stroke > width.min(height)
    {
        return -ERROR_INVALID_PARAMETER;
    }
    push_skia_command(DrawCommand::Stroke(
        x, y, width, height, radius, stroke, color,
    ))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_linear_gradient(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    from_red: i64,
    from_green: i64,
    from_blue: i64,
    from_alpha: i64,
    to_red: i64,
    to_green: i64,
    to_blue: i64,
    to_alpha: i64,
    vertical: i32,
    radius: i64,
) -> i32 {
    let Some(from) = valid_rgba(from_red, from_green, from_blue, from_alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    let Some(to) = valid_rgba(to_red, to_green, to_blue, to_alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    if !valid_rect(x, y, width, height)
        || !(0..=1).contains(&vertical)
        || radius < 0
        || radius > width.min(height) / 2
    {
        return -ERROR_INVALID_PARAMETER;
    }
    push_skia_command(DrawCommand::Gradient(
        x,
        y,
        width,
        height,
        from,
        to,
        vertical != 0,
        radius,
    ))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_drop_shadow(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    radius: i64,
    blur: i64,
    dx: i64,
    dy: i64,
    red: i64,
    green: i64,
    blue: i64,
    alpha: i64,
) -> i32 {
    let Some(color) = valid_rgba(red, green, blue, alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    if !valid_rect(x, y, width, height)
        || radius < 0
        || radius > width.min(height) / 2
        || !(0..=256).contains(&blur)
        || !(-1_000_000..=1_000_000).contains(&dx)
        || !(-1_000_000..=1_000_000).contains(&dy)
    {
        return -ERROR_INVALID_PARAMETER;
    }
    push_skia_command(DrawCommand::Shadow(
        x, y, width, height, radius, blur, dx, dy, color,
    ))
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_draw_svg_path(
    x: i64,
    y: i64,
    path: *const u8,
    red: i64,
    green: i64,
    blue: i64,
    alpha: i64,
    stroke: i64,
) -> i32 {
    let Some(color) = valid_rgba(red, green, blue, alpha) else {
        return -ERROR_INVALID_PARAMETER;
    };
    if !(0..=1_000).contains(&stroke) {
        return -ERROR_INVALID_PARAMETER;
    }
    if !(-1_000_000..=1_000_000).contains(&x) || !(-1_000_000..=1_000_000).contains(&y) {
        return -ERROR_INVALID_PARAMETER;
    }
    let path = match read_c_string(path) {
        Ok(path) if !path.is_empty() && path.len() <= 1_000_000 => path,
        Ok(_) => return -ERROR_INVALID_PARAMETER,
        Err(error) => return -error,
    };
    push_skia_command(DrawCommand::Path(x, y, path, color, stroke))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_backdrop_blur(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    radius: i64,
    sigma: i64,
) -> i32 {
    if !valid_rect(x, y, width, height)
        || radius < 0
        || radius > width.min(height) / 2
        || !(0..=64).contains(&sigma)
    {
        return -ERROR_INVALID_PARAMETER;
    }
    push_skia_command(DrawCommand::BackdropBlur(
        x, y, width, height, radius, sigma,
    ))
}

unsafe fn add_text(
    x: i64,
    y: i64,
    text: *const u8,
    red: i64,
    green: i64,
    blue: i64,
    font_id: Option<i32>,
) -> i32 {
    let text = match read_c_string(text) {
        Ok(text) => text,
        Err(error) => return -error,
    };
    if [red, green, blue]
        .iter()
        .any(|value| !(0..=255).contains(value))
    {
        return -ERROR_INVALID_PARAMETER;
    }
    with_app(|app| {
        if let Some(id) = font_id {
            if !app.fonts.contains_key(&id) {
                return Err(ERROR_NOT_FOUND);
            }
        }
        app.commands.push(DrawCommand::Text(
            x,
            y,
            text,
            Color(red as u8, green as u8, blue as u8),
            font_id,
        ));
        Ok(())
    })
    .map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_draw_text(
    x: i64,
    y: i64,
    text: *const u8,
    red: i64,
    green: i64,
    blue: i64,
) -> i32 {
    add_text(x, y, text, red, green, blue, None)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_draw_text_with_font(
    x: i64,
    y: i64,
    text: *const u8,
    red: i64,
    green: i64,
    blue: i64,
    font_id: i32,
) -> i32 {
    add_text(x, y, text, red, green, blue, Some(font_id))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_present() -> i32 {
    present(None)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_present_region(x: i64, y: i64, width: i64, height: i64) -> i32 {
    if !valid_rect(x, y, width, height) {
        return -ERROR_INVALID_PARAMETER;
    }
    present(Some((x, y, width, height)))
}

fn present(region: Option<(i64, i64, i64, i64)>) -> i32 {
    let result = WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => return -ERROR_INVALID_STATE,
        };
        let Some(state) = window.as_mut() else {
            return -ERROR_INVALID_STATE;
        };
        let selected_id = state.host.selected_id;
        {
            let Some(app) = state.host.apps.get_mut(&selected_id) else {
                return -ERROR_INVALID_STATE;
            };
            if app.clip_depth != 0 {
                return -ERROR_INVALID_STATE;
            }
            app.redraw_region = region;
            request_redraw(app);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while state
            .host
            .apps
            .get(&selected_id)
            .is_some_and(|app| app.redraw_pending && app.open)
        {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            pump(state, Some(remaining.min(Duration::from_millis(100))));
        }
        let Some(app) = state.host.apps.get_mut(&selected_id) else {
            return -ERROR_INVALID_STATE;
        };
        if app.redraw_pending {
            return -if app.open {
                ERROR_TIMEOUT
            } else {
                ERROR_INVALID_STATE
            };
        }
        #[cfg(target_os = "android")]
        if let Err(error) = update_android_accessibility_snapshot(app) {
            log_android_error(&format!("Accessibility snapshot update failed ({error})"));
            return -error;
        }
        app.event_error.take().map_or(0, |error| -error)
    });
    #[cfg(target_os = "android")]
    if result != 0 {
        log_android_error(&format!(
            "Noctivue GPU frame presentation failed ({result})"
        ));
    }
    result
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_poll_event() -> i64 {
    WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => {
                EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
                return 0;
            }
        };
        let Some(state) = window.as_mut() else {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return 0;
        };
        let Some(app) = state.host.apps.get_mut(&state.host.selected_id) else {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return 0;
        };
        let Some(event) = app.events.pop_front() else {
            app.last_event = None;
            return 0;
        };
        let kind = event.kind();
        app.last_event = Some(event);
        kind as i64
    })
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_wait_message() -> i32 {
    WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => return -ERROR_INVALID_STATE,
        };
        let Some(state) = window.as_mut() else {
            return -ERROR_INVALID_STATE;
        };
        let selected_id = state.host.selected_id;
        if state
            .host
            .apps
            .get(&selected_id)
            .is_some_and(|app| app.events.is_empty() && app.open)
        {
            pump(state, None);
        }
        state
            .host
            .apps
            .get_mut(&selected_id)
            .and_then(|app| app.event_error.take())
            .map_or(0, |error| -error)
    })
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_wait_message_timeout(timeout_ms: i64) -> i32 {
    if !(0..=1000).contains(&timeout_ms) {
        return -ERROR_INVALID_PARAMETER;
    }
    WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => return -ERROR_INVALID_STATE,
        };
        let Some(state) = window.as_mut() else {
            return -ERROR_INVALID_STATE;
        };
        let selected_id = state.host.selected_id;
        if state
            .host
            .apps
            .get(&selected_id)
            .is_some_and(|app| app.events.is_empty() && app.open)
        {
            pump_until_frame_or_timeout(state, Duration::from_millis(timeout_ms as u64));
        }
        state
            .host
            .apps
            .get_mut(&selected_id)
            .and_then(|app| app.event_error.take())
            .map_or(0, |error| -error)
    })
}

#[no_mangle]
pub extern "C" fn noctivue_gui_monotonic_time_ms() -> i64 {
    GUI_EPOCH.get_or_init(Instant::now).elapsed().as_millis() as i64
}

#[no_mangle]
pub extern "C" fn noctivue_gui_event_value(index: i64) -> i64 {
    if !(0..=2).contains(&index) {
        EVENT_QUERY_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
        return 0;
    }
    WINDOW.with(|window| {
        let window = match window.try_borrow() {
            Ok(window) => window,
            Err(_) => {
                EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
                return 0;
            }
        };
        let Some(event) = window
            .as_ref()
            .and_then(|state| state.host.apps.get(&state.host.selected_id))
            .and_then(|app| app.last_event.as_ref())
        else {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return 0;
        };
        event.values()[index as usize] as i64
    })
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_event_text() -> *mut u8 {
    WINDOW.with(|window| {
        let window = match window.try_borrow() {
            Ok(window) => window,
            Err(_) => {
                EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
                return crate::make_noct_string("");
            }
        };
        let Some(event) = window
            .as_ref()
            .and_then(|state| state.host.apps.get(&state.host.selected_id))
            .and_then(|app| app.last_event.as_ref())
        else {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return crate::make_noct_string("");
        };
        crate::make_noct_string(&event.text())
    })
}

#[no_mangle]
pub extern "C" fn noctivue_gui_event_error() -> i32 {
    EVENT_QUERY_ERROR
        .swap(0, Ordering::Relaxed)
        .max(EVENT_DISPATCH_ERROR.swap(0, Ordering::Relaxed))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_close() -> i32 {
    WINDOW.with(|window| match window.try_borrow_mut() {
        Ok(mut window) => {
            if let Some(state) = window.as_mut() {
                for app in state.host.apps.values_mut() {
                    close_app(app);
                }
                state.host.apps.clear();
                state.host.window_handles.clear();
                state.host.pending_window = None;
                state.host.selected_id = 0;
            }
            #[cfg(target_os = "android")]
            clear_android_accessibility_snapshot();
            0
        }
        Err(_) => -ERROR_INVALID_STATE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessibility_action_events_keep_the_shared_native_payload_format() {
        let value_changed = NativeEvent::ControlValueChanged(7, "hello".to_string());
        assert_eq!(value_changed.kind(), EVENT_CONTROL_VALUE_CHANGED);
        assert_eq!(value_changed.values(), [7, 0, 0]);
        assert_eq!(value_changed.text(), "hello");

        let focused = NativeEvent::ControlFocused(9);
        assert_eq!(focused.kind(), EVENT_CONTROL_FOCUSED);
        assert_eq!(focused.values(), [9, 0, 0]);
        assert_eq!(focused.text(), "");
    }

    #[test]
    fn skia_ffi_rejects_invalid_draw_parameters_before_queueing() {
        assert_eq!(
            noctivue_gui_round_rect(0, 0, 20, 10, 6, 255, 0, 0, 255),
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_stroke_rect(0, 0, 20, 10, 2, 0, 0, 0, 0, 255),
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_linear_gradient(0, 0, 20, 10, 0, 0, 0, 255, 255, 255, 255, 255, 2, 0),
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_drop_shadow(0, 0, 20, 10, 2, 10, 0, 0, 0, 0, 0, 256),
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            unsafe { noctivue_gui_draw_svg_path(0, 0, std::ptr::null(), 0, 0, 0, 255, 0) },
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_backdrop_blur(0, 0, 20, 10, 2, 65),
            -ERROR_INVALID_PARAMETER
        );
    }

    #[test]
    fn validates_rectangles_without_overflow() {
        assert!(valid_rect(0, 0, 1, 1));
        assert!(!valid_rect(0, 0, 0, 1));
        assert!(!valid_rect(i64::MAX, 0, 2, 1));
        assert!(!valid_rect(0, 0, 1_000_001, 1));
    }

    #[test]
    fn rectangle_intersection_rejects_disjoint_and_overflowing_bounds() {
        assert_eq!(
            intersect_rect((0, 0, 4, 4), (2, 1, 4, 4)),
            Some((2, 1, 2, 3))
        );
        assert_eq!(intersect_rect((0, 0, 2, 2), (3, 0, 2, 2)), None);
        assert_eq!(intersect_rect((i64::MAX, 0, 1, 1), (0, 0, 1, 1)), None);
    }

    #[test]
    fn dpi_conversions_keep_logical_size_stable() {
        for (scale, dpi) in [(1.0, 96), (1.25, 120), (1.5, 144), (2.0, 192)] {
            assert_eq!(dpi_from_scale(scale), dpi);
            let physical = physical_size_from_logical(800, 600, scale);
            assert_eq!(logical_size_from_physical(physical, scale), (800, 600));
        }
    }

    #[test]
    fn text_editing_tracks_unicode_character_indices() {
        assert_eq!(character_index_at_byte("Aé🙂", 2), 1);
        assert_eq!(character_index_at_byte("Aé🙂", 3), 2);
        let mut control = Control {
            x: 0,
            y: 0,
            width: 100,
            height: 24,
            label: String::new(),
            value: "A🙂".to_string(),
            composition: "é".to_string(),
            composition_cursor: Some((0, 2)),
            visible: true,
            enabled: true,
            text_input: true,
            caret: 1,
            background: [48, 52, 60, 255],
            corner_radius: 0,
        };
        assert_eq!(displayed_text(&control), "Aé🙂");
        control.composition.clear();
        assert!(insert_text_control(&mut control, "é"));
        assert_eq!(control.value, "Aé🙂");
        assert_eq!(control.caret, 2);

        assert_eq!(edit_text_control(&mut control, 0x08), (true, true));
        assert_eq!(control.value, "A🙂");
        assert_eq!(control.caret, 1);
        assert_eq!(edit_text_control(&mut control, 0x2e), (true, false));
        assert_eq!(control.value, "A");
        assert_eq!(control.caret, 1);
    }

    #[test]
    fn bundled_font_weight_and_italic_styles_change_rasterization() {
        let inter = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("assets")
            .join("gui")
            .join("fonts")
            .join("built-in")
            .join("inter");
        let regular =
            load_bundled_font("Inter", &inter.join("Inter[opsz,wght].ttf"), 16, 400, 0).unwrap();
        let bold =
            load_bundled_font("Inter", &inter.join("Inter[opsz,wght].ttf"), 16, 700, 0).unwrap();
        let italic = load_bundled_font(
            "Inter",
            &inter.join("Inter-Italic[opsz,wght].ttf"),
            16,
            400,
            1,
        )
        .unwrap();
        let render = |font: &FontResource| {
            let mut pixels = vec![0; 320 * 40];
            draw_text_pixels(
                &mut pixels,
                320,
                40,
                1.0,
                4,
                30,
                "Noctivue",
                Color(255, 255, 255),
                font,
                (0, 0, 320, 40),
                Default::default(),
            );
            pixels
        };
        assert_ne!(render(&regular), render(&bold));
        assert_ne!(render(&regular), render(&italic));
    }

    #[test]
    fn fills_and_images_are_clipped_to_the_requested_region() {
        let mut pixels = vec![0; 16];
        fill_rect(
            &mut pixels,
            4,
            4,
            1.0,
            (0, 0, 4, 4),
            (2, 2, 2, 2),
            Color(255, 0, 0),
            Default::default(),
        );
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(
                    pixels[y * 4 + x] != 0,
                    x >= 2 && y >= 2,
                    "unexpected fill at ({x}, {y})"
                );
            }
        }

        pixels.fill(0);
        fill_rect(
            &mut pixels,
            4,
            4,
            1.0,
            (0, 0, 1, 1),
            (2, 2, 1, 1),
            Color(255, 0, 0),
            Default::default(),
        );
        assert!(pixels.iter().all(|pixel| *pixel == 0));

        pixels.fill(0);
        let image = RgbaImage::from_pixel(4, 4, Rgba([0, 255, 0, 255]));
        draw_image(
            &mut pixels,
            4,
            4,
            1.0,
            (0, 0, 4, 4),
            (2, 2, 2, 2),
            &image,
            Default::default(),
        );
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(
                    pixels[y * 4 + x] != 0,
                    x >= 2 && y >= 2,
                    "unexpected image pixel at ({x}, {y})"
                );
            }
        }

        pixels.fill(0);
        draw_image(
            &mut pixels,
            4,
            4,
            1.0,
            (0, 0, 1, 1),
            (2, 2, 1, 1),
            &image,
            Default::default(),
        );
        assert!(pixels.iter().all(|pixel| *pixel == 0));
    }

    #[test]
    fn fractional_render_offsets_blend_edges_without_changing_layout_sizes() {
        let mut pixels = vec![0; 3];
        fill_rect(
            &mut pixels,
            3,
            1,
            1.0,
            (0, 0, 1, 1),
            (0, 0, 3, 1),
            Color(255, 0, 0),
            crate::gui_render_offset::RenderOffset { x: 0.5, y: 0.0 },
        );

        assert_eq!(pixels, [0x800000, 0x800000, 0]);
    }

    #[test]
    fn event_payloads_use_the_shared_gui_abi() {
        let event = NativeEvent::PointerDown(17, 29, 1);
        assert_eq!(event.kind(), EVENT_POINTER_DOWN);
        assert_eq!(event.values(), [17, 29, 1]);
        let event = NativeEvent::ImeComposition("compose".to_string());
        assert_eq!(event.kind(), EVENT_IME_COMPOSITION);
        assert_eq!(event.text(), "compose");
    }

    #[test]
    fn alpha_blending_preserves_background_and_full_coverage() {
        let mut pixel = 0x0000_0000;
        blend_pixel(&mut pixel, Color(200, 100, 50), 255);
        assert_eq!(pixel, 0x00c8_6432);
        blend_pixel(&mut pixel, Color(0, 0, 0), 0);
        assert_eq!(pixel, 0x00c8_6432);
    }
}

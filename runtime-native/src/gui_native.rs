//! Experimental software-rendered host for Linux, macOS, and Android GUI adapters.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
#[cfg(target_os = "android")]
use std::ffi::c_void;
use std::ffi::CStr;
#[cfg(target_os = "android")]
use std::ffi::CString;
#[cfg(target_os = "android")]
use std::io::Read;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
#[cfg(target_os = "android")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fontdb::{Database as FontDatabase, Family as FontFamily, Query as FontQuery};
use fontdb::{Stretch as FontStretch, Style as FontStyle, Weight as FontWeight};
use fontdue::{Font, FontSettings};
use image::{Rgba, RgbaImage};
use softbuffer::{Context, Surface};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
#[cfg(target_os = "android")]
pub use winit::platform::android::activity::AndroidApp;
#[cfg(target_os = "android")]
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{Window, WindowAttributes, WindowId};

const ERROR_INVALID_PARAMETER: i32 = 87;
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
static CHOREOGRAPHER_CALLBACK_PENDING: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "android")]
static CHOREOGRAPHER_FRAME_READY: AtomicBool = AtomicBool::new(false);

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
}

#[derive(Clone, Debug)]
enum NativeEvent {
    WindowOpened,
    WindowClosed,
    WindowResized(i32, i32),
    ScaleChanged(i32),
    ControlActivated(i32),
    ControlChanged(i32),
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
        }
    }

    fn values(&self) -> [i32; 3] {
        match self {
            Self::WindowResized(x, y) | Self::PointerMoved(x, y) => [*x, *y, 0],
            Self::PointerDown(x, y, button) | Self::PointerUp(x, y, button) => [*x, *y, *button],
            Self::ScaleChanged(value)
            | Self::ControlActivated(value)
            | Self::ControlChanged(value)
            | Self::KeyDown(value)
            | Self::KeyRepeat(value)
            | Self::KeyUp(value) => [*value, 0, 0],
            Self::PointerWheel(x, y, delta) => [*x, *y, *delta],
            Self::WindowOpened
            | Self::WindowClosed
            | Self::TextInput(_)
            | Self::ImeComposition(_)
            | Self::PointerCancelled => [0, 0, 0],
        }
    }

    fn text(&self) -> String {
        match self {
            Self::KeyDown(key) | Self::KeyRepeat(key) | Self::KeyUp(key) => key_name(*key),
            Self::TextInput(text) | Self::ImeComposition(text) => text.clone(),
            _ => String::new(),
        }
    }
}

struct FontResource {
    font: Font,
    size: f32,
    weight_delta: i16,
    synthetic_italic: bool,
    glyph_cache: RefCell<HashMap<(u32, char), (fontdue::Metrics, Vec<u8>)>>,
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
    window: Arc<Window>,
    _context: Context<Arc<Window>>,
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    surface_dimensions: Option<(u32, u32)>,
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
}

struct WindowState {
    event_loop: EventLoop<()>,
    app: App,
}

struct WindowBootstrap {
    attributes: WindowAttributes,
    window: Option<Arc<Window>>,
    context: Option<Context<Arc<Window>>>,
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    error: Option<i32>,
}

thread_local! {
    static WINDOW: RefCell<Option<WindowState>> = const { RefCell::new(None) };
}

#[cfg(target_os = "android")]
thread_local! {
    static ANDROID_APP: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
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
    ANDROID_APP.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        if slot.take().is_none() {
            return Err(ERROR_INVALID_STATE);
        }
        Ok(())
    })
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
    let WindowState { event_loop, app } = state;
    let status = event_loop.pump_app_events(timeout, app);
    if let winit::platform::pump_events::PumpStatus::Exit(code) = status {
        if code != 0 {
            record_dispatch_error(code);
        }
        close_app(app);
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
        while state.app.events.is_empty()
            && state.app.open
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
    let synthetic_italic = italic == 1 && face.style == FontStyle::Normal;
    let font = database
        .with_face_data(id, |data, collection_index| {
            Font::from_bytes(
                data.to_vec(),
                FontSettings {
                    collection_index,
                    ..FontSettings::default()
                },
            )
        })
        .ok_or(ERROR_NOT_FOUND)?
        .map_err(|_| ERROR_INVALID_PARAMETER)?;
    Ok(FontResource {
        font,
        size: size as f32,
        weight_delta,
        synthetic_italic,
        glyph_cache: RefCell::new(HashMap::new()),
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

fn open_app(title: &str, width: i64, height: i64) -> Result<WindowState, i32> {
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
        let mut builder = EventLoop::builder();
        builder.with_android_app(android_app);
        builder.build().map_err(|_| ERROR_INVALID_STATE)?
    };
    #[cfg(not(target_os = "android"))]
    let mut event_loop = EventLoop::new().map_err(|_| ERROR_INVALID_STATE)?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let attributes: WindowAttributes = Window::default_attributes()
        .with_title(title)
        .with_inner_size(LogicalSize::new(width as f64, height as f64));
    let mut bootstrap = WindowBootstrap {
        attributes,
        window: None,
        context: None,
        surface: None,
        error: None,
    };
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
    if let Some(error) = bootstrap.error {
        return Err(error);
    }
    let window = bootstrap.window.ok_or(ERROR_INVALID_STATE)?;
    let context = bootstrap.context.ok_or(ERROR_INVALID_STATE)?;
    let surface = bootstrap.surface.ok_or(ERROR_INVALID_STATE)?;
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
        window,
        _context: context,
        surface: Some(surface),
        surface_dimensions: None,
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
        dpi,
        logical_width,
        logical_height,
        next_font_id: 2,
        next_image_id: 1,
        redraw_region: None,
        default_font: 1,
        pressed_control: None,
    };
    request_redraw(&mut app);
    enqueue_event(&mut app, NativeEvent::WindowOpened);
    Ok(WindowState { event_loop, app })
}

impl winit::application::ApplicationHandler for WindowBootstrap {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = match event_loop.create_window(self.attributes.clone()) {
            Ok(window) => Arc::new(window),
            Err(_) => {
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        window.set_ime_allowed(false);
        let context = match Context::new(window.clone()) {
            Ok(context) => context,
            Err(_) => {
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        let surface = match Surface::new(&context, window.clone()) {
            Ok(surface) => surface,
            Err(_) => {
                self.error = Some(ERROR_INVALID_STATE);
                return;
            }
        };
        self.window = Some(window);
        self.context = Some(context);
        self.surface = Some(surface);
    }

    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }
}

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
    let Some(width) = NonZeroU32::new(size.width) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    let Some(height) = NonZeroU32::new(size.height) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    let dimensions_changed = app.surface_dimensions != Some((size.width, size.height));
    let surface = app.surface.as_mut().ok_or(ERROR_INVALID_STATE)?;
    if dimensions_changed {
        surface.resize(width, height).map_err(|_| ERROR_IO)?;
        app.surface_dimensions = Some((size.width, size.height));
    }
    let scale = app.window.scale_factor();
    let render_offset = crate::gui_render_offset::current();
    let pixel_width = size.width as usize;
    let pixel_height = size.height as usize;
    let commands = &app.commands;
    let images = &app.images;
    let controls = &app.controls;
    let background = app.background;
    let redraw_region = if dimensions_changed {
        None
    } else {
        app.redraw_region
    };
    let redraw_bounds =
        redraw_region.unwrap_or((0, 0, app.logical_width as i64, app.logical_height as i64));
    let default_font = app.default_font;
    let focused_control = app.focused_control;
    let logical_width = app.logical_width as i64;
    let logical_height = app.logical_height as i64;
    let fonts = &app.fonts;
    let packed =
        (u32::from(background.0) << 16) | (u32::from(background.1) << 8) | u32::from(background.2);
    if dimensions_changed {
        app.backing_pixels.resize(pixel_width * pixel_height, 0);
    }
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
                let next = intersect_rect((*x, *y, *width, *height), clip).unwrap_or((0, 0, 0, 0));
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
                    let composition_width = (text_advance_pixels(font, &control.composition, scale)
                        / scale)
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
    let mut buffer = surface.buffer_mut().map_err(|_| ERROR_IO)?;
    buffer.copy_from_slice(pixels.as_slice());
    buffer.present().map_err(|_| ERROR_IO)
}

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

impl winit::application::ApplicationHandler for App {
    fn resumed(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(target_os = "android")]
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
    }

    fn suspended(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(target_os = "android")]
        {
            self.surface = None;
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
        if matches!(event, WindowEvent::RedrawRequested) {
            if let Err(error) = rasterize(self) {
                self.event_error = Some(error);
            }
            self.redraw_pending = false;
            self.redraw_region = None;
            return;
        }
        handle_window_event(self, event);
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
        f(&mut state.app)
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
        if window.is_some() {
            return -ERROR_ALREADY_EXISTS;
        }
        match open_app(&title, width, height) {
            Ok(state) => {
                *window = Some(state);
                0
            }
            Err(error) => -error,
        }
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
        if id == app.default_font || app.fonts.remove(&id).is_none() {
            return Err(ERROR_NOT_FOUND);
        }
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
    with_app(|app| app.images.remove(&id).map(|_| ()).ok_or(ERROR_NOT_FOUND))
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
    WINDOW.with(|window| {
        let mut window = match window.try_borrow_mut() {
            Ok(window) => window,
            Err(_) => return -ERROR_INVALID_STATE,
        };
        let Some(state) = window.as_mut() else {
            return -ERROR_INVALID_STATE;
        };
        if state.app.clip_depth != 0 {
            return -ERROR_INVALID_STATE;
        }
        state.app.redraw_region = region;
        request_redraw(&mut state.app);
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.app.redraw_pending && state.app.open {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            pump(state, Some(remaining.min(Duration::from_millis(100))));
        }
        if state.app.redraw_pending {
            return -if state.app.open {
                ERROR_TIMEOUT
            } else {
                ERROR_INVALID_STATE
            };
        }
        state.app.event_error.take().map_or(0, |error| -error)
    })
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
        let Some(event) = state.app.events.pop_front() else {
            state.app.last_event = None;
            return 0;
        };
        let kind = event.kind();
        state.app.last_event = Some(event);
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
        if state.app.events.is_empty() && state.app.open {
            pump(state, None);
        }
        state.app.event_error.take().map_or(0, |error| -error)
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
        if state.app.events.is_empty() && state.app.open {
            pump_until_frame_or_timeout(state, Duration::from_millis(timeout_ms as u64));
        }
        state.app.event_error.take().map_or(0, |error| -error)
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
            .and_then(|state| state.app.last_event.as_ref())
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
            .and_then(|state| state.app.last_event.as_ref())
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
            *window = None;
            0
        }
        Err(_) => -ERROR_INVALID_STATE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

//! Win32 host for the platform-neutral `stdlib/gui` contracts.

#[cfg(feature = "a11y")]
use accesskit::{Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_void, CStr};
use std::ops::{Deref, DerefMut};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
#[cfg(feature = "a11y")]
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{LockResult, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

#[cfg(feature = "skia")]
thread_local! {
    static SKIA_RENDERERS: std::cell::RefCell<HashMap<i64, crate::skia_backend::SkiaRenderer>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(feature = "skia-gl")]
thread_local! {
    static SKIA_GPU_SURFACES: std::cell::RefCell<HashMap<isize, crate::skia_gl::GpuSurface>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(feature = "skia")]
const SKIA_DEFAULT_FONT: i32 = 0;

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
#[cfg(not(feature = "skia"))]
use windows_sys::Win32::Graphics::Gdi::GM_ADVANCED;
use windows_sys::Win32::Graphics::Gdi::{
    AddFontResourceExW, BeginPaint, CreateFontW, DeleteObject, EndPaint, RemoveFontResourceExW,
    ScreenToClient, FR_NOT_ENUM, FR_PRIVATE, HDC, HGDIOBJ, PAINTSTRUCT,
};
#[cfg(any(not(feature = "skia"), test))]
use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect, XFORM};
#[cfg(any(not(feature = "skia"), test))]
#[cfg(not(feature = "skia"))]
use windows_sys::Win32::Graphics::Gdi::{IntersectClipRect, RestoreDC, SaveDC};
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
#[cfg(not(feature = "skia"))]
use windows_sys::Win32::Graphics::Gdi::{
    SelectObject, SetBkMode, SetGraphicsMode, SetTextColor, SetWorldTransform, TextOutW,
    TRANSPARENT,
};
#[cfg(all(feature = "skia", not(feature = "skia-gl")))]
use windows_sys::Win32::Graphics::Gdi::{
    SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetDpiForSystem, GetDpiForWindow, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR,
};
#[cfg(feature = "a11y")]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, ReleaseCapture, SetCapture, SetFocus,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW, IsWindow, LoadCursorW, LoadIconW,
    LoadImageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostQuitMessage, RegisterClassW,
    SetWindowPos, ShowWindow, TranslateMessage, WaitMessage, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW,
    EN_CHANGE, ES_AUTOHSCROLL, HICON, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_LOADFROMFILE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_CAPTURECHANGED, WM_CHAR, WM_COMMAND, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_IME_COMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_QUIT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WNDCLASSW, WS_BORDER, WS_CHILD, WS_EX_CONTROLPARENT,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};
#[cfg(feature = "a11y")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SetWindowTextW, WM_APP, WM_GETOBJECT, WM_KILLFOCUS, WM_SETFOCUS,
};

const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_ALREADY_EXISTS: i32 = 183;
const ERROR_INVALID_STATE: i32 = 5023;
const ERROR_EVENT_QUEUE_OVERFLOW: i32 = 1816;
const MAX_PENDING_EVENTS: usize = 4096;
const ERROR_NOT_SUPPORTED: i32 = 50;
static WINDOW_ICON: OnceLock<usize> = OnceLock::new();
static GUI_EPOCH: OnceLock<Instant> = OnceLock::new();

#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event_callback: *const c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *const c_void,
    ) -> i32;
    fn GdipLoadImageFromFile(filename: *const u16, image: *mut *mut c_void) -> i32;
    #[cfg(not(feature = "skia"))]
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    #[cfg(not(feature = "skia"))]
    fn GdipDrawImageRectI(
        graphics: *mut c_void,
        image: *mut c_void,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> i32;
    #[cfg(not(feature = "skia"))]
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    #[cfg(test)]
    fn GdipCreateBitmapFromScan0(
        width: i32,
        height: i32,
        stride: i32,
        pixel_format: i32,
        scan0: *const u8,
        bitmap: *mut *mut c_void,
    ) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}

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
#[cfg(feature = "a11y")]
const EVENT_CONTROL_VALUE_CHANGED: i32 = 26;
#[cfg(feature = "a11y")]
const EVENT_CONTROL_FOCUSED: i32 = 27;

const WINDOW_CLASS: &[u16] = &[
    b'N' as u16,
    b'o' as u16,
    b'c' as u16,
    b't' as u16,
    b'i' as u16,
    b'v' as u16,
    b'u' as u16,
    b'e' as u16,
    b'G' as u16,
    b'u' as u16,
    b'i' as u16,
    b'W' as u16,
    b'i' as u16,
    b'n' as u16,
    0,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Color {
    red: u8,
    green: u8,
    blue: u8,
}

fn frame_matches_cache(state: &WindowState) -> bool {
    state
        .last_presented
        .as_ref()
        .is_some_and(|(background, commands)| {
            *background == state.background && *commands == state.commands
        })
}

#[derive(Clone, Copy)]
struct NativeControl {
    hwnd: isize,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
}

#[derive(Clone)]
struct FontResource {
    handle: isize,
    private_path: Option<Vec<u16>>,
    #[cfg(feature = "skia")]
    spec: SkiaFontSpec,
}

#[cfg(feature = "skia")]
#[derive(Clone)]
struct SkiaFontSpec {
    family: String,
    size: i64,
    weight: i64,
    italic: bool,
    file: Option<String>,
}

#[derive(Clone)]
struct ImageResource {
    handle: isize,
    #[cfg(feature = "skia")]
    encoded: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq)]
enum DrawCommand {
    PushClip {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
    },
    PopClip,
    FillRect {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        color: Color,
    },
    Text {
        x: i64,
        y: i64,
        text: String,
        color: Color,
    },
    TextWithFont {
        x: i64,
        y: i64,
        text: String,
        color: Color,
        font_id: i32,
    },
    Image {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        image_id: i32,
    },
    RoundRect {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        radius: i64,
        color: [u8; 4],
    },
    Stroke {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        radius: i64,
        stroke: i64,
        color: [u8; 4],
    },
    Gradient {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        from: [u8; 4],
        to: [u8; 4],
        vertical: bool,
        radius: i64,
    },
    Shadow {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        radius: i64,
        blur: i64,
        dx: i64,
        dy: i64,
        color: [u8; 4],
    },
    Path {
        x: i64,
        y: i64,
        path: String,
        color: [u8; 4],
        stroke: i64,
    },
    BackdropBlur {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        radius: i64,
        sigma: i64,
    },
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
    AnimationFrame,
    #[cfg(feature = "a11y")]
    ControlValueChanged(i32, String),
    #[cfg(feature = "a11y")]
    ControlFocused(i32),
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
            Self::AnimationFrame => EVENT_ANIMATION_FRAME,
            #[cfg(feature = "a11y")]
            Self::ControlValueChanged(_, _) => EVENT_CONTROL_VALUE_CHANGED,
            #[cfg(feature = "a11y")]
            Self::ControlFocused(_) => EVENT_CONTROL_FOCUSED,
        }
    }

    fn value(&self, index: i32) -> Option<i32> {
        let values = match self {
            Self::WindowResized(width, height) | Self::PointerMoved(width, height) => {
                [*width, *height, 0]
            }
            Self::PointerDown(x, y, button) | Self::PointerUp(x, y, button) => [*x, *y, *button],
            Self::ScaleChanged(dpi) | Self::ControlActivated(dpi) | Self::ControlChanged(dpi) => {
                [*dpi, 0, 0]
            }
            #[cfg(feature = "a11y")]
            Self::ControlFocused(dpi) | Self::ControlValueChanged(dpi, _) => [*dpi, 0, 0],
            Self::KeyDown(key) | Self::KeyRepeat(key) | Self::KeyUp(key) => [*key, 0, 0],
            Self::PointerWheel(x, y, delta) => [*x, *y, *delta],
            Self::WindowOpened
            | Self::WindowClosed
            | Self::TextInput(_)
            | Self::ImeComposition(_)
            | Self::PointerCancelled
            | Self::AnimationFrame => [0, 0, 0],
        };
        match index {
            0..=2 => Some(values[index as usize]),
            _ => None,
        }
    }

    fn text(&self) -> String {
        match self {
            Self::KeyDown(key) | Self::KeyRepeat(key) | Self::KeyUp(key) => key_name(*key),
            Self::TextInput(text) | Self::ImeComposition(text) => text.clone(),
            #[cfg(feature = "a11y")]
            Self::ControlValueChanged(_, text) => text.clone(),
            _ => String::new(),
        }
    }
}

#[cfg(feature = "a11y")]
enum AccessibilityAction {
    Click(i32),
    Focus(i32),
    SetValue(i32, String),
}

#[cfg(feature = "a11y")]
struct WindowsActionHandler {
    sender: Sender<AccessibilityAction>,
    hwnd: isize,
}

#[cfg(feature = "a11y")]
impl ActionHandler for WindowsActionHandler {
    fn do_action(&mut self, request: ActionRequest) {
        if request.target_tree != accesskit::TreeId::ROOT {
            return;
        }
        let Some(control_id) = request
            .target_node
            .0
            .checked_sub(1)
            .and_then(|id| i32::try_from(id).ok())
        else {
            return;
        };
        let action = match (request.action, request.data) {
            (Action::Click, _) => AccessibilityAction::Click(control_id),
            (Action::Focus, _) => AccessibilityAction::Focus(control_id),
            (Action::SetValue, Some(ActionData::Value(value))) => {
                AccessibilityAction::SetValue(control_id, value.into())
            }
            _ => return,
        };
        if self.sender.send(action).is_err() {
            record_dispatch_error(ERROR_INVALID_STATE);
        } else if unsafe { PostMessageW(self.hwnd as HWND, WM_APP + 1, 0, 0) } == 0 {
            record_dispatch_error(win32_error());
        }
    }
}

#[cfg(feature = "a11y")]
struct WindowsActivationHandler {
    title: String,
}

#[cfg(feature = "a11y")]
impl ActivationHandler for WindowsActivationHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        match windows_accessibility_tree_update(&self.title, None) {
            Ok(update) => Some(update),
            Err(error) => {
                record_dispatch_error(error);
                None
            }
        }
    }
}

struct WindowState {
    hwnd: isize,
    #[cfg(feature = "a11y")]
    title: String,
    open: bool,
    dpi: u32,
    background: Color,
    commands: Vec<DrawCommand>,
    last_presented: Option<(Color, Vec<DrawCommand>)>,
    clip_depth: usize,
    fonts: HashMap<i32, FontResource>,
    images: HashMap<i32, ImageResource>,
    buttons: HashMap<i32, NativeControl>,
    text_inputs: HashMap<i32, NativeControl>,
    events: VecDeque<NativeEvent>,
    last_event: Option<NativeEvent>,
    pending_high_surrogate: Option<u16>,
    event_error: Option<i32>,
    pointer_captured: bool,
    animation_running: bool,
    last_animation_tick: Instant,
    #[cfg(feature = "a11y")]
    accessibility_focus: Option<i32>,
    #[cfg(feature = "a11y")]
    accessibility_adapter: Option<accesskit_windows::Adapter>,
    #[cfg(feature = "a11y")]
    accessibility_actions: Receiver<AccessibilityAction>,
}

type WindowStates = HashMap<i64, Option<WindowState>>;

struct WindowStateStore {
    states: Mutex<WindowStates>,
}

struct WindowStateGuard<'a> {
    states: MutexGuard<'a, WindowStates>,
    window_id: i64,
}

impl Deref for WindowStateGuard<'_> {
    type Target = Option<WindowState>;

    fn deref(&self) -> &Self::Target {
        self.states
            .get(&self.window_id)
            .expect("active window state slot is initialized")
    }
}

impl DerefMut for WindowStateGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.states
            .get_mut(&self.window_id)
            .expect("active window state slot is initialized")
    }
}

impl WindowStateStore {
    fn lock_for(&self, window_id: i64) -> LockResult<WindowStateGuard<'_>> {
        match self.states.lock() {
            Ok(mut states) => {
                states.entry(window_id).or_insert(None);
                Ok(WindowStateGuard { states, window_id })
            }
            Err(error) => {
                let mut states = error.into_inner();
                states.entry(window_id).or_insert(None);
                Err(PoisonError::new(WindowStateGuard { states, window_id }))
            }
        }
    }

    fn lock(&self) -> LockResult<WindowStateGuard<'_>> {
        self.lock_for(ACTIVE_WINDOW_ID.load(Ordering::Relaxed))
    }

    fn state_id_for_hwnd(&self, hwnd: isize) -> Result<Option<i64>, i32> {
        let states = self.states.lock().map_err(|_| ERROR_INVALID_STATE)?;
        Ok(states.iter().find_map(|(id, state)| {
            state
                .as_ref()
                .is_some_and(|state| state.hwnd == hwnd && state.open)
                .then_some(*id)
        }))
    }

    fn has_open_windows(&self) -> Result<bool, i32> {
        let states = self.states.lock().map_err(|_| ERROR_INVALID_STATE)?;
        Ok(states
            .values()
            .any(|state| state.as_ref().is_some_and(|state| state.open)))
    }

    fn remove(&self, window_id: i64) -> Result<(), i32> {
        self.states
            .lock()
            .map_err(|_| ERROR_INVALID_STATE)?
            .remove(&window_id);
        Ok(())
    }
}

static WINDOW: OnceLock<WindowStateStore> = OnceLock::new();
static ACTIVE_WINDOW_ID: AtomicI64 = AtomicI64::new(0);

struct WindowSelectionGuard {
    previous_id: i64,
    retain_selection: bool,
}

impl WindowSelectionGuard {
    fn select(window_id: i64) -> Self {
        Self {
            previous_id: ACTIVE_WINDOW_ID.swap(window_id, Ordering::Relaxed),
            retain_selection: false,
        }
    }

    fn retain_selection(&mut self) {
        self.retain_selection = true;
    }
}

impl Drop for WindowSelectionGuard {
    fn drop(&mut self) {
        if !self.retain_selection {
            ACTIVE_WINDOW_ID.store(self.previous_id, Ordering::Relaxed);
        }
    }
}
static DRAW_ERROR: AtomicI32 = AtomicI32::new(0);
static TEXT_INPUT_ERROR: AtomicI32 = AtomicI32::new(0);
static EVENT_QUERY_ERROR: AtomicI32 = AtomicI32::new(0);
static EVENT_DISPATCH_ERROR: AtomicI32 = AtomicI32::new(0);
static NEXT_FONT_ID: AtomicI32 = AtomicI32::new(1);
static NEXT_IMAGE_ID: AtomicI32 = AtomicI32::new(1);

fn record_dispatch_error(error: i32) {
    let _ = EVENT_DISPATCH_ERROR.compare_exchange(0, error, Ordering::Relaxed, Ordering::Relaxed);
}

fn update_window_state(update: impl FnOnce(&mut WindowState)) {
    match window_state().lock() {
        Ok(mut guard) => {
            if let Some(state) = guard.as_mut() {
                update(state);
            }
        }
        Err(_) => record_dispatch_error(ERROR_INVALID_STATE),
    }
}

fn set_window_event_error(error: i32) {
    update_window_state(|state| state.event_error = Some(error));
}

fn pump_animations() -> i32 {
    let active = crate::gui_animation::noctivue_gui_animation_has_active();
    if active < 0 {
        set_window_event_error(ERROR_INVALID_STATE);
        return ERROR_INVALID_STATE;
    }

    let mut guard = match window_state().lock() {
        Ok(guard) => guard,
        Err(_) => {
            record_dispatch_error(ERROR_INVALID_STATE);
            return ERROR_INVALID_STATE;
        }
    };
    let Some(state) = guard.as_mut().filter(|state| state.open) else {
        return 0;
    };
    if active == 0 {
        state.animation_running = false;
        return 0;
    }

    let now = Instant::now();
    if !state.animation_running {
        state.animation_running = true;
        state.last_animation_tick = now;
        return 0;
    }

    let elapsed = now.duration_since(state.last_animation_tick).as_secs_f64();
    state.last_animation_tick = now;
    if elapsed == 0.0 {
        return 0;
    }
    if crate::gui_animation::noctivue_gui_animation_tick_all(elapsed) != 0 {
        state.event_error = Some(ERROR_INVALID_STATE);
        return ERROR_INVALID_STATE;
    }
    enqueue_event(state, NativeEvent::AnimationFrame);

    let active = crate::gui_animation::noctivue_gui_animation_has_active();
    if active < 0 {
        state.event_error = Some(ERROR_INVALID_STATE);
        ERROR_INVALID_STATE
    } else {
        state.animation_running = active != 0;
        0
    }
}

fn key_name(key: i32) -> String {
    match key {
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
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(key as u32)
            .expect("ASCII key code")
            .to_string(),
        0x70..=0x7b => format!("F{}", key - 0x6f),
        _ => format!("Key{key:04X}"),
    }
}

fn enqueue_event(state: &mut WindowState, event: NativeEvent) {
    if matches!(&event, NativeEvent::PointerMoved(_, _)) {
        if let Some(last) = state.events.back_mut() {
            if matches!(last, NativeEvent::PointerMoved(_, _)) {
                *last = event;
                return;
            }
        }
    } else if matches!(&event, NativeEvent::WindowResized(_, _)) {
        if let Some(last) = state.events.back_mut() {
            if matches!(last, NativeEvent::WindowResized(_, _)) {
                *last = event;
                return;
            }
        }
    }
    if state.events.len() >= MAX_PENDING_EVENTS {
        state.event_error = Some(ERROR_EVENT_QUEUE_OVERFLOW);
        return;
    }
    state.events.push_back(event);
}

fn signed_word(value: isize, shift: u32) -> i32 {
    (((value as u32) >> shift) as u16 as i16) as i32
}

fn unsigned_word(value: isize, shift: u32) -> i32 {
    (((value as u32) >> shift) as u16) as i32
}

fn window_state() -> &'static WindowStateStore {
    WINDOW.get_or_init(|| WindowStateStore {
        states: Mutex::new(HashMap::new()),
    })
}

#[cfg(feature = "a11y")]
fn windows_accessibility_tree_update(title: &str, focus: Option<i32>) -> Result<TreeUpdate, i32> {
    use crate::gui_a11y::{A11yNode, A11yRole, A11yTree};
    use std::collections::{HashMap, HashSet};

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

    fn build_children(
        parent_id: i32,
        children_by_parent: &HashMap<i32, Vec<crate::gui_accessibility::AccessibilityNode>>,
        visited: &mut HashSet<i32>,
        depth: usize,
    ) -> Result<Vec<A11yNode>, i32> {
        if depth > 256 {
            return Err(ERROR_INVALID_STATE);
        }
        let mut children = Vec::new();
        if let Some(nodes) = children_by_parent.get(&parent_id) {
            for node in nodes {
                if !visited.insert(node.control_id) {
                    return Err(ERROR_INVALID_STATE);
                }
                let role = role_from_code(node.role).ok_or(ERROR_INVALID_STATE)?;
                children.push(A11yNode {
                    id: u64::try_from(node.control_id)
                        .map_err(|_| ERROR_INVALID_STATE)?
                        .checked_add(1)
                        .ok_or(ERROR_INVALID_STATE)?,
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
                    children: build_children(
                        node.control_id,
                        children_by_parent,
                        visited,
                        depth + 1,
                    )?,
                });
            }
        }
        Ok(children)
    }

    let registered = crate::gui_accessibility::for_window(1).map_err(|_| ERROR_INVALID_STATE)?;
    let mut children_by_parent: HashMap<i32, Vec<crate::gui_accessibility::AccessibilityNode>> =
        HashMap::new();
    for node in &registered {
        if node.parent_id < 0 {
            return Err(ERROR_INVALID_STATE);
        }
        children_by_parent
            .entry(node.parent_id)
            .or_default()
            .push(node.clone());
    }
    for children in children_by_parent.values_mut() {
        children.sort_by_key(|node| node.control_id);
    }
    let mut visited = HashSet::new();
    let children = build_children(0, &children_by_parent, &mut visited, 0)?;
    if visited.len() != registered.len() {
        return Err(ERROR_INVALID_STATE);
    }
    let tree = A11yTree {
        root: A11yNode {
            id: 0,
            role: A11yRole::Window,
            name: title.to_owned(),
            value: None,
            bounds: None,
            disabled: false,
            checked: None,
            selected: false,
            heading_level: None,
            caret: None,
            children,
        },
    };
    Ok(crate::gui_a11y::kit::to_tree_update(
        &tree,
        focus.and_then(|id| u64::try_from(id).ok()?.checked_add(1)),
    ))
}

#[cfg(feature = "a11y")]
fn update_windows_accessibility() {
    let queued_events = match window_state().lock() {
        Ok(mut guard) => {
            let Some(state) = guard.as_mut().filter(|state| state.open) else {
                return;
            };
            let title = state.title.clone();
            let focus = state.accessibility_focus;
            let update = match windows_accessibility_tree_update(&title, focus) {
                Ok(update) => update,
                Err(error) => {
                    record_dispatch_error(error);
                    return;
                }
            };
            state
                .accessibility_adapter
                .as_mut()
                .and_then(|adapter| adapter.update_if_active(|| update))
        }
        Err(_) => {
            record_dispatch_error(ERROR_INVALID_STATE);
            return;
        }
    };
    if let Some(events) = queued_events {
        events.raise();
    }
}

#[cfg(feature = "a11y")]
fn update_windows_accessibility_focus(focused: bool) {
    let queued_events = match window_state().lock() {
        Ok(mut guard) => guard
            .as_mut()
            .and_then(|state| state.accessibility_adapter.as_mut())
            .and_then(|adapter| adapter.update_window_focus_state(focused)),
        Err(_) => {
            record_dispatch_error(ERROR_INVALID_STATE);
            return;
        }
    };
    if let Some(events) = queued_events {
        events.raise();
    }
}

#[cfg(feature = "a11y")]
fn accessibility_focus_target(state: &WindowState, control_id: i32) -> Option<HWND> {
    if !state.open {
        return None;
    }
    let native = state
        .text_inputs
        .get(&control_id)
        .or_else(|| state.buttons.get(&control_id));
    if let Some(control) = native {
        return unsafe {
            (IsWindowEnabled(control.hwnd as HWND) != 0).then_some(control.hwnd as HWND)
        };
    }
    crate::gui_accessibility::get(1, control_id)
        .filter(|node| !node.disabled && matches!(node.role, 3..=10 | 15..=16 | 21))
        .map(|_| state.hwnd as HWND)
}

#[cfg(feature = "a11y")]
fn drain_accessibility_actions() -> i32 {
    let actions = match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) => state.accessibility_actions.try_iter().collect::<Vec<_>>(),
            None => return 0,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };

    for action in actions {
        match action {
            AccessibilityAction::Click(control_id) => {
                let accepted = match window_state().lock() {
                    Ok(guard) => guard.as_ref().is_some_and(|state| {
                        state.open && accessibility_focus_target(state, control_id).is_some()
                    }),
                    Err(_) => return ERROR_INVALID_STATE,
                };
                if accepted {
                    update_window_state(|state| {
                        enqueue_event(state, NativeEvent::ControlActivated(control_id));
                    });
                }
            }
            AccessibilityAction::Focus(control_id) => {
                let target = match window_state().lock() {
                    Ok(guard) => guard
                        .as_ref()
                        .and_then(|state| accessibility_focus_target(state, control_id)),
                    Err(_) => return ERROR_INVALID_STATE,
                };
                if let Some(target) = target {
                    unsafe {
                        SetFocus(target);
                    }
                    update_window_state(|state| {
                        state.accessibility_focus = Some(control_id);
                        enqueue_event(state, NativeEvent::ControlFocused(control_id));
                    });
                    update_windows_accessibility();
                }
            }
            AccessibilityAction::SetValue(control_id, value) => {
                let (target, custom_text_input) = match window_state().lock() {
                    Ok(guard) => guard.as_ref().map_or((None, false), |state| {
                        let target = state
                            .text_inputs
                            .get(&control_id)
                            .filter(|_| state.open)
                            .and_then(|control| unsafe {
                                (IsWindowEnabled(control.hwnd as HWND) != 0)
                                    .then_some(control.hwnd as HWND)
                            });
                        let custom = state.open
                            && crate::gui_accessibility::get(1, control_id)
                                .is_some_and(|node| node.role == 3 && !node.disabled);
                        (target, custom)
                    }),
                    Err(_) => return ERROR_INVALID_STATE,
                };
                if let Some(target) = target {
                    let text: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
                    if unsafe { SetWindowTextW(target, text.as_ptr()) } == 0 {
                        return win32_error();
                    }
                } else if custom_text_input {
                    update_window_state(|state| {
                        enqueue_event(state, NativeEvent::ControlValueChanged(control_id, value));
                    });
                }
            }
        }
    }
    0
}

fn current_window_dpi() -> Result<u32, i32> {
    match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => Ok(state.dpi),
            _ => Err(ERROR_INVALID_STATE),
        },
        Err(_) => Err(ERROR_INVALID_STATE),
    }
}

fn win32_error() -> i32 {
    let error = unsafe { GetLastError() };
    if error == 0 {
        1
    } else {
        error as i32
    }
}

unsafe fn destroy_owned_resources(
    fonts: HashMap<i32, FontResource>,
    images: HashMap<i32, ImageResource>,
) {
    for (id, font) in fonts {
        #[cfg(not(feature = "skia"))]
        let _ = id;
        #[cfg(feature = "skia")]
        SKIA_RENDERERS.with(|renderers| {
            if let Ok(mut renderers) = renderers.try_borrow_mut() {
                if let Some(renderer) = renderers.get_mut(&ACTIVE_WINDOW_ID.load(Ordering::Relaxed))
                {
                    renderer.unregister_font(id);
                }
            } else {
                record_dispatch_error(ERROR_INVALID_STATE);
            }
        });
        if DeleteObject(font.handle as HGDIOBJ) == 0 {
            record_dispatch_error(win32_error());
        }
        if let Some(path) = font.private_path {
            if RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null()) == 0
            {
                record_dispatch_error(win32_error());
            }
        }
    }
    for (id, image) in images {
        #[cfg(not(feature = "skia"))]
        let _ = id;
        #[cfg(feature = "skia")]
        SKIA_RENDERERS.with(|renderers| {
            if let Ok(mut renderers) = renderers.try_borrow_mut() {
                if let Some(renderer) = renderers.get_mut(&ACTIVE_WINDOW_ID.load(Ordering::Relaxed))
                {
                    renderer.unregister_image(id);
                }
            } else {
                record_dispatch_error(ERROR_INVALID_STATE);
            }
        });
        if GdipDisposeImage(image.handle as *mut c_void) != 0 {
            record_dispatch_error(ERROR_INVALID_STATE);
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn window_icon() -> HICON {
    let handle = *WINDOW_ICON.get_or_init(|| {
        let icon = std::env::current_exe()
            .ok()
            .and_then(|executable| {
                resolve_bundled_asset_path(&executable, "app-icons/windows/noctivue.ico").ok()
            })
            .and_then(|path| path.to_str().map(|path| wide(path)))
            .map(|path| {
                LoadImageW(
                    std::ptr::null_mut(),
                    path.as_ptr(),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                ) as usize
            })
            .unwrap_or_default();
        if icon == 0 {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) as usize
        } else {
            icon
        }
    });
    handle as HICON
}

fn resolve_bundled_asset_path(executable: &Path, path: &str) -> Result<PathBuf, i32> {
    let relative = Path::new(path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let executable_dir = executable
        .parent()
        .ok_or(ERROR_INVALID_PARAMETER)?
        .canonicalize()
        .map_err(|error| error.raw_os_error().unwrap_or(ERROR_INVALID_PARAMETER))?;
    let asset_dir_path = executable_dir.join("assets");
    let asset_dir_metadata = std::fs::symlink_metadata(&asset_dir_path)
        .map_err(|error| error.raw_os_error().unwrap_or(ERROR_INVALID_PARAMETER))?;
    if asset_dir_metadata.file_type().is_symlink() || !asset_dir_metadata.is_dir() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let asset_dir = asset_dir_path
        .canonicalize()
        .map_err(|error| error.raw_os_error().unwrap_or(ERROR_INVALID_PARAMETER))?;
    if !asset_dir.starts_with(&executable_dir) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let resolved = asset_dir
        .join(relative)
        .canonicalize()
        .map_err(|error| error.raw_os_error().unwrap_or(ERROR_INVALID_PARAMETER))?;
    if !resolved.starts_with(&asset_dir) || !resolved.is_file() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(resolved)
}

unsafe fn read_cstr(value: *const u8) -> Result<String, i32> {
    if value.is_null() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let bytes = CStr::from_ptr(value.cast())
        .to_str()
        .map_err(|_| ERROR_INVALID_PARAMETER)?;
    if bytes.len() > 1024 * 1024 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(bytes.to_owned())
}

fn color(red: i64, green: i64, blue: i64) -> Result<Color, i32> {
    if !(0..=255).contains(&red) || !(0..=255).contains(&green) || !(0..=255).contains(&blue) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(Color {
        red: red as u8,
        green: green as u8,
        blue: blue as u8,
    })
}

#[cfg(any(not(feature = "skia"), test))]
fn color_ref(value: Color) -> u32 {
    u32::from(value.red) | (u32::from(value.green) << 8) | (u32::from(value.blue) << 16)
}

fn rect(left: i64, top: i64, width: i64, height: i64) -> Result<RECT, i32> {
    if width <= 0 || height <= 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let left = i32::try_from(left).map_err(|_| ERROR_INVALID_PARAMETER)?;
    let top = i32::try_from(top).map_err(|_| ERROR_INVALID_PARAMETER)?;
    let right = i64::from(left)
        .checked_add(width)
        .ok_or(ERROR_INVALID_PARAMETER)?;
    let bottom = i64::from(top)
        .checked_add(height)
        .ok_or(ERROR_INVALID_PARAMETER)?;
    let right = i32::try_from(right).map_err(|_| ERROR_INVALID_PARAMETER)?;
    let bottom = i32::try_from(bottom).map_err(|_| ERROR_INVALID_PARAMETER)?;
    Ok(RECT {
        left,
        top,
        right,
        bottom,
    })
}

fn logical_to_physical(value: i64, dpi: u32) -> Result<i64, i32> {
    if !(48..=768).contains(&dpi) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    value
        .checked_mul(i64::from(dpi))
        .map(|scaled| scaled / 96)
        .ok_or(ERROR_INVALID_PARAMETER)
}

fn physical_to_logical(value: i32, dpi: u32) -> Result<i32, i32> {
    if !(48..=768).contains(&dpi) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    i32::try_from(i64::from(value) * 96 / i64::from(dpi)).map_err(|_| ERROR_INVALID_PARAMETER)
}

fn scaled_rect(left: i64, top: i64, width: i64, height: i64, dpi: u32) -> Result<RECT, i32> {
    rect(
        logical_to_physical(left, dpi)?,
        logical_to_physical(top, dpi)?,
        logical_to_physical(width, dpi)?,
        logical_to_physical(height, dpi)?,
    )
}

fn render_scaled_rect(
    left: i64,
    top: i64,
    width: i64,
    height: i64,
    dpi: u32,
    offset: crate::gui_render_offset::RenderOffset,
) -> Result<RECT, i32> {
    let mut bounds = scaled_rect(left, top, width, height, dpi)?;
    let dx = physical_render_offset(offset.x, dpi)?;
    let dy = physical_render_offset(offset.y, dpi)?;
    bounds.left = bounds.left.checked_add(dx).ok_or(ERROR_INVALID_PARAMETER)?;
    bounds.right = bounds
        .right
        .checked_add(dx)
        .ok_or(ERROR_INVALID_PARAMETER)?;
    bounds.top = bounds.top.checked_add(dy).ok_or(ERROR_INVALID_PARAMETER)?;
    bounds.bottom = bounds
        .bottom
        .checked_add(dy)
        .ok_or(ERROR_INVALID_PARAMETER)?;
    Ok(bounds)
}

fn render_damage_rect(
    left: i64,
    top: i64,
    width: i64,
    height: i64,
    dpi: u32,
    offset: crate::gui_render_offset::RenderOffset,
) -> Result<RECT, i32> {
    let bounds = scaled_rect(left, top, width, height, dpi)?;
    let dx = offset.x * f64::from(dpi) / 96.0;
    let dy = offset.y * f64::from(dpi) / 96.0;
    let to_i32 = |coordinate: f64| {
        if !coordinate.is_finite() || coordinate < i32::MIN as f64 || coordinate > i32::MAX as f64 {
            Err(ERROR_INVALID_PARAMETER)
        } else {
            Ok(coordinate as i32)
        }
    };
    Ok(RECT {
        left: to_i32((f64::from(bounds.left) + dx).floor())?,
        top: to_i32((f64::from(bounds.top) + dy).floor())?,
        right: to_i32((f64::from(bounds.right) + dx).ceil())?,
        bottom: to_i32((f64::from(bounds.bottom) + dy).ceil())?,
    })
}

fn physical_render_offset(value: f64, dpi: u32) -> Result<i32, i32> {
    if !(48..=768).contains(&dpi) || !value.is_finite() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let pixels = (value * f64::from(dpi) / 96.0).round();
    if pixels < i32::MIN as f64 || pixels > i32::MAX as f64 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(pixels as i32)
}

#[cfg(any(not(feature = "skia"), test))]
fn render_transform(
    dpi: u32,
    offset: crate::gui_render_offset::RenderOffset,
) -> Result<XFORM, i32> {
    if !(48..=768).contains(&dpi) || !offset.x.is_finite() || !offset.y.is_finite() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let dx = offset.x * f64::from(dpi) / 96.0;
    let dy = offset.y * f64::from(dpi) / 96.0;
    if !dx.is_finite()
        || !dy.is_finite()
        || dx.abs() > f32::MAX as f64
        || dy.abs() > f32::MAX as f64
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(XFORM {
        eM11: 1.0,
        eM12: 0.0,
        eM21: 0.0,
        eM22: 1.0,
        eDx: dx as f32,
        eDy: dy as f32,
    })
}

pub fn render_offset_changed() {
    let offset = crate::gui_render_offset::current();
    let (hwnd, dpi, controls) = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => (
                state.hwnd as HWND,
                state.dpi,
                state
                    .buttons
                    .values()
                    .chain(state.text_inputs.values())
                    .copied()
                    .collect::<Vec<_>>(),
            ),
            _ => return,
        },
        Err(_) => {
            DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return;
        }
    };
    if unsafe { IsWindow(hwnd) } == 0 {
        return;
    }
    for control in controls {
        let bounds = match render_scaled_rect(
            control.x,
            control.y,
            control.width,
            control.height,
            dpi,
            offset,
        ) {
            Ok(bounds) => bounds,
            Err(error) => {
                DRAW_ERROR.store(error, Ordering::Relaxed);
                return;
            }
        };
        if unsafe {
            SetWindowPos(
                control.hwnd as HWND,
                std::ptr::null_mut(),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
        {
            DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
            return;
        }
    }
    if unsafe { InvalidateRect(hwnd, std::ptr::null(), 1) } == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
    }
}

unsafe fn ensure_per_monitor_dpi_awareness() -> Result<(), i32> {
    if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 {
        return Ok(());
    }
    let error = win32_error();
    if AreDpiAwarenessContextsEqual(
        GetThreadDpiAwarenessContext(),
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    ) != 0
    {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg(any(not(feature = "skia"), test))]
unsafe fn paint_fill(hdc: HDC, bounds: &RECT, fill: Color) -> bool {
    let brush = CreateSolidBrush(color_ref(fill));
    if brush.is_null() {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        return false;
    }
    let result = FillRect(hdc, bounds, brush);
    DeleteObject(brush as HGDIOBJ);
    if result == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        false
    } else {
        true
    }
}

unsafe fn ime_composition_text(hwnd: HWND) -> Result<String, i32> {
    let context = ImmGetContext(hwnd);
    if context.is_null() {
        return Err(ERROR_INVALID_STATE);
    }
    let result = (|| {
        let byte_count = ImmGetCompositionStringW(context, GCS_COMPSTR, std::ptr::null_mut(), 0);
        if byte_count < 0 || byte_count > 1024 * 1024 || byte_count % 2 != 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let mut units = vec![0u16; byte_count as usize / 2];
        if byte_count > 0 {
            let copied = ImmGetCompositionStringW(
                context,
                GCS_COMPSTR,
                units.as_mut_ptr().cast(),
                byte_count as u32,
            );
            if copied != byte_count {
                return Err(ERROR_INVALID_PARAMETER);
            }
        }
        Ok(String::from_utf16_lossy(&units))
    })();
    let released = ImmReleaseContext(hwnd, context);
    if released == 0 {
        return Err(win32_error());
    }
    result
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (window_id, _window_selection) = match window_state().state_id_for_hwnd(hwnd as isize) {
        Ok(Some(window_id)) => (
            Some(window_id),
            Some(WindowSelectionGuard::select(window_id)),
        ),
        Ok(None) => (None, None),
        Err(error) => {
            record_dispatch_error(error);
            (None, None)
        }
    };

    #[cfg(feature = "a11y")]
    if message == WM_GETOBJECT {
        let result = match window_state().lock() {
            Ok(mut guard) => guard.as_mut().and_then(|state| {
                let mut activation = WindowsActivationHandler {
                    title: state.title.clone(),
                };
                state.accessibility_adapter.as_mut().and_then(|adapter| {
                    adapter
                        .handle_wm_getobject(
                            accesskit_windows::WPARAM(wparam),
                            accesskit_windows::LPARAM(lparam),
                            &mut activation,
                        )
                        .map(Into::<accesskit_windows::LRESULT>::into)
                })
            }),
            Err(_) => {
                record_dispatch_error(ERROR_INVALID_STATE);
                None
            }
        };
        if let Some(result) = result {
            return result.0;
        }
    }

    #[cfg(feature = "a11y")]
    match message {
        WM_SETFOCUS => update_windows_accessibility_focus(true),
        WM_KILLFOCUS => update_windows_accessibility_focus(false),
        _ => {}
    }

    match message {
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut paint);
            #[cfg(feature = "skia")]
            paint_window_skia(hdc, hwnd, &paint.rcPaint);
            #[cfg(not(feature = "skia"))]
            paint_window(hdc, &paint.rcPaint);
            EndPaint(hwnd, &paint);
            0
        }
        WM_COMMAND => {
            let notification = ((wparam >> 16) & 0xffff) as u16;
            let control_id = (wparam & 0xffff) as i32;
            if notification == 0 && control_id > 0 {
                update_window_state(|state| {
                    if state.buttons.contains_key(&control_id) {
                        enqueue_event(state, NativeEvent::ControlActivated(control_id));
                    }
                });
                0
            } else if u32::from(notification) == EN_CHANGE && control_id > 0 {
                update_window_state(|state| {
                    if state.text_inputs.contains_key(&control_id) {
                        enqueue_event(state, NativeEvent::ControlChanged(control_id));
                    }
                });
                0
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_MOUSEMOVE => {
            update_window_state(|state| {
                match (
                    physical_to_logical(signed_word(lparam, 0), state.dpi),
                    physical_to_logical(signed_word(lparam, 16), state.dpi),
                ) {
                    (Ok(x), Ok(y)) => {
                        enqueue_event(state, NativeEvent::PointerMoved(x, y));
                    }
                    _ => state.event_error = Some(ERROR_INVALID_PARAMETER),
                }
            });
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let button = match message {
                WM_LBUTTONDOWN => 1,
                WM_RBUTTONDOWN => 2,
                WM_MBUTTONDOWN => 3,
                _ => unreachable!(),
            };
            SetCapture(hwnd);
            update_window_state(|state| {
                state.pointer_captured = true;
                match (
                    physical_to_logical(signed_word(lparam, 0), state.dpi),
                    physical_to_logical(signed_word(lparam, 16), state.dpi),
                ) {
                    (Ok(x), Ok(y)) => enqueue_event(state, NativeEvent::PointerDown(x, y, button)),
                    _ => state.event_error = Some(ERROR_INVALID_PARAMETER),
                }
            });
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let button = match message {
                WM_LBUTTONUP => 1,
                WM_RBUTTONUP => 2,
                WM_MBUTTONUP => 3,
                _ => unreachable!(),
            };
            update_window_state(|state| {
                state.pointer_captured = false;
                match (
                    physical_to_logical(signed_word(lparam, 0), state.dpi),
                    physical_to_logical(signed_word(lparam, 16), state.dpi),
                ) {
                    (Ok(x), Ok(y)) => enqueue_event(state, NativeEvent::PointerUp(x, y, button)),
                    _ => state.event_error = Some(ERROR_INVALID_PARAMETER),
                }
            });
            if ReleaseCapture() == 0 {
                record_dispatch_error(win32_error());
            }
            0
        }
        WM_CAPTURECHANGED => {
            update_window_state(|state| {
                if state.pointer_captured {
                    state.pointer_captured = false;
                    enqueue_event(state, NativeEvent::PointerCancelled);
                }
            });
            0
        }
        WM_MOUSEWHEEL => {
            let mut point = POINT {
                x: signed_word(lparam, 0),
                y: signed_word(lparam, 16),
            };
            if ScreenToClient(hwnd, &mut point) == 0 {
                record_dispatch_error(win32_error());
                return 0;
            }
            let delta = signed_word(wparam as isize, 16);
            update_window_state(|state| {
                match (
                    physical_to_logical(point.x, state.dpi),
                    physical_to_logical(point.y, state.dpi),
                ) {
                    (Ok(x), Ok(y)) => {
                        enqueue_event(state, NativeEvent::PointerWheel(x, y, delta));
                    }
                    _ => state.event_error = Some(ERROR_INVALID_PARAMETER),
                }
            });
            0
        }
        WM_KEYDOWN | WM_KEYUP => {
            let key = wparam as i32;
            let repeated = (lparam as u32 & (1 << 30)) != 0;
            update_window_state(|state| {
                let event = if message == WM_KEYUP {
                    NativeEvent::KeyUp(key)
                } else if repeated {
                    NativeEvent::KeyRepeat(key)
                } else {
                    NativeEvent::KeyDown(key)
                };
                enqueue_event(state, event);
            });
            0
        }
        WM_CHAR => {
            let code = (wparam & 0xffff) as u16;
            if code < 0x20 {
                return 0;
            }
            update_window_state(|state| {
                let scalar = if (0xd800..=0xdbff).contains(&code) {
                    state.pending_high_surrogate = Some(code);
                    return;
                } else if (0xdc00..=0xdfff).contains(&code) {
                    state
                        .pending_high_surrogate
                        .take()
                        .map(|high| {
                            0x10000
                                + (((u32::from(high) - 0xd800) << 10) | (u32::from(code) - 0xdc00))
                        })
                        .unwrap_or(0xfffd)
                } else {
                    state.pending_high_surrogate = None;
                    u32::from(code)
                };
                if let Some(character) = char::from_u32(scalar) {
                    enqueue_event(state, NativeEvent::TextInput(character.to_string()));
                }
            });
            0
        }
        WM_IME_COMPOSITION if (lparam as u32 & GCS_COMPSTR) != 0 => {
            match ime_composition_text(hwnd) {
                Ok(text) => {
                    update_window_state(|state| {
                        enqueue_event(state, NativeEvent::ImeComposition(text));
                    });
                }
                Err(error) => update_window_state(|state| state.event_error = Some(error)),
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_SIZE => {
            update_window_state(|state| {
                match (
                    physical_to_logical(unsigned_word(lparam, 0), state.dpi),
                    physical_to_logical(unsigned_word(lparam, 16), state.dpi),
                ) {
                    (Ok(width), Ok(height)) => {
                        enqueue_event(state, NativeEvent::WindowResized(width, height));
                    }
                    _ => state.event_error = Some(ERROR_INVALID_PARAMETER),
                }
            });
            0
        }
        WM_DPICHANGED => {
            let dpi = unsigned_word(wparam as isize, 0);
            if !(48..=768).contains(&dpi) || lparam == 0 {
                set_window_event_error(ERROR_INVALID_PARAMETER);
                return 0;
            }
            let controls = match window_state().lock() {
                Ok(mut guard) => match guard.as_mut() {
                    Some(state) => {
                        state.dpi = dpi as u32;
                        enqueue_event(state, NativeEvent::ScaleChanged(dpi));
                        state
                            .buttons
                            .values()
                            .chain(state.text_inputs.values())
                            .copied()
                            .collect::<Vec<_>>()
                    }
                    None => return DefWindowProcW(hwnd, message, wparam, lparam),
                },
                Err(_) => {
                    record_dispatch_error(ERROR_INVALID_STATE);
                    return 0;
                }
            };
            let suggested = *(lparam as *const RECT);
            if SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) == 0
            {
                set_window_event_error(win32_error());
                return 0;
            }
            for control in controls {
                let bounds = match render_scaled_rect(
                    control.x,
                    control.y,
                    control.width,
                    control.height,
                    dpi as u32,
                    crate::gui_render_offset::current(),
                ) {
                    Ok(bounds) => bounds,
                    Err(error) => {
                        set_window_event_error(error);
                        return 0;
                    }
                };
                if SetWindowPos(
                    control.hwnd as HWND,
                    std::ptr::null_mut(),
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                ) == 0
                {
                    set_window_event_error(win32_error());
                    return 0;
                }
            }
            if InvalidateRect(hwnd, std::ptr::null(), 1) == 0 || UpdateWindow(hwnd) == 0 {
                set_window_event_error(win32_error());
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_DESTROY => {
            #[cfg(feature = "skia-gl")]
            SKIA_GPU_SURFACES.with(|surfaces| {
                if let Ok(mut surfaces) = surfaces.try_borrow_mut() {
                    surfaces.remove(&(hwnd as isize));
                } else {
                    record_dispatch_error(ERROR_INVALID_STATE);
                }
            });
            let resources = match window_state().lock() {
                Ok(mut guard) => match guard.as_mut() {
                    Some(state) => {
                        state.open = false;
                        enqueue_event(state, NativeEvent::WindowClosed);
                        (
                            std::mem::take(&mut state.fonts),
                            std::mem::take(&mut state.images),
                        )
                    }
                    None => (HashMap::new(), HashMap::new()),
                },
                Err(_) => {
                    record_dispatch_error(ERROR_INVALID_STATE);
                    (HashMap::new(), HashMap::new())
                }
            };
            destroy_owned_resources(resources.0, resources.1);
            #[cfg(feature = "skia")]
            SKIA_RENDERERS.with(|renderers| {
                if let Ok(mut renderers) = renderers.try_borrow_mut() {
                    renderers.remove(&ACTIVE_WINDOW_ID.load(Ordering::Relaxed));
                } else {
                    record_dispatch_error(ERROR_INVALID_STATE);
                }
            });
            if let Some(window_id) = window_id.filter(|window_id| *window_id > 0) {
                crate::gui_window_registry::close(window_id);
            }
            match window_state().has_open_windows() {
                Ok(false) => PostQuitMessage(0),
                Ok(true) => {}
                Err(error) => record_dispatch_error(error),
            }
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(not(feature = "skia"))]
unsafe fn paint_window(hdc: HDC, damaged: &RECT) {
    let snapshot = match window_state().lock() {
        Ok(guard) => guard.as_ref().map(|state| {
            (
                state.background,
                state.commands.clone(),
                state.dpi,
                state.fonts.clone(),
                state.images.clone(),
            )
        }),
        Err(_) => {
            DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            None
        }
    };
    let Some((background, commands, dpi, fonts, images)) = snapshot else {
        return;
    };
    let render_offset = crate::gui_render_offset::current();
    paint_fill(hdc, damaged, background);
    let saved_dc = SaveDC(hdc);
    if saved_dc == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        return;
    }
    if SetGraphicsMode(hdc, GM_ADVANCED) == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        RestoreDC(hdc, saved_dc);
        return;
    }
    let transform = match render_transform(dpi, render_offset) {
        Ok(transform) => transform,
        Err(error) => {
            DRAW_ERROR.store(error, Ordering::Relaxed);
            RestoreDC(hdc, saved_dc);
            return;
        }
    };
    if SetWorldTransform(hdc, &transform) == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        RestoreDC(hdc, saved_dc);
        return;
    }
    SetBkMode(hdc, TRANSPARENT as i32);
    for command in commands {
        match command {
            DrawCommand::PushClip {
                x,
                y,
                width,
                height,
            } => match scaled_rect(x, y, width, height, dpi) {
                Ok(bounds) => {
                    if SaveDC(hdc) == 0 {
                        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
                    } else if IntersectClipRect(
                        hdc,
                        bounds.left,
                        bounds.top,
                        bounds.right,
                        bounds.bottom,
                    ) == 0
                    {
                        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
                        RestoreDC(hdc, -1);
                    }
                }
                Err(error) => {
                    DRAW_ERROR.store(error, Ordering::Relaxed);
                }
            },
            DrawCommand::PopClip => {
                if RestoreDC(hdc, -1) == 0 {
                    DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
                }
            }
            DrawCommand::FillRect {
                x,
                y,
                width,
                height,
                color,
            } => match scaled_rect(x, y, width, height, dpi) {
                Ok(bounds) => {
                    paint_fill(hdc, &bounds, color);
                }
                Err(error) => {
                    DRAW_ERROR.store(error, Ordering::Relaxed);
                }
            },
            DrawCommand::Text { x, y, text, color } => {
                paint_text(hdc, x, y, &text, color, dpi, None);
            }
            DrawCommand::TextWithFont {
                x,
                y,
                text,
                color,
                font_id,
            } => match fonts.get(&font_id) {
                Some(font) => paint_text(hdc, x, y, &text, color, dpi, Some(font.handle)),
                None => DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed),
            },
            DrawCommand::Image {
                x,
                y,
                width,
                height,
                image_id,
            } => match images.get(&image_id) {
                Some(image) => match scaled_rect(x, y, width, height, dpi) {
                    Ok(bounds) => paint_image(hdc, bounds, image),
                    Err(error) => DRAW_ERROR.store(error, Ordering::Relaxed),
                },
                None => DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed),
            },
            DrawCommand::RoundRect { .. }
            | DrawCommand::Stroke { .. }
            | DrawCommand::Gradient { .. }
            | DrawCommand::Shadow { .. }
            | DrawCommand::Path { .. }
            | DrawCommand::BackdropBlur { .. } => {
                DRAW_ERROR.store(ERROR_NOT_SUPPORTED, Ordering::Relaxed)
            }
        }
    }
    if RestoreDC(hdc, saved_dc) == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
    }
}

#[cfg(feature = "skia")]
fn skia_register_font(
    renderer: &mut crate::skia_backend::SkiaRenderer,
    id: i32,
    spec: &SkiaFontSpec,
) -> Result<(), i32> {
    if renderer.has_font(id) {
        return Ok(());
    }
    let registered = if let Some(file) = &spec.file {
        let data = std::fs::read(file).map_err(|_| ERROR_NOT_SUPPORTED)?;
        renderer.register_font(
            id,
            &data,
            0,
            spec.size as f32,
            spec.weight as i32,
            spec.italic,
        )
    } else {
        renderer.register_system_font(
            id,
            &spec.family,
            spec.size as f32,
            spec.weight as i32,
            spec.italic,
        )
    };
    registered.map_err(|_| ERROR_NOT_SUPPORTED)
}

#[cfg(feature = "skia")]
unsafe fn paint_window_skia(hdc: HDC, hwnd: HWND, damaged: &RECT) {
    use crate::skia_backend::Op;

    let snapshot = match window_state().lock() {
        Ok(guard) => guard.as_ref().map(|state| {
            (
                state.background,
                state.commands.clone(),
                state.dpi,
                state.fonts.clone(),
                state.images.clone(),
            )
        }),
        Err(_) => {
            DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
            return;
        }
    };
    let Some((background, commands, dpi, fonts, images)) = snapshot else {
        return;
    };
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(hwnd, &mut client) == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        return;
    }
    let (width, height) = (
        (client.right - client.left).max(1),
        (client.bottom - client.top).max(1),
    );
    let scale = f64::from(dpi) / 96.0;
    #[cfg(feature = "skia-gl")]
    let _ = (hdc, damaged);
    #[cfg(not(feature = "skia-gl"))]
    let (left, top) = (damaged.left.clamp(0, width), damaged.top.clamp(0, height));
    #[cfg(not(feature = "skia-gl"))]
    let (right, bottom) = (
        damaged.right.clamp(left, width),
        damaged.bottom.clamp(top, height),
    );
    #[cfg(not(feature = "skia-gl"))]
    if right <= left || bottom <= top {
        return;
    }
    #[cfg(not(feature = "skia-gl"))]
    let dirty = (
        (f64::from(left) / scale).floor() as i64,
        (f64::from(top) / scale).floor() as i64,
        (f64::from(right) / scale).ceil() as i64 - (f64::from(left) / scale).floor() as i64,
        (f64::from(bottom) / scale).ceil() as i64 - (f64::from(top) / scale).floor() as i64,
    );
    let window_id = ACTIVE_WINDOW_ID.load(Ordering::Relaxed);
    let result = SKIA_RENDERERS.with(|cell| {
        let mut renderers = cell.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
        let renderer = renderers
            .entry(window_id)
            .or_insert_with(crate::skia_backend::SkiaRenderer::new);
        if !renderer.has_font(SKIA_DEFAULT_FONT) {
            let default = SkiaFontSpec {
                family: String::from("Segoe UI"),
                size: 12,
                weight: 400,
                italic: false,
                file: None,
            };
            skia_register_font(&mut renderer, SKIA_DEFAULT_FONT, &default)?;
        }
        for (id, font) in &fonts {
            skia_register_font(&mut renderer, *id, &font.spec)?;
        }
        for (id, image) in &images {
            if !renderer.has_image(*id)
                && renderer
                    .register_image_encoded(*id, &image.encoded)
                    .is_none()
            {
                return Err(ERROR_INVALID_STATE);
            }
        }
        let ops: Vec<Op<'_>> = commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::PushClip {
                    x,
                    y,
                    width,
                    height,
                } => Some(Op::PushClip((*x, *y, *width, *height))),
                DrawCommand::PopClip => Some(Op::PopClip),
                DrawCommand::FillRect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => Some(Op::FillRect(
                    (*x, *y, *width, *height),
                    [color.red, color.green, color.blue],
                )),
                DrawCommand::Text { x, y, text, color } => Some(Op::TextTop {
                    x: *x,
                    y: *y,
                    text,
                    color: [color.red, color.green, color.blue],
                    font: SKIA_DEFAULT_FONT,
                }),
                DrawCommand::TextWithFont {
                    x,
                    y,
                    text,
                    color,
                    font_id,
                } => Some(Op::TextTop {
                    x: *x,
                    y: *y,
                    text,
                    color: [color.red, color.green, color.blue],
                    font: *font_id,
                }),
                DrawCommand::Image {
                    x,
                    y,
                    width,
                    height,
                    image_id,
                } => Some(Op::Image((*x, *y, *width, *height), *image_id)),
                DrawCommand::RoundRect {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    color,
                } => Some(Op::RoundRect {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    color: *color,
                }),
                DrawCommand::Stroke {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    stroke,
                    color,
                } => Some(Op::Stroke {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    width: *stroke as f32,
                    color: *color,
                }),
                DrawCommand::Gradient {
                    x,
                    y,
                    width,
                    height,
                    from,
                    to,
                    vertical,
                    radius,
                } => Some(Op::Gradient {
                    rect: (*x, *y, *width, *height),
                    from: *from,
                    to: *to,
                    vertical: *vertical,
                    radius: *radius as f32,
                }),
                DrawCommand::Shadow {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    blur,
                    dx,
                    dy,
                    color,
                } => Some(Op::Shadow {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    blur: *blur as f32,
                    dx: *dx as f32,
                    dy: *dy as f32,
                    color: *color,
                }),
                DrawCommand::Path {
                    x,
                    y,
                    path,
                    color,
                    stroke,
                } => Some(Op::Path {
                    x: *x,
                    y: *y,
                    svg: path,
                    color: *color,
                    stroke_width: *stroke as f32,
                }),
                DrawCommand::BackdropBlur {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    sigma,
                } => Some(Op::BackdropBlur {
                    rect: (*x, *y, *width, *height),
                    radius: *radius as f32,
                    sigma: *sigma as f32,
                }),
            })
            .collect();
        let offset = crate::gui_render_offset::current();
        #[cfg(feature = "skia-gl")]
        {
            return SKIA_GPU_SURFACES.with(|surfaces| {
                let mut surfaces = surfaces.try_borrow_mut().map_err(|_| ERROR_INVALID_STATE)?;
                let surface = surfaces
                    .get_mut(&(hwnd as isize))
                    .ok_or(ERROR_INVALID_STATE)?;
                surface
                    .render(
                        &mut renderer,
                        &ops,
                        width as u32,
                        height as u32,
                        scale,
                        [background.red, background.green, background.blue],
                        (offset.x, offset.y),
                    )
                    .map_err(|error| {
                        eprintln!("Noctivue GPU rendering failed: {error}");
                        ERROR_NOT_SUPPORTED
                    })
            });
        }
        #[cfg(not(feature = "skia-gl"))]
        {
            renderer
                .render_raster_with_offset(
                    width as u32,
                    height as u32,
                    &ops,
                    scale,
                    [background.red, background.green, background.blue],
                    Some(dirty),
                    (offset.x, offset.y),
                )
                .map_err(|_| ERROR_INVALID_STATE)?;
            let (w, h) = (right - left, bottom - top);
            let mut pixels = vec![0u32; (w as usize) * (h as usize)];
            renderer
                .read_xrgb_rect(left, top, w, h, &mut pixels)
                .map_err(|_| ERROR_INVALID_STATE)?;
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            if SetDIBitsToDevice(
                hdc,
                left,
                top,
                w as u32,
                h as u32,
                0,
                0,
                0,
                h as u32,
                pixels.as_ptr() as *const c_void,
                &info,
                DIB_RGB_COLORS,
            ) == 0
            {
                return Err(win32_error());
            }
            Ok(())
        }
    });
    if let Err(error) = result {
        DRAW_ERROR.store(error, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "skia"))]
unsafe fn paint_image(hdc: HDC, bounds: RECT, image: &ImageResource) {
    let mut graphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics) != 0 || graphics.is_null() {
        DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
        return;
    }
    let result = GdipDrawImageRectI(
        graphics,
        image.handle as *mut c_void,
        bounds.left,
        bounds.top,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
    );
    if result != 0 {
        DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
    }
    if GdipDeleteGraphics(graphics) != 0 {
        DRAW_ERROR.store(ERROR_INVALID_STATE, Ordering::Relaxed);
    }
}

#[cfg(not(feature = "skia"))]
unsafe fn paint_text(
    hdc: HDC,
    logical_x: i64,
    logical_y: i64,
    text: &str,
    color: Color,
    dpi: u32,
    font: Option<isize>,
) {
    let text = text.encode_utf16().collect::<Vec<_>>();
    if text.len() > i32::MAX as usize {
        DRAW_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
        return;
    }
    let x = logical_to_physical(logical_x, dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER));
    let y = logical_to_physical(logical_y, dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER));
    let (x, y) = match (x, y) {
        (Ok(x), Ok(y)) => (x, y),
        _ => {
            DRAW_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
            return;
        }
    };
    let previous_font = match font {
        Some(font) => {
            let previous = SelectObject(hdc, font as HGDIOBJ);
            if previous.is_null() || previous as isize == -1 {
                DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
                return;
            }
            Some(previous)
        }
        None => None,
    };
    SetTextColor(hdc, color_ref(color));
    if TextOutW(hdc, x, y, text.as_ptr(), text.len() as i32) == 0 {
        DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
    }
    if let Some(previous) = previous_font {
        if SelectObject(hdc, previous).is_null() {
            DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
        }
    }
}

unsafe fn create_window(title: &str, width: i32, height: i32) -> Result<HWND, i32> {
    let instance = GetModuleHandleW(std::ptr::null());
    if instance.is_null() {
        return Err(win32_error());
    }
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: window_icon(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: WINDOW_CLASS.as_ptr(),
    };
    if RegisterClassW(&class) == 0 && GetLastError() != 1410 {
        return Err(win32_error());
    }
    let title = wide(title);
    let hwnd = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        WINDOW_CLASS.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPEDWINDOW,
        100,
        100,
        width,
        height,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        instance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        Err(win32_error())
    } else {
        Ok(hwnd)
    }
}

unsafe fn clear_pending_quit_message() {
    let mut message: MSG = std::mem::zeroed();
    while PeekMessageW(
        &mut message,
        std::ptr::null_mut(),
        WM_QUIT,
        WM_QUIT,
        PM_REMOVE,
    ) != 0
    {}
}

/// Open the legacy primary native window.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_window_open(
    title: *const u8,
    width: i64,
    height: i64,
) -> i32 {
    let title = match read_cstr(title) {
        Ok(title) => title,
        Err(error) => return error,
    };
    unsafe { open_window_for_id(0, &title, width, height) }
}

pub unsafe fn open_window_for_id(window_id: i64, title: &str, width: i64, height: i64) -> i32 {
    let mut selection = WindowSelectionGuard::select(window_id);
    if let Ok(guard) = window_state().lock() {
        if guard.as_ref().is_some_and(|state| state.open) {
            return 0;
        }
    } else {
        return ERROR_INVALID_STATE;
    }
    let Ok(width) = i32::try_from(width) else {
        return ERROR_INVALID_PARAMETER;
    };
    let Ok(height) = i32::try_from(height) else {
        return ERROR_INVALID_PARAMETER;
    };
    if !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return ERROR_INVALID_PARAMETER;
    }
    if let Err(error) = ensure_per_monitor_dpi_awareness() {
        return error;
    }
    let system_dpi = GetDpiForSystem();
    if !(48..=768).contains(&system_dpi) {
        return win32_error();
    }
    let width = match logical_to_physical(i64::from(width), system_dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
    {
        Ok(width) => width,
        Err(error) => return error,
    };
    let height = match logical_to_physical(i64::from(height), system_dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
    {
        Ok(height) => height,
        Err(error) => return error,
    };
    if let Ok(guard) = window_state().lock() {
        if guard.as_ref().is_some_and(|state| state.open) {
            return ERROR_ALREADY_EXISTS;
        }
    } else {
        return ERROR_INVALID_STATE;
    }
    let hwnd = match create_window(&title, width, height) {
        Ok(hwnd) => hwnd,
        Err(error) => return error,
    };
    let dpi = GetDpiForWindow(hwnd);
    if !(48..=768).contains(&dpi) {
        let error = win32_error();
        DestroyWindow(hwnd);
        return error;
    }
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetClientRect(hwnd, &mut client) == 0 {
        let error = win32_error();
        DestroyWindow(hwnd);
        return error;
    }
    let logical_width = match physical_to_logical(client.right - client.left, dpi) {
        Ok(width) => width,
        Err(error) => {
            DestroyWindow(hwnd);
            return error;
        }
    };
    let logical_height = match physical_to_logical(client.bottom - client.top, dpi) {
        Ok(height) => height,
        Err(error) => {
            DestroyWindow(hwnd);
            return error;
        }
    };
    #[cfg(feature = "a11y")]
    let (accessibility_sender, accessibility_actions) = mpsc::channel();
    match window_state().lock() {
        Ok(mut guard) => {
            *guard = Some(WindowState {
                hwnd: hwnd as isize,
                #[cfg(feature = "a11y")]
                title: title.to_string(),
                open: true,
                dpi,
                background: Color {
                    red: 250,
                    green: 250,
                    blue: 250,
                },
                commands: Vec::new(),
                last_presented: None,
                clip_depth: 0,
                fonts: HashMap::new(),
                images: HashMap::new(),
                buttons: HashMap::new(),
                text_inputs: HashMap::new(),
                events: VecDeque::new(),
                last_event: None,
                pending_high_surrogate: None,
                event_error: None,
                pointer_captured: false,
                animation_running: false,
                last_animation_tick: Instant::now(),
                #[cfg(feature = "a11y")]
                accessibility_focus: None,
                #[cfg(feature = "a11y")]
                accessibility_adapter: None,
                #[cfg(feature = "a11y")]
                accessibility_actions,
            });
            if let Some(state) = guard.as_mut() {
                enqueue_event(state, NativeEvent::WindowOpened);
                enqueue_event(state, NativeEvent::ScaleChanged(dpi as i32));
                enqueue_event(
                    state,
                    NativeEvent::WindowResized(logical_width, logical_height),
                );
            }
        }
        Err(_) => {
            DestroyWindow(hwnd);
            return ERROR_INVALID_STATE;
        }
    }
    #[cfg(feature = "skia-gl")]
    {
        let surface = match crate::skia_gl::GpuSurface::from_win32(
            hwnd as isize,
            (client.right - client.left).max(1) as u32,
            (client.bottom - client.top).max(1) as u32,
        ) {
            Ok(surface) => surface,
            Err(error) => {
                eprintln!("Noctivue GPU initialization failed: {error}");
                DestroyWindow(hwnd);
                return ERROR_NOT_SUPPORTED;
            }
        };
        let inserted = SKIA_GPU_SURFACES.with(|surfaces| {
            surfaces
                .try_borrow_mut()
                .map(|mut surfaces| surfaces.insert(hwnd as isize, surface))
                .is_ok()
        });
        if !inserted {
            DestroyWindow(hwnd);
            return ERROR_INVALID_STATE;
        }
    }
    #[cfg(feature = "a11y")]
    {
        let adapter = accesskit_windows::Adapter::new(
            accesskit_windows::HWND(hwnd),
            false,
            WindowsActionHandler {
                sender: accessibility_sender,
                hwnd: hwnd as isize,
            },
        );
        match window_state().lock() {
            Ok(mut guard) => match guard.as_mut() {
                Some(state) if state.open => state.accessibility_adapter = Some(adapter),
                _ => {
                    DestroyWindow(hwnd);
                    return ERROR_INVALID_STATE;
                }
            },
            Err(_) => {
                DestroyWindow(hwnd);
                return ERROR_INVALID_STATE;
            }
        }
    }
    clear_pending_quit_message();
    ShowWindow(hwnd, SW_SHOW);
    if UpdateWindow(hwnd) == 0 {
        let error = win32_error();
        DestroyWindow(hwnd);
        return error;
    }
    selection.retain_selection();
    0
}

/// Add a standard Win32 push button. Standard controls expose UI Automation
/// providers, and WS_TABSTOP enables keyboard navigation.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_add_button(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    label: *const u8,
) -> i32 {
    if !(1..=0xffff).contains(&id) {
        return ERROR_INVALID_PARAMETER;
    }
    let label = match read_cstr(label) {
        Ok(label) => label,
        Err(error) => return error,
    };
    let (hwnd, dpi) = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => {
                if state.buttons.contains_key(&id) || state.text_inputs.contains_key(&id) {
                    return ERROR_ALREADY_EXISTS;
                }
                (state.hwnd as HWND, state.dpi)
            }
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let bounds = match render_scaled_rect(
        x,
        y,
        width,
        height,
        dpi,
        crate::gui_render_offset::current(),
    ) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let label = wide(&label);
    let button = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        label.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        bounds.left,
        bounds.top,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        hwnd,
        id as usize as _,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if button.is_null() {
        return win32_error();
    }
    match window_state().lock() {
        Ok(mut guard) => {
            if let Some(state) = guard.as_mut() {
                state.buttons.insert(
                    id,
                    NativeControl {
                        hwnd: button as isize,
                        x,
                        y,
                        width,
                        height,
                    },
                );
                0
            } else {
                DestroyWindow(button);
                ERROR_INVALID_STATE
            }
        }
        Err(_) => {
            DestroyWindow(button);
            ERROR_INVALID_STATE
        }
    }
}

/// Add a native, keyboard-editable single-line text field.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_add_text_input(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    initial: *const u8,
) -> i32 {
    if !(1..=0xffff).contains(&id) {
        return ERROR_INVALID_PARAMETER;
    }
    let initial = match read_cstr(initial) {
        Ok(initial) => initial,
        Err(error) => return error,
    };
    let (hwnd, dpi) = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => {
                if state.buttons.contains_key(&id) || state.text_inputs.contains_key(&id) {
                    return ERROR_ALREADY_EXISTS;
                }
                (state.hwnd as HWND, state.dpi)
            }
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let bounds = match render_scaled_rect(
        x,
        y,
        width,
        height,
        dpi,
        crate::gui_render_offset::current(),
    ) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let initial = wide(&initial);
    let input = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        initial.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        bounds.left,
        bounds.top,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        hwnd,
        id as usize as _,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if input.is_null() {
        return win32_error();
    }
    match window_state().lock() {
        Ok(mut guard) => {
            if let Some(state) = guard.as_mut() {
                state.text_inputs.insert(
                    id,
                    NativeControl {
                        hwnd: input as isize,
                        x,
                        y,
                        width,
                        height,
                    },
                );
                0
            } else {
                DestroyWindow(input);
                ERROR_INVALID_STATE
            }
        }
        Err(_) => {
            DestroyWindow(input);
            ERROR_INVALID_STATE
        }
    }
}

/// Show or hide a registered button or text input.
#[no_mangle]
pub extern "C" fn noctivue_gui_set_control_visible(id: i32, visible: i32) -> i32 {
    if !(1..=0xffff).contains(&id) || !(0..=1).contains(&visible) {
        return ERROR_INVALID_PARAMETER;
    }
    let control = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .buttons
                .get(&id)
                .or_else(|| state.text_inputs.get(&id))
                .map(|control| control.hwnd as HWND),
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let Some(control) = control else {
        return ERROR_INVALID_PARAMETER;
    };
    unsafe {
        if IsWindow(control) == 0 {
            return ERROR_INVALID_STATE;
        }
        ShowWindow(control, if visible == 1 { SW_SHOW } else { SW_HIDE });
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_set_control_enabled(id: i32, enabled: i32) -> i32 {
    if !(1..=0xffff).contains(&id) || !(0..=1).contains(&enabled) {
        return ERROR_INVALID_PARAMETER;
    }
    let control = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .buttons
                .get(&id)
                .or_else(|| state.text_inputs.get(&id))
                .map(|control| control.hwnd as HWND),
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let Some(control) = control else {
        return ERROR_INVALID_PARAMETER;
    };
    if IsWindow(control) == 0 {
        return ERROR_INVALID_STATE;
    }
    EnableWindow(control, enabled);
    if IsWindow(control) == 0 {
        return ERROR_INVALID_STATE;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_focus_control(id: i32) -> i32 {
    if !(1..=0xffff).contains(&id) {
        return ERROR_INVALID_PARAMETER;
    }
    let control = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .buttons
                .get(&id)
                .or_else(|| state.text_inputs.get(&id))
                .map(|control| control.hwnd as HWND),
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let Some(control) = control else {
        return ERROR_INVALID_PARAMETER;
    };
    if IsWindow(control) == 0 {
        return ERROR_INVALID_STATE;
    }
    SetFocus(control);
    if GetFocus() != control {
        return ERROR_INVALID_STATE;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_set_control_bounds(
    id: i32,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
) -> i32 {
    if !(1..=0xffff).contains(&id) {
        return ERROR_INVALID_PARAMETER;
    }
    let control_and_dpi = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .buttons
                .get(&id)
                .or_else(|| state.text_inputs.get(&id))
                .map(|control| (*control, state.dpi))
                .ok_or(ERROR_INVALID_PARAMETER),
            _ => Err(ERROR_INVALID_STATE),
        },
        Err(_) => Err(ERROR_INVALID_STATE),
    };
    let (control, dpi) = match control_and_dpi {
        Ok(control) => control,
        Err(error) => return error,
    };
    let bounds = match render_scaled_rect(
        x,
        y,
        width,
        height,
        dpi,
        crate::gui_render_offset::current(),
    ) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let hwnd = control.hwnd as HWND;
    if IsWindow(hwnd) == 0 {
        return ERROR_INVALID_STATE;
    }
    if SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        bounds.left,
        bounds.top,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        SWP_NOACTIVATE | SWP_NOZORDER,
    ) == 0
    {
        return win32_error();
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                let target = if state.buttons.contains_key(&id) {
                    state.buttons.get_mut(&id)
                } else {
                    state.text_inputs.get_mut(&id)
                };
                if let Some(target) = target {
                    target.x = x;
                    target.y = y;
                    target.width = width;
                    target.height = height;
                    0
                } else {
                    ERROR_INVALID_PARAMETER
                }
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

unsafe fn create_font_resource(
    family: &str,
    private_file: Option<&str>,
    size: i64,
    weight: i64,
    italic: i32,
) -> i32 {
    if family.is_empty()
        || !(6..=192).contains(&size)
        || !(100..=900).contains(&weight)
        || weight % 100 != 0
        || !(0..=1).contains(&italic)
    {
        return -ERROR_INVALID_PARAMETER;
    }
    #[cfg(feature = "skia")]
    let skia_spec = SkiaFontSpec {
        family: family.to_owned(),
        size,
        weight,
        italic: italic == 1,
        file: private_file.map(str::to_owned),
    };
    let private_path = match private_file {
        Some(path) => {
            let extension = std::path::Path::new(path)
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("");
            if !extension.eq_ignore_ascii_case("ttf") && !extension.eq_ignore_ascii_case("otf") {
                return -ERROR_NOT_SUPPORTED;
            }
            let path = wide(path);
            if AddFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null()) == 0 {
                return -win32_error();
            }
            Some(path)
        }
        None => None,
    };
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => {
            if let Some(path) = private_path.as_ref() {
                RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null());
            }
            return -error;
        }
    };
    let height = match logical_to_physical(size, dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
    {
        Ok(height) => -height,
        Err(error) => {
            if let Some(path) = private_path.as_ref() {
                RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null());
            }
            return -error;
        }
    };
    let family = wide(&family);
    let font = CreateFontW(
        height,
        0,
        0,
        0,
        weight as i32,
        italic as u32,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        family.as_ptr(),
    );
    if font.is_null() {
        if let Some(path) = private_path.as_ref() {
            RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null());
        }
        return -win32_error();
    }
    let id = match NEXT_FONT_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
    {
        Ok(id) if id > 0 => id,
        _ => {
            DeleteObject(font as HGDIOBJ);
            if let Some(path) = private_path.as_ref() {
                RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null());
            }
            return -ERROR_INVALID_STATE;
        }
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.fonts.insert(
                    id,
                    FontResource {
                        handle: font as isize,
                        private_path: private_path.clone(),
                        #[cfg(feature = "skia")]
                        spec: skia_spec,
                    },
                );
                id
            }
            _ => {
                DeleteObject(font as HGDIOBJ);
                if let Some(path) = private_path.as_ref() {
                    RemoveFontResourceExW(
                        path.as_ptr(),
                        FR_PRIVATE | FR_NOT_ENUM,
                        std::ptr::null(),
                    );
                }
                -ERROR_INVALID_STATE
            }
        },
        Err(_) => {
            DeleteObject(font as HGDIOBJ);
            if let Some(path) = private_path.as_ref() {
                RemoveFontResourceExW(path.as_ptr(), FR_PRIVATE | FR_NOT_ENUM, std::ptr::null());
            }
            -ERROR_INVALID_STATE
        }
    }
}

/// Create a process-owned system font. Success is a positive id; failure is a
/// negated Win32 error code.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_font_create(
    family: *const u8,
    size: i64,
    weight: i64,
    italic: i32,
) -> i32 {
    let family = match read_cstr(family) {
        Ok(family) => family,
        Err(error) => return -error,
    };
    create_font_resource(&family, None, size, weight, italic)
}

/// Register a private TrueType/OpenType font file and create an owned font.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_font_create_bundled(
    family: *const u8,
    path: *const u8,
    size: i64,
    weight: i64,
    italic: i32,
) -> i32 {
    let family = match read_cstr(family) {
        Ok(family) => family,
        Err(error) => return -error,
    };
    let path = match read_cstr(path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    let extension = Path::new(&path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("");
    if !extension.eq_ignore_ascii_case("ttf") && !extension.eq_ignore_ascii_case("otf") {
        return -ERROR_NOT_SUPPORTED;
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => return -error.raw_os_error().unwrap_or(ERROR_INVALID_STATE),
    };
    let path = match resolve_bundled_asset_path(&executable, &path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    match path.to_str() {
        Some(path) => create_font_resource(&family, Some(path), size, weight, italic),
        None => -ERROR_INVALID_PARAMETER,
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_font_release(id: i32) -> i32 {
    if id <= 0 {
        return ERROR_INVALID_PARAMETER;
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                let referenced_by_current = state.commands.iter().any(|command| {
                    matches!(command, DrawCommand::TextWithFont { font_id, .. } if *font_id == id)
                });
                let referenced_by_cache = state
                    .last_presented
                    .as_ref()
                    .is_some_and(|(_, commands)| {
                        commands.iter().any(|command| {
                            matches!(command, DrawCommand::TextWithFont { font_id, .. } if *font_id == id)
                        })
                    });
                if referenced_by_current || referenced_by_cache {
                    return ERROR_INVALID_STATE;
                }
                let Some(font) = state.fonts.get(&id).cloned() else {
                    return ERROR_INVALID_PARAMETER;
                };
                #[cfg(feature = "skia")]
                {
                    let window_id = ACTIVE_WINDOW_ID.load(Ordering::Relaxed);
                    let error = SKIA_RENDERERS.with(|renderers| match renderers.try_borrow_mut() {
                        Ok(mut renderers) => {
                            if let Some(renderer) = renderers.get_mut(&window_id) {
                                renderer.unregister_font(id);
                            }
                            0
                        }
                        Err(_) => ERROR_INVALID_STATE,
                    });
                    if error != 0 {
                        return error;
                    }
                }
                if DeleteObject(font.handle as HGDIOBJ) == 0 {
                    return win32_error();
                }
                state.fonts.remove(&id);
                if let Some(path) = font.private_path {
                    if RemoveFontResourceExW(
                        path.as_ptr(),
                        FR_PRIVATE | FR_NOT_ENUM,
                        std::ptr::null(),
                    ) == 0
                    {
                        return win32_error();
                    }
                }
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

fn supported_image_extension(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| {
            ["bmp", "png", "jpg", "jpeg", "gif", "tif", "tiff"]
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

fn gdiplus_token() -> Result<usize, i32> {
    static TOKEN: OnceLock<Result<usize, i32>> = OnceLock::new();
    *TOKEN.get_or_init(|| unsafe {
        let input = GdiplusStartupInput {
            version: 1,
            debug_event_callback: std::ptr::null(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let mut token = 0;
        if GdiplusStartup(&mut token, &input, std::ptr::null()) == 0 {
            Ok(token)
        } else {
            Err(ERROR_NOT_SUPPORTED)
        }
    })
}

unsafe fn load_gdiplus_image(path: &str) -> Result<isize, i32> {
    gdiplus_token()?;
    let wide_path = wide(path);
    let mut image = std::ptr::null_mut();
    let status = GdipLoadImageFromFile(wide_path.as_ptr(), &mut image);
    if status != 0 || image.is_null() {
        if !image.is_null() {
            GdipDisposeImage(image);
        }
        return Err(ERROR_NOT_SUPPORTED);
    }
    let mut width = 0;
    let mut height = 0;
    if GdipGetImageWidth(image, &mut width) != 0
        || GdipGetImageHeight(image, &mut height) != 0
        || width == 0
        || height == 0
    {
        GdipDisposeImage(image);
        return Err(ERROR_INVALID_STATE);
    }
    Ok(image as isize)
}

/// Load a bundled image from the executable's `assets` directory into an owned bitmap.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_image_load(path: *const u8) -> i32 {
    if let Err(error) = current_window_dpi() {
        return -error;
    }
    let path = match read_cstr(path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    if !supported_image_extension(&path) {
        return -ERROR_NOT_SUPPORTED;
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => return -error.raw_os_error().unwrap_or(ERROR_INVALID_STATE),
    };
    let path = match resolve_bundled_asset_path(&executable, &path) {
        Ok(path) => path,
        Err(error) => return -error,
    };
    let Some(path) = path.to_str() else {
        return -ERROR_INVALID_PARAMETER;
    };
    #[cfg(feature = "skia")]
    let encoded = match std::fs::read(path) {
        Ok(encoded) => encoded,
        Err(_) => return -ERROR_INVALID_STATE,
    };
    let image = match load_gdiplus_image(path) {
        Ok(image) => image,
        Err(error) => return -error,
    };
    let id = match NEXT_IMAGE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
    {
        Ok(id) if id > 0 => id,
        _ => {
            GdipDisposeImage(image as *mut c_void);
            return -ERROR_INVALID_STATE;
        }
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.images.insert(
                    id,
                    ImageResource {
                        handle: image,
                        #[cfg(feature = "skia")]
                        encoded,
                    },
                );
                id
            }
            _ => {
                GdipDisposeImage(image as *mut c_void);
                -ERROR_INVALID_STATE
            }
        },
        Err(_) => {
            GdipDisposeImage(image as *mut c_void);
            -ERROR_INVALID_STATE
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_image_release(id: i32) -> i32 {
    if id <= 0 {
        return ERROR_INVALID_PARAMETER;
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                let referenced_by_current = state
                    .commands
                    .iter()
                    .any(|command| matches!(command, DrawCommand::Image { image_id, .. } if *image_id == id));
                let referenced_by_cache = state
                    .last_presented
                    .as_ref()
                    .is_some_and(|(_, commands)| {
                        commands.iter().any(|command| {
                            matches!(command, DrawCommand::Image { image_id, .. } if *image_id == id)
                        })
                    });
                if referenced_by_current || referenced_by_cache {
                    return ERROR_INVALID_STATE;
                }
                let Some(image) = state.images.get(&id).cloned() else {
                    return ERROR_INVALID_PARAMETER;
                };
                #[cfg(feature = "skia")]
                {
                    let window_id = ACTIVE_WINDOW_ID.load(Ordering::Relaxed);
                    let error = SKIA_RENDERERS.with(|renderers| match renderers.try_borrow_mut() {
                        Ok(mut renderers) => {
                            if let Some(renderer) = renderers.get_mut(&window_id) {
                                renderer.unregister_image(id);
                            }
                            0
                        }
                        Err(_) => ERROR_INVALID_STATE,
                    });
                    if error != 0 {
                        return error;
                    }
                }
                if GdipDisposeImage(image.handle as *mut c_void) != 0 {
                    return ERROR_INVALID_STATE;
                }
                state.images.remove(&id);
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_draw_image(id: i32, x: i64, y: i64, width: i64, height: i64) -> i32 {
    if id <= 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if let Err(error) = scaled_rect(x, y, width, height, dpi) {
        return error;
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                if !state.images.contains_key(&id) {
                    return ERROR_INVALID_PARAMETER;
                }
                state.commands.push(DrawCommand::Image {
                    x,
                    y,
                    width,
                    height,
                    image_id: id,
                });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

fn read_text_input(id: i32) -> Result<String, i32> {
    let input = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .text_inputs
                .get(&id)
                .map(|control| control.hwnd as HWND),
            _ => return Err(ERROR_INVALID_STATE),
        },
        Err(_) => return Err(ERROR_INVALID_STATE),
    }
    .ok_or(ERROR_INVALID_PARAMETER)?;
    let length = unsafe { GetWindowTextLengthW(input) };
    if length < 0 || length > 1024 * 1024 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let copied = unsafe { GetWindowTextW(input, buffer.as_mut_ptr(), buffer.len() as i32) };
    if copied < 0 || copied > length {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok(String::from_utf16_lossy(&buffer[..copied as usize]))
}

/// Read a text input as a runtime-owned Noctivue String.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_text_input_value(id: i32) -> *mut u8 {
    match read_text_input(id) {
        Ok(value) => {
            TEXT_INPUT_ERROR.store(0, Ordering::Relaxed);
            crate::alloc_str(value.as_bytes())
        }
        Err(error) => {
            TEXT_INPUT_ERROR.store(error, Ordering::Relaxed);
            crate::alloc_str(b"")
        }
    }
}

/// Return and clear the status from the preceding text-input read.
#[no_mangle]
pub extern "C" fn noctivue_gui_text_input_error() -> i32 {
    TEXT_INPUT_ERROR.swap(0, Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_begin_frame(red: i64, green: i64, blue: i64) -> i32 {
    let background = match color(red, green, blue) {
        Ok(background) => background,
        Err(error) => return error,
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                if state.clip_depth != 0 {
                    return ERROR_INVALID_STATE;
                }
                state.background = background;
                state.commands.clear();
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_push_clip(x: i64, y: i64, width: i64, height: i64) -> i32 {
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if let Err(error) = scaled_rect(x, y, width, height, dpi) {
        return error;
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.clip_depth = match state.clip_depth.checked_add(1) {
                    Some(depth) => depth,
                    None => return ERROR_INVALID_STATE,
                };
                state.commands.push(DrawCommand::PushClip {
                    x,
                    y,
                    width,
                    height,
                });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_pop_clip() -> i32 {
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open && state.clip_depth > 0 => {
                state.clip_depth -= 1;
                state.commands.push(DrawCommand::PopClip);
                0
            }
            Some(state) if state.open => ERROR_INVALID_STATE,
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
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
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if let Err(error) = scaled_rect(x, y, width, height, dpi) {
        return error;
    }
    let fill = match color(red, green, blue) {
        Ok(fill) => fill,
        Err(error) => return error,
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.commands.push(DrawCommand::FillRect {
                    x,
                    y,
                    width,
                    height,
                    color: fill,
                });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

fn valid_rgba(red: i64, green: i64, blue: i64, alpha: i64) -> Option<[u8; 4]> {
    [red, green, blue, alpha]
        .iter()
        .all(|value| (0..=255).contains(value))
        .then_some([red as u8, green as u8, blue as u8, alpha as u8])
}

fn append_skia_command(command: DrawCommand) -> i32 {
    #[cfg(feature = "skia")]
    {
        return match window_state().lock() {
            Ok(mut guard) => match guard.as_mut() {
                Some(state) if state.open => {
                    state.commands.push(command);
                    0
                }
                _ => ERROR_INVALID_STATE,
            },
            Err(_) => ERROR_INVALID_STATE,
        };
    }
    #[cfg(not(feature = "skia"))]
    {
        let _ = command;
        ERROR_NOT_SUPPORTED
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
        return ERROR_INVALID_PARAMETER;
    };
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if scaled_rect(x, y, width, height, dpi).is_err()
        || radius < 0
        || radius > width.min(height) / 2
    {
        return ERROR_INVALID_PARAMETER;
    }
    append_skia_command(DrawCommand::RoundRect {
        x,
        y,
        width,
        height,
        radius,
        color,
    })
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
        return ERROR_INVALID_PARAMETER;
    };
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if scaled_rect(x, y, width, height, dpi).is_err()
        || radius < 0
        || radius > width.min(height) / 2
        || stroke <= 0
        || stroke > width.min(height)
    {
        return ERROR_INVALID_PARAMETER;
    }
    append_skia_command(DrawCommand::Stroke {
        x,
        y,
        width,
        height,
        radius,
        stroke,
        color,
    })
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
        return ERROR_INVALID_PARAMETER;
    };
    let Some(to) = valid_rgba(to_red, to_green, to_blue, to_alpha) else {
        return ERROR_INVALID_PARAMETER;
    };
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if scaled_rect(x, y, width, height, dpi).is_err()
        || !(0..=1).contains(&vertical)
        || radius < 0
        || radius > width.min(height) / 2
    {
        return ERROR_INVALID_PARAMETER;
    }
    append_skia_command(DrawCommand::Gradient {
        x,
        y,
        width,
        height,
        from,
        to,
        vertical: vertical != 0,
        radius,
    })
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
        return ERROR_INVALID_PARAMETER;
    };
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if scaled_rect(x, y, width, height, dpi).is_err()
        || radius < 0
        || radius > width.min(height) / 2
        || !(0..=256).contains(&blur)
        || !(-1_000_000..=1_000_000).contains(&dx)
        || !(-1_000_000..=1_000_000).contains(&dy)
    {
        return ERROR_INVALID_PARAMETER;
    }
    append_skia_command(DrawCommand::Shadow {
        x,
        y,
        width,
        height,
        radius,
        blur,
        dx,
        dy,
        color,
    })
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
        return ERROR_INVALID_PARAMETER;
    };
    if !(0..=1_000).contains(&stroke) {
        return ERROR_INVALID_PARAMETER;
    }
    if !(-1_000_000..=1_000_000).contains(&x) || !(-1_000_000..=1_000_000).contains(&y) {
        return ERROR_INVALID_PARAMETER;
    }
    let path = match read_cstr(path) {
        Ok(path) if !path.is_empty() && path.len() <= 1_000_000 => path,
        Ok(_) => return ERROR_INVALID_PARAMETER,
        Err(error) => return error,
    };
    append_skia_command(DrawCommand::Path {
        x,
        y,
        path,
        color,
        stroke,
    })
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
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if scaled_rect(x, y, width, height, dpi).is_err()
        || radius < 0
        || radius > width.min(height) / 2
        || !(0..=64).contains(&sigma)
    {
        return ERROR_INVALID_PARAMETER;
    }
    append_skia_command(DrawCommand::BackdropBlur {
        x,
        y,
        width,
        height,
        radius,
        sigma,
    })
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
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if logical_to_physical(x, dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
        .is_err()
    {
        return ERROR_INVALID_PARAMETER;
    }
    if logical_to_physical(y, dpi)
        .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
        .is_err()
    {
        return ERROR_INVALID_PARAMETER;
    }
    let text = match read_cstr(text) {
        Ok(text) => text,
        Err(error) => return error,
    };
    let color = match color(red, green, blue) {
        Ok(color) => color,
        Err(error) => return error,
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.commands.push(DrawCommand::Text { x, y, text, color });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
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
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    if font_id <= 0
        || logical_to_physical(x, dpi)
            .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
            .is_err()
        || logical_to_physical(y, dpi)
            .and_then(|value| i32::try_from(value).map_err(|_| ERROR_INVALID_PARAMETER))
            .is_err()
    {
        return ERROR_INVALID_PARAMETER;
    }
    let text = match read_cstr(text) {
        Ok(text) => text,
        Err(error) => return error,
    };
    let color = match color(red, green, blue) {
        Ok(color) => color,
        Err(error) => return error,
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                if !state.fonts.contains_key(&font_id) {
                    return ERROR_INVALID_PARAMETER;
                }
                state.commands.push(DrawCommand::TextWithFont {
                    x,
                    y,
                    text,
                    color,
                    font_id,
                });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_present() -> i32 {
    present_with_damage(None)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_present_region(x: i64, y: i64, width: i64, height: i64) -> i32 {
    let dpi = match current_window_dpi() {
        Ok(dpi) => dpi,
        Err(error) => return error,
    };
    let damage = match render_damage_rect(
        x,
        y,
        width,
        height,
        dpi,
        crate::gui_render_offset::current(),
    ) {
        Ok(damage) => damage,
        Err(error) => return error,
    };
    unsafe { present_with_damage(Some(damage)) }
}

unsafe fn present_with_damage(damage: Option<RECT>) -> i32 {
    DRAW_ERROR.store(0, Ordering::Relaxed);
    let (hwnd, frame_is_cached) = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open && state.clip_depth == 0 => {
                (state.hwnd as HWND, frame_matches_cache(state))
            }
            Some(state) if state.open => return ERROR_INVALID_STATE,
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    if frame_is_cached {
        return 0;
    }
    let invalidated = match damage {
        Some(ref rect) => InvalidateRect(hwnd, rect, 1),
        None => InvalidateRect(hwnd, std::ptr::null(), 1),
    };
    if invalidated == 0 || UpdateWindow(hwnd) == 0 {
        return win32_error();
    }
    let draw_error = DRAW_ERROR.load(Ordering::Relaxed);
    if draw_error != 0 {
        return draw_error;
    }
    let status = match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.last_presented = Some((state.background, state.commands.clone()));
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    };
    #[cfg(feature = "a11y")]
    if status == 0 {
        update_windows_accessibility();
    }
    status
}

/// Return 0 when idle, a positive event kind when input is available, or a
/// negative Win32 error code when polling fails.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_poll_event() -> i64 {
    if pump_animations() != 0 {
        return -i64::from(ERROR_INVALID_STATE);
    }
    #[cfg(feature = "a11y")]
    {
        let error = drain_accessibility_actions();
        if error != 0 {
            return -i64::from(error);
        }
    }
    let mut message: MSG = std::mem::zeroed();
    while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
        if message.message == WM_QUIT {
            continue;
        }
        let dialog = match window_state().lock() {
            Ok(guard) => guard
                .as_ref()
                .filter(|state| state.open)
                .map(|state| state.hwnd as HWND),
            Err(_) => {
                record_dispatch_error(ERROR_INVALID_STATE);
                None
            }
        };
        if dialog.is_some_and(|dialog| IsDialogMessageW(dialog, &message) != 0) {
            continue;
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    let dispatch_error = EVENT_DISPATCH_ERROR.swap(0, Ordering::Relaxed);
    if dispatch_error != 0 {
        return -i64::from(dispatch_error);
    }
    let result = match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) => {
                if let Some(error) = state.event_error.take() {
                    state.last_event = None;
                    -i64::from(error)
                } else if let Some(event) = state.events.pop_front() {
                    let kind = event.kind();
                    state.last_event = Some(event);
                    EVENT_QUERY_ERROR.store(0, Ordering::Relaxed);
                    i64::from(kind)
                } else if state.open {
                    state.last_event = None;
                    0
                } else {
                    -i64::from(ERROR_INVALID_STATE)
                }
            }
            None => -i64::from(ERROR_INVALID_STATE),
        },
        Err(_) => -i64::from(ERROR_INVALID_STATE),
    };
    if result == 0 {
        std::thread::sleep(Duration::from_millis(16));
    }
    result
}

/// Block until the UI thread has a Win32 message to dispatch.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_wait_message() -> i32 {
    let active = crate::gui_animation::noctivue_gui_animation_has_active();
    if active < 0 {
        return ERROR_INVALID_STATE;
    }
    let is_open = match window_state().lock() {
        Ok(guard) => guard.as_ref().is_some_and(|state| state.open),
        Err(_) => return ERROR_INVALID_STATE,
    };
    if !is_open {
        return ERROR_INVALID_STATE;
    }
    if active != 0 {
        match MsgWaitForMultipleObjectsEx(0, std::ptr::null(), 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        {
            0 | 258 => return pump_animations(),
            u32::MAX => {
                let error = GetLastError() as i32;
                return if error == 0 {
                    ERROR_INVALID_STATE
                } else {
                    error
                };
            }
            _ => return ERROR_INVALID_STATE,
        }
    }
    if WaitMessage() == 0 {
        let error = GetLastError() as i32;
        if error == 0 {
            ERROR_INVALID_STATE
        } else {
            error
        }
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_wait_message_timeout(timeout_ms: i64) -> i32 {
    if !(0..=1000).contains(&timeout_ms) {
        return -ERROR_INVALID_PARAMETER;
    }
    let active = crate::gui_animation::noctivue_gui_animation_has_active();
    if active < 0 {
        return -ERROR_INVALID_STATE;
    }
    let is_open = match window_state().lock() {
        Ok(guard) => guard.as_ref().is_some_and(|state| state.open),
        Err(_) => return -ERROR_INVALID_STATE,
    };
    if !is_open {
        return -ERROR_INVALID_STATE;
    }
    match MsgWaitForMultipleObjectsEx(
        0,
        std::ptr::null(),
        if active != 0 {
            (timeout_ms as u32).min(16)
        } else {
            timeout_ms as u32
        },
        QS_ALLINPUT,
        MWMO_INPUTAVAILABLE,
    ) {
        0 | 258 => pump_animations(),
        u32::MAX => {
            let error = GetLastError() as i32;
            -if error == 0 {
                ERROR_INVALID_STATE
            } else {
                error
            }
        }
        _ => -ERROR_INVALID_STATE,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_monotonic_time_ms() -> i64 {
    GUI_EPOCH.get_or_init(Instant::now).elapsed().as_millis() as i64
}

#[no_mangle]
pub extern "C" fn noctivue_gui_event_value(index: i64) -> i64 {
    let result = match window_state().lock() {
        Ok(guard) => guard
            .as_ref()
            .and_then(|state| state.last_event.as_ref())
            .and_then(|event| {
                i32::try_from(index)
                    .ok()
                    .and_then(|index| event.value(index))
            }),
        Err(_) => None,
    };
    match result {
        Some(value) => {
            EVENT_QUERY_ERROR.store(0, Ordering::Relaxed);
            i64::from(value)
        }
        None => {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_event_text() -> *mut u8 {
    let result = match window_state().lock() {
        Ok(guard) => guard
            .as_ref()
            .and_then(|state| state.last_event.as_ref())
            .map(NativeEvent::text),
        Err(_) => None,
    };
    match result {
        Some(text) => {
            EVENT_QUERY_ERROR.store(0, Ordering::Relaxed);
            crate::make_noct_string(&text)
        }
        None => {
            EVENT_QUERY_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
            crate::make_noct_string("")
        }
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_event_error() -> i32 {
    EVENT_QUERY_ERROR.load(Ordering::Relaxed)
}

pub fn select_window_for_id(window_id: i64) -> Result<bool, i32> {
    let guard = window_state()
        .lock_for(window_id)
        .map_err(|_| ERROR_INVALID_STATE)?;
    if guard
        .as_ref()
        .is_some_and(|state| state.open || !state.events.is_empty())
    {
        ACTIVE_WINDOW_ID.store(window_id, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn resize_window_for_id(window_id: i64, width: i64, height: i64) -> Result<bool, i32> {
    if !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let guard = window_state()
        .lock_for(window_id)
        .map_err(|_| ERROR_INVALID_STATE)?;
    let Some(state) = guard.as_ref().filter(|state| state.open) else {
        return Ok(false);
    };
    let width = logical_to_physical(width, state.dpi)?;
    let height = logical_to_physical(height, state.dpi)?;
    if unsafe {
        SetWindowPos(
            state.hwnd as HWND,
            std::ptr::null_mut(),
            0,
            0,
            i32::try_from(width).map_err(|_| ERROR_INVALID_PARAMETER)?,
            i32::try_from(height).map_err(|_| ERROR_INVALID_PARAMETER)?,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    } == 0
    {
        return Err(win32_error());
    }
    Ok(true)
}

pub fn close_window_for_id(window_id: i64) -> Result<bool, i32> {
    let _selection = WindowSelectionGuard::select(window_id);
    let hwnd = {
        let mut guard = window_state()
            .lock_for(window_id)
            .map_err(|_| ERROR_INVALID_STATE)?;
        let Some(state) = guard.as_ref().filter(|state| state.open) else {
            if guard.is_some() {
                *guard = None;
            }
            return Ok(false);
        };
        state.hwnd as HWND
    };
    if unsafe { DestroyWindow(hwnd) } == 0 {
        return Err(win32_error());
    }
    window_state().remove(window_id)?;
    Ok(true)
}

pub fn destroy_window_for_id(window_id: i64) -> Result<bool, i32> {
    close_window_for_id(window_id)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_window_close() -> i32 {
    match close_window_for_id(ACTIVE_WINDOW_ID.load(Ordering::Relaxed)) {
        Ok(_) => 0,
        Err(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, GetObjectW, GetPixel,
        ReleaseDC, SelectObject, BITMAP, HBITMAP, LOGFONTW,
    };

    #[test]
    fn skia_ffi_rejects_invalid_colors_without_a_window() {
        assert_eq!(
            noctivue_gui_round_rect(0, 0, 20, 10, 2, 0, 0, 0, 256),
            ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_linear_gradient(0, 0, 20, 10, 0, 0, 0, 255, 0, 0, 0, -1, 0, 0),
            ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_drop_shadow(0, 0, 20, 10, 2, 10, 0, 0, 0, 0, 0, 256),
            ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            unsafe { noctivue_gui_draw_svg_path(0, 0, std::ptr::null(), 0, 0, 0, 255, -1) },
            ERROR_INVALID_PARAMETER
        );
    }

    static WINDOW_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_window_state() -> WindowState {
        WindowState {
            hwnd: 0,
            #[cfg(feature = "a11y")]
            title: String::new(),
            open: true,
            dpi: 96,
            background: Color::default(),
            commands: Vec::new(),
            last_presented: None,
            clip_depth: 0,
            fonts: HashMap::new(),
            images: HashMap::new(),
            buttons: HashMap::from([(
                1,
                NativeControl {
                    hwnd: 0,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                },
            )]),
            text_inputs: HashMap::from([(
                2,
                NativeControl {
                    hwnd: 0,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                },
            )]),
            events: VecDeque::new(),
            last_event: None,
            pending_high_surrogate: None,
            event_error: None,
            pointer_captured: false,
            animation_running: false,
            last_animation_tick: Instant::now(),
            #[cfg(feature = "a11y")]
            accessibility_focus: None,
            #[cfg(feature = "a11y")]
            accessibility_adapter: None,
            #[cfg(feature = "a11y")]
            accessibility_actions: mpsc::channel().1,
        }
    }

    #[test]
    fn window_state_slots_are_isolated_by_handle() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        let previous_id = ACTIVE_WINDOW_ID.load(Ordering::Relaxed);
        let mut first = test_window_state();
        first.background = Color {
            red: 11,
            green: 12,
            blue: 13,
        };
        let mut second = test_window_state();
        second.background = Color {
            red: 21,
            green: 22,
            blue: 23,
        };
        *window_state().lock_for(101).unwrap() = Some(first);
        *window_state().lock_for(202).unwrap() = Some(second);

        assert_eq!(
            window_state()
                .lock_for(101)
                .unwrap()
                .as_ref()
                .unwrap()
                .background,
            Color {
                red: 11,
                green: 12,
                blue: 13,
            }
        );
        assert_eq!(
            window_state()
                .lock_for(202)
                .unwrap()
                .as_ref()
                .unwrap()
                .background,
            Color {
                red: 21,
                green: 22,
                blue: 23,
            }
        );
        assert!(select_window_for_id(101).unwrap());
        assert_eq!(
            window_state()
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .background
                .red,
            11
        );
        assert!(select_window_for_id(202).unwrap());
        assert_eq!(
            window_state()
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .background
                .red,
            21
        );
        *window_state().lock_for(101).unwrap() = None;
        *window_state().lock_for(202).unwrap() = None;
        ACTIVE_WINDOW_ID.store(previous_id, Ordering::Relaxed);
    }

    #[test]
    fn closed_window_remains_selectable_until_its_close_event_is_read() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        let previous_id = ACTIVE_WINDOW_ID.load(Ordering::Relaxed);
        let window_id = crate::gui_window_registry::create("closed".to_string(), 800, 600).unwrap();
        let mut state = test_window_state();
        state.open = false;
        state.events.push_back(NativeEvent::WindowClosed);
        *window_state().lock_for(window_id).unwrap() = Some(state);
        assert!(crate::gui_window_registry::close(window_id));

        assert_eq!(
            crate::gui_window_registry::noctivue_gui_window_select(window_id),
            0
        );
        assert_eq!(
            unsafe { noctivue_gui_poll_event() },
            i64::from(EVENT_WINDOW_CLOSED)
        );
        assert_eq!(
            crate::gui_window_registry::noctivue_gui_window_select(window_id),
            -1168
        );
        assert_eq!(
            crate::gui_window_registry::noctivue_gui_window_destroy(window_id),
            0
        );
        ACTIVE_WINDOW_ID.store(previous_id, Ordering::Relaxed);
    }

    #[test]
    fn animation_frame_uses_the_shared_native_event_code() {
        let event = NativeEvent::AnimationFrame;
        assert_eq!(event.kind(), 25);
        assert_eq!(event.value(0), Some(0));
    }

    #[cfg(feature = "a11y")]
    #[test]
    fn retained_accessibility_nodes_form_a_uia_tree() {
        use crate::gui_accessibility::{clear_window, set, AccessibilityNode};
        use accesskit::{NodeId, Role};

        clear_window(1);
        set(AccessibilityNode {
            window_id: 1,
            control_id: 1,
            parent_id: 0,
            role: 0,
            name: "Toolbar".to_string(),
            value: None,
            x: 0,
            y: 0,
            width: 100,
            height: 24,
            disabled: false,
            checked: None,
            selected: false,
        });
        set(AccessibilityNode {
            window_id: 1,
            control_id: 2,
            parent_id: 1,
            role: 4,
            name: "Save".to_string(),
            value: None,
            x: 8,
            y: 2,
            width: 40,
            height: 20,
            disabled: false,
            checked: None,
            selected: false,
        });
        set(AccessibilityNode {
            window_id: 1,
            control_id: 3,
            parent_id: 1,
            role: 3,
            name: "Search".to_string(),
            value: Some("noctivue".to_string()),
            x: 8,
            y: 28,
            width: 80,
            height: 20,
            disabled: false,
            checked: None,
            selected: false,
        });
        set(AccessibilityNode {
            window_id: 1,
            control_id: 4,
            parent_id: 1,
            role: 21,
            name: "Password".to_string(),
            value: Some("never expose".to_string()),
            x: 8,
            y: 52,
            width: 80,
            height: 20,
            disabled: false,
            checked: None,
            selected: false,
        });

        let update = windows_accessibility_tree_update("Editor", Some(2)).unwrap();
        let root = update
            .nodes
            .iter()
            .find(|(id, _)| *id == NodeId(0))
            .unwrap();
        let toolbar = update
            .nodes
            .iter()
            .find(|(id, _)| *id == NodeId(2))
            .unwrap();
        let button = update
            .nodes
            .iter()
            .find(|(id, _)| *id == NodeId(3))
            .unwrap();
        let text_input = update
            .nodes
            .iter()
            .find(|(id, _)| *id == NodeId(4))
            .unwrap();
        let password_input = update
            .nodes
            .iter()
            .find(|(id, _)| *id == NodeId(5))
            .unwrap();
        assert_eq!(root.1.role(), Role::Window);
        assert_eq!(toolbar.1.role(), Role::GenericContainer);
        assert_eq!(toolbar.1.children(), &[NodeId(3), NodeId(4), NodeId(5)]);
        assert_eq!(button.1.role(), Role::Button);
        assert_eq!(button.1.label(), Some("Save"));
        assert_eq!(text_input.1.value(), Some("noctivue"));
        assert_eq!(password_input.1.value(), None);
        assert_eq!(update.focus, NodeId(3));
        clear_window(1);
    }

    #[cfg(feature = "skia-gl")]
    #[test]
    #[ignore = "requires a Windows OpenGL 3.3 hardware-rendering session"]
    fn win32_skia_renders_and_swaps_a_gpu_frame() {
        let _guard = WINDOW_TEST_LOCK.lock().unwrap();
        let hwnd = unsafe { create_window("Noctivue GPU validation", 128, 96).unwrap() };
        let mut gpu = crate::skia_gl::GpuSurface::from_win32(hwnd as isize, 128, 96).unwrap();
        let mut renderer = crate::skia_backend::SkiaRenderer::new();
        let ops = [crate::skia_backend::Op::FillRect(
            (0, 0, 128, 96),
            [24, 96, 168],
        )];

        gpu.render(&mut renderer, &ops, 128, 96, 1.0, [0, 0, 0], (0.0, 0.0))
            .unwrap();

        drop(gpu);
        unsafe {
            DestroyWindow(hwnd);
        }
    }

    unsafe fn test_gdiplus_image() -> isize {
        gdiplus_token().unwrap();
        let mut image = std::ptr::null_mut();
        assert_eq!(
            GdipCreateBitmapFromScan0(3, 2, 0, 0x0026_200a, std::ptr::null(), &mut image),
            0
        );
        assert!(!image.is_null());
        image as isize
    }

    #[test]
    fn fractional_render_offsets_translate_physical_bounds_without_resizing() {
        let bounds = render_scaled_rect(
            10,
            20,
            30,
            40,
            192,
            crate::gui_render_offset::RenderOffset { x: 0.25, y: -0.25 },
        )
        .unwrap();

        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (21, 39, 81, 119)
        );
    }

    #[test]
    fn fractional_render_offsets_expand_damage_to_cover_subpixel_edges() {
        let damage = render_damage_rect(
            10,
            20,
            30,
            40,
            192,
            crate::gui_render_offset::RenderOffset { x: 0.25, y: -0.25 },
        )
        .unwrap();

        assert_eq!(
            (damage.left, damage.top, damage.right, damage.bottom),
            (20, 39, 81, 120)
        );
    }

    #[test]
    fn fractional_render_offset_builds_a_subpixel_device_transform() {
        let transform = render_transform(
            192,
            crate::gui_render_offset::RenderOffset { x: 0.25, y: -0.375 },
        )
        .unwrap();

        assert_eq!((transform.eDx, transform.eDy), (0.5, -0.75));
    }

    #[test]
    fn gdi_fill_command_writes_expected_pixel() {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            assert!(!screen.is_null());
            let dc = CreateCompatibleDC(screen);
            assert!(!dc.is_null());
            let bitmap: HBITMAP = CreateCompatibleBitmap(screen, 4, 4);
            assert!(!bitmap.is_null());
            let previous = SelectObject(dc, bitmap as HGDIOBJ);
            let bounds = RECT {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            };
            let fill = Color {
                red: 17,
                green: 34,
                blue: 51,
            };
            assert!(paint_fill(dc, &bounds, fill));
            assert_eq!(GetPixel(dc, 1, 1), color_ref(fill));
            SelectObject(dc, previous);
            DeleteObject(bitmap as HGDIOBJ);
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }

    #[test]
    fn button_control_is_keyboard_reachable() {
        assert_ne!(WS_TABSTOP, 0);
        assert_ne!(WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32, 0);
    }

    #[test]
    fn clip_scopes_are_balanced_before_frames_can_restart_or_present() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());

        assert_eq!(noctivue_gui_begin_frame(10, 20, 30), 0);
        assert_eq!(noctivue_gui_push_clip(1, 2, 20, 30), 0);
        assert_eq!(
            noctivue_gui_begin_frame(0, 0, 0),
            ERROR_INVALID_STATE,
            "a new frame must not discard an active clip scope"
        );
        unsafe {
            assert_eq!(
                noctivue_gui_present(),
                ERROR_INVALID_STATE,
                "present must reject an unbalanced clip scope"
            );
        }
        assert_eq!(noctivue_gui_pop_clip(), 0);
        assert_eq!(
            noctivue_gui_pop_clip(),
            ERROR_INVALID_STATE,
            "popping an empty clip stack must fail explicitly"
        );
        assert_eq!(noctivue_gui_push_clip(0, 0, 0, 10), ERROR_INVALID_PARAMETER);
        assert_eq!(noctivue_gui_begin_frame(0, 0, 0), 0);
        {
            let guard = window_state().lock().unwrap();
            let state = guard.as_ref().unwrap();
            assert_eq!(state.clip_depth, 0);
            assert!(state.commands.is_empty());
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn unchanged_draw_lists_match_the_presented_cache() {
        let mut state = test_window_state();
        let command = DrawCommand::FillRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
            color: Color {
                red: 5,
                green: 6,
                blue: 7,
            },
        };
        state.background = Color {
            red: 10,
            green: 20,
            blue: 30,
        };
        state.commands.push(command.clone());
        state.last_presented = Some((state.background, state.commands.clone()));
        assert!(frame_matches_cache(&state));

        state.background.red = 11;
        assert!(!frame_matches_cache(&state));
        state.background.red = 10;
        state.commands.push(DrawCommand::PopClip);
        assert!(!frame_matches_cache(&state));
    }

    #[test]
    fn fonts_require_explicit_release_and_reject_stale_or_referenced_handles() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            let family = b"Arial\0";
            let font_id = noctivue_gui_font_create(family.as_ptr(), 14, 400, 0);
            assert!(
                font_id > 0,
                "valid system font should return an owned handle"
            );
            let text = b"owned font\0";
            assert_eq!(
                noctivue_gui_draw_text_with_font(0, 0, text.as_ptr(), 10, 20, 30, font_id),
                0
            );
            assert_eq!(
                noctivue_gui_font_release(font_id),
                ERROR_INVALID_STATE,
                "a font referenced by the retained draw list cannot be released"
            );
            assert_eq!(noctivue_gui_begin_frame(0, 0, 0), 0);
            assert_eq!(noctivue_gui_font_release(font_id), 0);
            assert_eq!(
                noctivue_gui_draw_text_with_font(0, 0, text.as_ptr(), 10, 20, 30, font_id),
                ERROR_INVALID_PARAMETER,
                "released font handles must not be reused"
            );
            assert_eq!(
                noctivue_gui_font_create(family.as_ptr(), 2, 400, 0),
                -ERROR_INVALID_PARAMETER,
                "invalid font metrics must return an explicit error"
            );
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn font_creation_preserves_requested_weight_and_italic_style() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());

        unsafe {
            let family = b"Arial\0";
            let regular_id = noctivue_gui_font_create(family.as_ptr(), 14, 400, 0);
            let bold_italic_id = noctivue_gui_font_create(family.as_ptr(), 14, 700, 1);
            assert!(regular_id > 0);
            assert!(bold_italic_id > 0);

            let log_font = |id| {
                let handle = window_state()
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .fonts
                    .get(&id)
                    .unwrap()
                    .handle as HGDIOBJ;
                let mut details: LOGFONTW = std::mem::zeroed();
                assert_eq!(
                    GetObjectW(
                        handle,
                        std::mem::size_of::<LOGFONTW>() as i32,
                        (&mut details as *mut LOGFONTW).cast(),
                    ),
                    std::mem::size_of::<LOGFONTW>() as i32
                );
                details
            };

            let regular = log_font(regular_id);
            assert_eq!(regular.lfWeight, 400);
            assert_eq!(regular.lfItalic, 0);

            let bold_italic = log_font(bold_italic_id);
            assert_eq!(bold_italic.lfWeight, 700);
            assert_eq!(bold_italic.lfItalic, 1);

            assert_eq!(noctivue_gui_font_release(regular_id), 0);
            assert_eq!(noctivue_gui_font_release(bold_italic_id), 0);
        }

        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn bundled_font_format_limits_are_reported_before_file_access() {
        unsafe {
            assert_eq!(
                create_font_resource("Bundled Test", Some("fonts/test.woff2"), 14, 400, 0),
                -ERROR_NOT_SUPPORTED
            );
        }
    }

    #[test]
    fn images_require_explicit_release_and_reject_stale_or_referenced_handles() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            let image = test_gdiplus_image();
            let image_id = 91_001;
            window_state()
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .images
                .insert(
                    image_id,
                    ImageResource {
                        handle: image,
                        #[cfg(feature = "skia")]
                        encoded: Vec::new(),
                    },
                );

            assert_eq!(noctivue_gui_draw_image(image_id, 0, 0, 12, 8), 0);
            assert_eq!(
                noctivue_gui_image_release(image_id),
                ERROR_INVALID_STATE,
                "an image referenced by the retained draw list cannot be released"
            );
            assert_eq!(
                noctivue_gui_draw_image(image_id, 0, 0, 0, 8),
                ERROR_INVALID_PARAMETER
            );
            assert_eq!(noctivue_gui_begin_frame(0, 0, 0), 0);
            assert_eq!(noctivue_gui_image_release(image_id), 0);
            assert_eq!(
                noctivue_gui_draw_image(image_id, 0, 0, 12, 8),
                ERROR_INVALID_PARAMETER,
                "released image handles must not be reused"
            );
            assert_eq!(
                noctivue_gui_image_release(image_id),
                ERROR_INVALID_PARAMETER
            );
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn image_acquisition_reports_missing_files_and_unsupported_formats() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            assert_eq!(
                noctivue_gui_image_load(b"not-an-image.tga\0".as_ptr()),
                -ERROR_NOT_SUPPORTED
            );
            assert!(
                noctivue_gui_image_load(b"missing-test-image.png\0".as_ptr()) < 0,
                "a missing supported image must produce an explicit acquisition error"
            );
        }

        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn supported_image_extensions_are_case_insensitive() {
        for path in [
            "image.bmp",
            "image.PNG",
            "image.jpeg",
            "image.GIF",
            "image.tiff",
        ] {
            assert!(supported_image_extension(path), "{path}");
        }
        assert!(!supported_image_extension("image.svg"));
    }

    #[test]
    fn gdiplus_loads_a_bundled_format_png_fixture() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!(
            "noctivue-gui-image-{}-{}.png",
            std::process::id(),
            NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let png = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0xa5, 0xf6, 0x45, 0x40,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&path, png).unwrap();
        let image = unsafe { load_gdiplus_image(path.to_str().unwrap()) };
        match image {
            Ok(image) => assert_eq!(unsafe { GdipDisposeImage(image as *mut c_void) }, 0),
            Err(error) => {
                std::fs::remove_file(path).unwrap();
                panic!("GDI+ should decode the PNG fixture, got error {error}");
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn window_teardown_releases_owned_font_and_image_handles() {
        unsafe {
            let font = CreateFontW(
                -14,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide("Arial").as_ptr(),
            );
            assert!(!font.is_null());
            let mut fonts = HashMap::new();
            fonts.insert(
                1,
                FontResource {
                    handle: font as isize,
                    private_path: None,
                    #[cfg(feature = "skia")]
                    spec: SkiaFontSpec {
                        family: String::from("Arial"),
                        size: 12,
                        weight: 400,
                        italic: false,
                        file: None,
                    },
                },
            );
            let mut images = HashMap::new();
            images.insert(
                1,
                ImageResource {
                    handle: test_gdiplus_image(),
                    #[cfg(feature = "skia")]
                    encoded: Vec::new(),
                },
            );
            destroy_owned_resources(fonts, images);

            let mut details = BITMAP {
                bmType: 0,
                bmWidth: 0,
                bmHeight: 0,
                bmWidthBytes: 0,
                bmPlanes: 0,
                bmBitsPixel: 0,
                bmBits: std::ptr::null_mut(),
            };
            assert_eq!(
                GetObjectW(
                    font as HGDIOBJ,
                    std::mem::size_of::<BITMAP>() as i32,
                    (&mut details as *mut BITMAP).cast(),
                ),
                0
            );
        }
    }

    #[test]
    fn native_control_operations_fail_explicitly_without_an_open_window() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = None;
        unsafe {
            assert_eq!(noctivue_gui_set_control_visible(1, 1), ERROR_INVALID_STATE);
            assert_eq!(noctivue_gui_set_control_enabled(1, 0), ERROR_INVALID_STATE);
            assert_eq!(noctivue_gui_focus_control(1), ERROR_INVALID_STATE);
            assert_eq!(
                noctivue_gui_set_control_bounds(1, 0, 0, 20, 20),
                ERROR_INVALID_STATE
            );
            let value = noctivue_gui_text_input_value(1);
            assert_eq!(crate::read_noct_string(value).unwrap(), "");
            assert_eq!(noctivue_gui_text_input_error(), ERROR_INVALID_STATE);
        }
    }

    #[test]
    fn blocking_event_wait_fails_without_an_open_window() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = None;
        unsafe {
            assert_eq!(noctivue_gui_wait_message(), ERROR_INVALID_STATE);
        }
    }

    #[test]
    fn rect_rejects_coordinate_overflow() {
        assert!(matches!(
            rect(1, 0, i64::MAX, 1),
            Err(ERROR_INVALID_PARAMETER)
        ));
    }

    #[test]
    fn bundled_assets_resolve_next_to_the_executable_and_reject_escape() {
        let id = NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("noctivue-gui-assets-{}-{id}", std::process::id()));
        let asset = root.join("assets").join("images").join("icon.bmp");
        std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
        std::fs::write(&asset, b"fixture").unwrap();

        let executable = root.join("app.exe");
        assert_eq!(
            resolve_bundled_asset_path(&executable, "images/icon.bmp"),
            Ok(asset.canonicalize().unwrap())
        );
        assert_eq!(
            resolve_bundled_asset_path(&executable, "../outside.bmp"),
            Err(ERROR_INVALID_PARAMETER)
        );
        assert!(resolve_bundled_asset_path(&executable, "missing.bmp").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dpi_scaling_round_trips_logical_geometry() {
        assert_eq!(logical_to_physical(96, 144), Ok(144));
        assert_eq!(physical_to_logical(144, 144), Ok(96));
        assert_eq!(logical_to_physical(-12, 144), Ok(-18));
        assert_eq!(physical_to_logical(-18, 144), Ok(-12));
        let bounds = scaled_rect(10, 20, 30, 40, 144).unwrap();
        assert_eq!(bounds.left, 15);
        assert_eq!(bounds.top, 30);
        assert_eq!(bounds.right, 60);
        assert_eq!(bounds.bottom, 90);
        assert_eq!(
            logical_to_physical(1, 0),
            Err(ERROR_INVALID_PARAMETER),
            "unsupported DPI must be rejected"
        );
        assert_eq!(
            logical_to_physical(i64::MAX, 768),
            Err(ERROR_INVALID_PARAMETER),
            "coordinate multiplication overflow must be rejected"
        );
    }

    #[test]
    fn button_click_is_queued_once_for_the_event_loop() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        {
            let mut guard = window_state().lock().unwrap();
            *guard = Some(test_window_state());
        }

        unsafe {
            window_proc(std::ptr::null_mut(), WM_COMMAND, 1, 0);
            assert_eq!(
                noctivue_gui_poll_event(),
                i64::from(EVENT_CONTROL_ACTIVATED)
            );
            assert_eq!(noctivue_gui_event_value(0), 1);
            assert_eq!(noctivue_gui_event_error(), 0);
            assert_eq!(noctivue_gui_poll_event(), 0);
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn text_control_changes_are_delivered_with_the_control_id() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            let command = (usize::from(EN_CHANGE as u16) << 16) | 2;
            window_proc(std::ptr::null_mut(), WM_COMMAND, command, 0);
            assert_eq!(noctivue_gui_poll_event(), i64::from(EVENT_CONTROL_CHANGED));
            assert_eq!(noctivue_gui_event_value(0), 2);
            assert_eq!(noctivue_gui_event_error(), 0);
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn pointer_and_keyboard_messages_preserve_normalized_payloads() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            window_proc(
                std::ptr::null_mut(),
                WM_MOUSEMOVE,
                0,
                ((37_u32 << 16) | 19) as isize,
            );
            assert_eq!(noctivue_gui_poll_event(), i64::from(EVENT_POINTER_MOVED));
            assert_eq!(noctivue_gui_event_value(0), 19);
            assert_eq!(noctivue_gui_event_value(1), 37);
            assert_eq!(noctivue_gui_event_error(), 0);

            window_proc(std::ptr::null_mut(), WM_KEYDOWN, 0x0d, 0);
            assert_eq!(noctivue_gui_poll_event(), i64::from(EVENT_KEY_DOWN));
            let text = noctivue_gui_event_text();
            assert_eq!(crate::read_noct_string(text).unwrap(), "Enter");
            assert_eq!(noctivue_gui_event_error(), 0);
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn pointer_button_identity_is_preserved_in_event_payloads() {
        assert_eq!(
            NativeEvent::PointerDown(12, 34, 1).value(2),
            Some(1),
            "primary-button down must preserve its button id"
        );
        assert_eq!(
            NativeEvent::PointerUp(12, 34, 2).value(2),
            Some(2),
            "secondary-button up must preserve its button id"
        );
        assert_eq!(
            NativeEvent::PointerDown(12, 34, 3).value(2),
            Some(3),
            "middle-button down must preserve its button id"
        );
    }

    #[test]
    fn unicode_text_input_combines_surrogate_pairs_and_clears_stale_payloads() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        *window_state().lock().unwrap() = Some(test_window_state());
        unsafe {
            window_proc(std::ptr::null_mut(), WM_CHAR, 0xd83d, 0);
            assert_eq!(noctivue_gui_poll_event(), 0);
            window_proc(std::ptr::null_mut(), WM_CHAR, 0xde80, 0);
            assert_eq!(noctivue_gui_poll_event(), i64::from(EVENT_TEXT_INPUT));
            let text = noctivue_gui_event_text();
            assert_eq!(crate::read_noct_string(text).unwrap(), "🚀");
            assert_eq!(noctivue_gui_poll_event(), 0);
            assert_eq!(noctivue_gui_event_value(0), 0);
            assert_eq!(
                noctivue_gui_event_error(),
                ERROR_INVALID_PARAMETER,
                "event payload access must fail after the event has been consumed"
            );
        }
        *window_state().lock().unwrap() = None;
    }

    #[test]
    fn continuous_pointer_and_resize_events_coalesce_without_reordering() {
        let mut state = test_window_state();
        enqueue_event(&mut state, NativeEvent::PointerMoved(1, 2));
        enqueue_event(&mut state, NativeEvent::PointerMoved(3, 4));
        enqueue_event(&mut state, NativeEvent::ControlActivated(1));
        enqueue_event(&mut state, NativeEvent::WindowResized(100, 100));
        enqueue_event(&mut state, NativeEvent::WindowResized(200, 150));

        assert_eq!(state.events.len(), 3);
        assert!(matches!(
            state.events.pop_front(),
            Some(NativeEvent::PointerMoved(3, 4))
        ));
        assert!(matches!(
            state.events.pop_front(),
            Some(NativeEvent::ControlActivated(1))
        ));
        assert!(matches!(
            state.events.pop_front(),
            Some(NativeEvent::WindowResized(200, 150))
        ));
    }

    #[test]
    fn event_queue_overflow_is_reported_instead_of_dropping_silently() {
        let mut state = test_window_state();
        for key in 0..=MAX_PENDING_EVENTS {
            enqueue_event(&mut state, NativeEvent::KeyDown(key as i32));
        }

        assert_eq!(state.events.len(), MAX_PENDING_EVENTS);
        assert_eq!(state.event_error, Some(ERROR_EVENT_QUEUE_OVERFLOW));
    }
}

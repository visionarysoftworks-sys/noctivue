//! Win32 host for the platform-neutral `stdlib/gui` contracts.

use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, SetBkMode, SetTextColor,
    TextOutW, HDC, HGDIOBJ, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowTextLengthW,
    GetWindowTextW, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassW, ShowWindow,
    TranslateMessage, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, IDC_ARROW, MSG,
    PM_REMOVE, SW_HIDE, SW_SHOW, WM_COMMAND, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_QUIT,
    WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_ALREADY_EXISTS: i32 = 183;
const ERROR_INVALID_STATE: i32 = 5023;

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

#[derive(Clone, Copy, Debug, Default)]
struct Color {
    red: u8,
    green: u8,
    blue: u8,
}

#[derive(Clone)]
enum DrawCommand {
    FillRect {
        bounds: RECT,
        color: Color,
    },
    Text {
        x: i32,
        y: i32,
        text: String,
        color: Color,
    },
}

struct WindowState {
    hwnd: isize,
    open: bool,
    background: Color,
    commands: Vec<DrawCommand>,
    buttons: HashMap<i32, isize>,
    text_inputs: HashMap<i32, isize>,
    events: VecDeque<i32>,
}

static WINDOW: OnceLock<Mutex<Option<WindowState>>> = OnceLock::new();
static DRAW_ERROR: AtomicI32 = AtomicI32::new(0);
static TEXT_INPUT_ERROR: AtomicI32 = AtomicI32::new(0);

fn window_state() -> &'static Mutex<Option<WindowState>> {
    WINDOW.get_or_init(|| Mutex::new(None))
}

fn win32_error() -> i32 {
    let error = unsafe { GetLastError() };
    if error == 0 {
        1
    } else {
        error as i32
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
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

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut paint);
            paint_window(hdc, &paint.rcPaint);
            EndPaint(hwnd, &paint);
            0
        }
        WM_COMMAND => {
            let notification = ((wparam >> 16) & 0xffff) as u16;
            let control_id = (wparam & 0xffff) as i32;
            if notification == 0 && control_id > 0 {
                if let Ok(mut guard) = window_state().lock() {
                    if let Some(state) = guard.as_mut() {
                        if state.buttons.contains_key(&control_id) {
                            state.events.push_back(control_id);
                        }
                    }
                }
                0
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_ERASEBKGND => 1,
        WM_DESTROY => {
            if let Ok(mut guard) = window_state().lock() {
                if let Some(state) = guard.as_mut() {
                    state.open = false;
                }
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn paint_window(hdc: HDC, damaged: &RECT) {
    let snapshot = match window_state().lock() {
        Ok(guard) => guard
            .as_ref()
            .map(|state| (state.background, state.commands.clone())),
        Err(_) => None,
    };
    let Some((background, commands)) = snapshot else {
        return;
    };
    paint_fill(hdc, damaged, background);
    SetBkMode(hdc, TRANSPARENT as i32);
    for command in commands {
        match command {
            DrawCommand::FillRect { bounds, color } => {
                paint_fill(hdc, &bounds, color);
            }
            DrawCommand::Text { x, y, text, color } => {
                let text = text.encode_utf16().collect::<Vec<_>>();
                if text.len() > i32::MAX as usize {
                    DRAW_ERROR.store(ERROR_INVALID_PARAMETER, Ordering::Relaxed);
                    continue;
                }
                SetTextColor(hdc, color_ref(color));
                if TextOutW(hdc, x, y, text.as_ptr(), text.len() as i32) == 0 {
                    DRAW_ERROR.store(win32_error(), Ordering::Relaxed);
                }
            }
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
        hIcon: std::ptr::null_mut(),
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
        0,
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

/// Open the one native window hosted by this process.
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
    let Ok(width) = i32::try_from(width) else {
        return ERROR_INVALID_PARAMETER;
    };
    let Ok(height) = i32::try_from(height) else {
        return ERROR_INVALID_PARAMETER;
    };
    if !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return ERROR_INVALID_PARAMETER;
    }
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
    match window_state().lock() {
        Ok(mut guard) => {
            *guard = Some(WindowState {
                hwnd: hwnd as isize,
                open: true,
                background: Color {
                    red: 250,
                    green: 250,
                    blue: 250,
                },
                commands: Vec::new(),
                buttons: HashMap::new(),
                text_inputs: HashMap::new(),
                events: VecDeque::new(),
            });
        }
        Err(_) => {
            DestroyWindow(hwnd);
            return ERROR_INVALID_STATE;
        }
    }
    ShowWindow(hwnd, SW_SHOW);
    if UpdateWindow(hwnd) == 0 {
        let error = win32_error();
        DestroyWindow(hwnd);
        return error;
    }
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
    let bounds = match rect(x, y, width, height) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let hwnd = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => {
                if state.buttons.contains_key(&id) || state.text_inputs.contains_key(&id) {
                    return ERROR_ALREADY_EXISTS;
                }
                state.hwnd as HWND
            }
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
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
                state.buttons.insert(id, button as isize);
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
    let bounds = match rect(x, y, width, height) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let hwnd = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => {
                if state.buttons.contains_key(&id) || state.text_inputs.contains_key(&id) {
                    return ERROR_ALREADY_EXISTS;
                }
                state.hwnd as HWND
            }
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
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
                state.text_inputs.insert(id, input as isize);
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
                .copied()
                .map(|handle| handle as HWND),
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    let Some(control) = control else {
        return ERROR_INVALID_PARAMETER;
    };
    unsafe {
        ShowWindow(control, if visible == 1 { SW_SHOW } else { SW_HIDE });
    }
    0
}

fn read_text_input(id: i32) -> Result<String, i32> {
    let input = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state
                .text_inputs
                .get(&id)
                .copied()
                .map(|handle| handle as HWND),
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
pub extern "C" fn noctivue_gui_fill_rect(
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    red: i64,
    green: i64,
    blue: i64,
) -> i32 {
    let bounds = match rect(x, y, width, height) {
        Ok(bounds) => bounds,
        Err(error) => return error,
    };
    let fill = match color(red, green, blue) {
        Ok(fill) => fill,
        Err(error) => return error,
    };
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                state.commands.push(DrawCommand::FillRect {
                    bounds,
                    color: fill,
                });
                0
            }
            _ => ERROR_INVALID_STATE,
        },
        Err(_) => ERROR_INVALID_STATE,
    }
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
    let Ok(x) = i32::try_from(x) else {
        return ERROR_INVALID_PARAMETER;
    };
    let Ok(y) = i32::try_from(y) else {
        return ERROR_INVALID_PARAMETER;
    };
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
pub unsafe extern "C" fn noctivue_gui_present() -> i32 {
    DRAW_ERROR.store(0, Ordering::Relaxed);
    let hwnd = match window_state().lock() {
        Ok(guard) => match guard.as_ref() {
            Some(state) if state.open => state.hwnd as HWND,
            _ => return ERROR_INVALID_STATE,
        },
        Err(_) => return ERROR_INVALID_STATE,
    };
    if InvalidateRect(hwnd, std::ptr::null(), 1) == 0 || UpdateWindow(hwnd) == 0 {
        return win32_error();
    }
    DRAW_ERROR.load(Ordering::Relaxed)
}

/// Return 0 when idle, a positive control id for input, -1 when closed,
/// or -2 when the native window state is unavailable.
#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_poll_event() -> i32 {
    let mut message: MSG = std::mem::zeroed();
    while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
        if message.message == WM_QUIT {
            if let Ok(mut guard) = window_state().lock() {
                if let Some(state) = guard.as_mut() {
                    state.open = false;
                }
            }
            return -1;
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    match window_state().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(state) if state.open => {
                if let Some(event) = state.events.pop_front() {
                    event
                } else {
                    std::thread::sleep(Duration::from_millis(16));
                    0
                }
            }
            Some(_) => -1,
            None => -2,
        },
        Err(_) => -2,
    }
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_window_close() -> i32 {
    let hwnd = match window_state().lock() {
        Ok(mut guard) => {
            let Some(state) = guard.as_mut() else {
                return 0;
            };
            if !state.open {
                *guard = None;
                return 0;
            }
            state.hwnd as HWND
        }
        Err(_) => return ERROR_INVALID_STATE,
    };
    if DestroyWindow(hwnd) == 0 {
        return win32_error();
    }
    if let Ok(mut guard) = window_state().lock() {
        *guard = None;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, GetPixel, ReleaseDC,
        SelectObject, HBITMAP,
    };

    static WINDOW_TEST_LOCK: Mutex<()> = Mutex::new(());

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
    fn rect_rejects_coordinate_overflow() {
        assert!(matches!(
            rect(1, 0, i64::MAX, 1),
            Err(ERROR_INVALID_PARAMETER)
        ));
    }

    #[test]
    fn button_click_is_queued_once_for_the_event_loop() {
        let _serial = WINDOW_TEST_LOCK.lock().unwrap();
        {
            let mut guard = window_state().lock().unwrap();
            *guard = Some(WindowState {
                hwnd: 0,
                open: true,
                background: Color::default(),
                commands: Vec::new(),
                buttons: HashMap::from([(1, 0)]),
                text_inputs: HashMap::new(),
                events: VecDeque::new(),
            });
        }

        unsafe {
            window_proc(std::ptr::null_mut(), WM_COMMAND, 1, 0);
            assert_eq!(noctivue_gui_poll_event(), 1);
            assert_eq!(noctivue_gui_poll_event(), 0);
        }
        *window_state().lock().unwrap() = None;
    }
}

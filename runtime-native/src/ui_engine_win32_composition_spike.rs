use std::fs;
use std::io::Write;
use std::mem;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, CreateRectRgn, DeleteDC, DeleteObject, GetDC,
    GetDIBits, ReleaseDC, SelectObject, SetWindowRgn, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetWindow, GetWindowRect, LoadCursorW, PeekMessageW, RegisterClassW, SetForegroundWindow,
    SetWindowPos, ShowWindow, TranslateMessage, BS_PUSHBUTTON, CS_HREDRAW, CS_OWNDC, CS_VREDRAW,
    CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, GW_CHILD, GW_HWNDNEXT,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, WM_DPICHANGED, WM_ERASEBKGND, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, hdc: windows_sys::Win32::Graphics::Gdi::HDC, flags: u32) -> i32;
}

const WIDTH: i32 = 520;
const HEIGHT: i32 = 360;
const SURFACE_WIDTH: u32 = 250;
const SURFACE_HEIGHT: u32 = 160;
const CUSTOM_CLASS: &str = "NoctivueUiEngineCompositionSpike";
const PARENT_CLASS: &str = "NoctivueUiEngineCompositionParent";

unsafe extern "system" fn parent_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_DPICHANGED {
        let dpi = (wparam as u32) & 0xffff;
        if dpi >= 48 && dpi <= 768 && lparam != 0 {
            let suggested = unsafe { &*(lparam as *const RECT) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            };
            return 0;
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

unsafe extern "system" fn custom_surface_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_ERASEBKGND {
        1
    } else {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn register_window_class(
    name: &[u16],
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    style: u32,
) {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        assert!(
            !instance.is_null(),
            "GetModuleHandleW failed: {}",
            GetLastError()
        );
        let class = WNDCLASSW {
            style,
            lpfnWndProc: Some(proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            assert_eq!(
                GetLastError(),
                1410,
                "RegisterClassW failed: {}",
                GetLastError()
            );
        }
    }
}

unsafe fn create_child(
    parent: HWND,
    class: &[u16],
    text: &[u16],
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: usize,
) -> HWND {
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    eprintln!(
        "composition spike: creating child class={}",
        String::from_utf16_lossy(class)
    );
    let text = if text.is_empty() {
        std::ptr::null()
    } else {
        text.as_ptr()
    };
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text,
            style,
            x,
            y,
            width,
            height,
            parent,
            id as _,
            instance,
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null(), "CreateWindowExW failed: {}", unsafe {
        GetLastError()
    });
    eprintln!("composition spike: child created hwnd={hwnd:?}");
    hwnd
}

fn assert_z_order(parent: HWND, expected: &[HWND]) {
    unsafe {
        let mut current = GetWindow(parent, GW_CHILD);
        let mut actual = Vec::new();
        while !current.is_null() {
            actual.push(current);
            current = GetWindow(current, GW_HWNDNEXT);
        }
        for expected_hwnd in expected {
            assert!(
                actual.contains(expected_hwnd),
                "expected HWND {expected_hwnd:?} missing from sibling chain {actual:?}"
            );
        }
        assert_eq!(
            &actual[..expected.len()],
            expected,
            "unexpected Win32 sibling z-order: actual={actual:?}"
        );
    }
}

fn child_from_client(parent: HWND, x: i32, y: i32) -> HWND {
    unsafe {
        ChildWindowFromPointEx(
            parent,
            POINT { x, y },
            CWP_SKIPDISABLED | CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT,
        )
    }
}

fn pump_messages_for(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        unsafe {
            let mut message: MSG = mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn screenshot(parent: HWND, filename: &str) -> PathBuf {
    unsafe {
        let mut rect: RECT = mem::zeroed();
        assert_eq!(GetWindowRect(parent, &mut rect), 1);
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let screen = GetDC(std::ptr::null_mut());
        assert!(!screen.is_null());
        let memory = CreateCompatibleDC(screen);
        assert!(!memory.is_null());
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        assert!(!bitmap.is_null());
        let old_bitmap = SelectObject(memory, bitmap as HGDIOBJ);
        assert_eq!(
            PrintWindow(parent, memory, 0),
            1,
            "PrintWindow could not capture the composition window"
        );
        SelectObject(memory, old_bitmap);

        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: (width * height * 4) as u32,
            ..mem::zeroed()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        assert_eq!(
            GetDIBits(
                memory,
                bitmap,
                0,
                height as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            ),
            height,
            "could not read captured pixels"
        );

        let image_bytes = 54 + pixels.len();
        let mut bmp = Vec::with_capacity(image_bytes);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(image_bytes as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&width.to_le_bytes());
        bmp.extend_from_slice(&(-height).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 16]);
        bmp.extend_from_slice(&pixels);

        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);

        let path = std::env::temp_dir().join(filename);
        fs::write(&path, bmp).expect("write composition screenshot");
        path
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop and hardware OpenGL"]
fn win32_skia_child_surface_interleaves_with_native_controls() {
    use crate::skia_backend::{Op, SkiaRenderer};

    unsafe {
        assert_ne!(
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2),
            0,
            "per-monitor DPI v2 awareness is required"
        );
        let parent_class = wide(PARENT_CLASS);
        let custom_class = wide(CUSTOM_CLASS);
        register_window_class(&parent_class, parent_window_proc, CS_HREDRAW | CS_VREDRAW);
        register_window_class(
            &custom_class,
            custom_surface_proc,
            CS_HREDRAW | CS_VREDRAW | CS_OWNDC,
        );
        eprintln!("composition spike: classes registered");
        let title = wide("Noctivue UI engine composition spike");
        let instance = GetModuleHandleW(std::ptr::null());
        let parent = CreateWindowExW(
            0,
            parent_class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            80,
            80,
            WIDTH,
            HEIGHT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        assert!(
            !parent.is_null(),
            "CreateWindowExW failed: {}",
            GetLastError()
        );
        eprintln!("composition spike: parent created");
        let dpi = GetDpiForWindow(parent);
        assert!(
            (48..=768).contains(&dpi),
            "invalid parent DPI returned: {dpi}"
        );
        let scale = f64::from(dpi) / 96.0;

        let bottom_label = wide("Native button behind Skia");
        let bottom_button = create_child(
            parent,
            &wide("BUTTON"),
            &bottom_label,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS | BS_PUSHBUTTON as u32,
            75,
            110,
            300,
            48,
            101,
        );
        let custom_surface = create_child(
            parent,
            &custom_class,
            &[],
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            125,
            83,
            250,
            160,
            102,
        );
        let top_label = wide("Native button above Skia");
        let top_button = create_child(
            parent,
            &wide("BUTTON"),
            &top_label,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS | BS_PUSHBUTTON as u32,
            175,
            205,
            300,
            48,
            103,
        );
        eprintln!("composition spike: native siblings created");
        assert_eq!(
            SetWindowPos(
                top_button,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_eq!(
            SetWindowPos(
                custom_surface,
                top_button,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_z_order(parent, &[top_button, custom_surface, bottom_button]);
        assert_eq!(
            SetWindowPos(
                parent,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );

        let mut gpu = crate::skia_gl::GpuSurface::from_win32(
            custom_surface as isize,
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
        )
        .unwrap_or_else(|error| panic!("custom child GPU surface initialization failed: {error}"));
        eprintln!("composition spike: child GPU surface initialized");
        let mut renderer = SkiaRenderer::new();
        let ops = [Op::FillRect(
            (0, 0, i64::from(SURFACE_WIDTH), i64::from(SURFACE_HEIGHT)),
            [220, 42, 70],
        )];

        ShowWindow(parent, SW_SHOW);
        SetForegroundWindow(parent);
        UpdateWindow(parent);
        eprintln!("composition spike: parent shown");
        gpu.render(
            &mut renderer,
            &ops,
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            scale,
            [32, 48, 64],
            (0.0, 0.0),
        )
        .unwrap();
        eprintln!("composition spike: first frame submitted");
        pump_messages_for(Duration::from_millis(250));

        assert_eq!(
            SetWindowPos(
                custom_surface,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_z_order(parent, &[custom_surface, top_button, bottom_button]);
        assert_eq!(child_from_client(parent, 200, 130), custom_surface);
        gpu.render(
            &mut renderer,
            &ops,
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            scale,
            [32, 48, 64],
            (0.0, 0.0),
        )
        .unwrap();
        pump_messages_for(Duration::from_millis(250));
        let top_screenshot = screenshot(parent, "noctivue-win32-custom-over-native.bmp");

        assert_eq!(
            SetWindowPos(
                bottom_button,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_eq!(
            SetWindowPos(
                top_button,
                bottom_button,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_z_order(parent, &[bottom_button, top_button, custom_surface]);
        assert_eq!(child_from_client(parent, 200, 130), bottom_button);
        pump_messages_for(Duration::from_millis(250));
        let bottom_screenshot = screenshot(parent, "noctivue-win32-native-over-custom.bmp");

        assert_eq!(
            SetWindowPos(
                top_button,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_eq!(
            SetWindowPos(
                custom_surface,
                top_button,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            ),
            1
        );
        assert_z_order(parent, &[top_button, custom_surface, bottom_button]);
        assert_eq!(child_from_client(parent, 200, 220), top_button);

        ShowWindow(parent, SW_SHOW);
        SetFocus(top_button);
        assert_eq!(GetFocus(), top_button, "native button must receive focus");
        gpu.render(
            &mut renderer,
            &ops,
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            scale,
            [32, 48, 64],
            (0.0, 0.0),
        )
        .unwrap();
        pump_messages_for(Duration::from_millis(250));
        let interleaved_screenshot = screenshot(parent, "noctivue-win32-native-custom-native.bmp");

        let clip = CreateRectRgn(0, 0, 125, 160);
        assert!(!clip.is_null(), "CreateRectRgn failed: {}", GetLastError());
        assert_eq!(SetWindowRgn(custom_surface, clip, 1), 1);
        assert_eq!(child_from_client(parent, 150, 130), custom_surface);
        assert_eq!(child_from_client(parent, 300, 130), bottom_button);
        pump_messages_for(Duration::from_millis(250));
        let clipped_screenshot = screenshot(parent, "noctivue-win32-clipped-surface.bmp");

        assert_eq!(SetWindowRgn(custom_surface, std::ptr::null_mut(), 1), 1);
        assert_eq!(
            SetWindowPos(
                custom_surface,
                std::ptr::null_mut(),
                125,
                83,
                200,
                120,
                SWP_NOACTIVATE,
            ),
            1
        );
        gpu.render(
            &mut renderer,
            &ops,
            200,
            120,
            scale,
            [32, 48, 64],
            (0.0, 0.0),
        )
        .unwrap();
        pump_messages_for(Duration::from_millis(250));
        let resized_screenshot = screenshot(parent, "noctivue-win32-resized-surface.bmp");

        println!(
            "Custom-over-native screenshot: {}",
            top_screenshot.display()
        );
        println!(
            "Native-over-custom screenshot: {}",
            bottom_screenshot.display()
        );
        println!(
            "Interleaved sibling screenshot: {}",
            interleaved_screenshot.display()
        );
        println!("Clipped child screenshot: {}", clipped_screenshot.display());
        println!("Resized child screenshot: {}", resized_screenshot.display());
        println!(
            "Win32 composition trace: child z-order verified in both directions; \
             sibling interleave, hit-testing, native focus, rectangular clip, \
             and resized WGL surface verified; parent DPI={dpi} ({scale:.2}x); \
             transforms: native HWND islands are axis-aligned and not transformable; \
             custom surface={custom_surface:?}; native controls=2",
        );
        if let Ok(seconds) = std::env::var("NOCT_UI_ENGINE_UIA_PROBE_SECS") {
            let seconds = seconds
                .parse::<u64>()
                .expect("NOCT_UI_ENGINE_UIA_PROBE_SECS must be an integer");
            println!(
                "UI Automation probe handles: parent={parent:?}, \
                 bottom_button={bottom_button:?}, custom_surface={custom_surface:?}, \
                 top_button={top_button:?}"
            );
            std::io::stdout().flush().expect("flush UIA probe handles");
            pump_messages_for(Duration::from_secs(seconds));
        }

        drop(gpu);
        SetWindowPos(
            parent,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        DestroyWindow(parent);
    }
}

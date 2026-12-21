//! Windows system tray icon + context menu for the GPUI app.
//!
//! GPUI has no tray API, so this module owns a tiny hidden message window on a
//! dedicated thread with its own `GetMessage` loop. Menu clicks are forwarded
//! to the GPUI foreground task through the existing `UiEvent` channel.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;

use async_channel::Sender;
use gpui_kit::Window;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    ExtractAssociatedIconW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, IsIconic, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, ShowWindow, TrackPopupMenu,
    TranslateMessage, MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::config;
use crate::i18n;
use crate::services::{TrayAction, UiEvent};

const TRAY_ICON_ID: u32 = 1;
const WM_TRAYICON: u32 = WM_APP + 1;
const WM_TRAY_EXIT: u32 = WM_APP + 2;
/// MAKEINTRESOURCEW(32512) = IDI_APPLICATION fallback.
const IDI_APPLICATION: usize = 32512;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static SENDER: OnceLock<Sender<UiEvent>> = OnceLock::new();

fn wide(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn main_hwnd() -> HWND {
    MAIN_HWND.load(Ordering::SeqCst) as HWND
}

/// Remember the HWND of the GPUI main window so the tray can hide/show it.
pub fn set_main_window(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window) {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            MAIN_HWND.store(win32.hwnd.get(), Ordering::SeqCst);
        }
    }
}

/// Hide the main window without closing it (keeps the GPUI view alive).
pub fn hide_main_window() {
    let hwnd = main_hwnd();
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Restore and focus the main window.
pub fn show_main_window() {
    let hwnd = main_hwnd();
    if hwnd.is_null() {
        return;
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

/// Start the tray thread. Idempotent; only the first call launches it.
pub fn start(tx: Sender<UiEvent>) {
    let _ = SENDER.set(tx);
    if TRAY_HWND.load(Ordering::SeqCst) != 0 {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("fgh-tray".to_string())
        .spawn(|| unsafe { tray_thread() });
}

/// Ask the tray thread to remove the icon and exit its loop.
pub fn shutdown() {
    let hwnd = TRAY_HWND.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_TRAY_EXIT, 0, 0);
        }
    }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn tray_thread() {
    let hinstance = GetModuleHandleW(std::ptr::null());
    let class_name = wide("FghTrayWindow");

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    RegisterClassExW(&wc);

    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class_name.as_ptr(),
        class_name.as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return;
    }
    TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);

    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut exe_wide = wide(&exe_path);
    let mut icon_index: u16 = 0;
    let mut icon = ExtractAssociatedIconW(hinstance, exe_wide.as_mut_ptr(), &mut icon_index);
    if icon.is_null() {
        icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION as *const u16);
    }

    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = icon;
    let tip: Vec<u16> = "Fetch Github Hosts".encode_utf16().collect();
    for (slot, ch) in nid.szTip.iter_mut().zip(tip.iter()) {
        *slot = *ch;
    }
    Shell_NotifyIconW(NIM_ADD, &nid);

    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let lang = config::load_config().lang;
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let items: [(u32, &str); 8] = [
        (1, "tray.show"),
        (2, "tray.startClient"),
        (3, "tray.stopClient"),
        (4, "tray.startServer"),
        (5, "tray.stopServer"),
        (6, "tray.flushDns"),
        (7, "tray.cleanHosts"),
        (8, "tray.quit"),
    ];
    for (id, key) in items {
        let label = wide(&i18n::translate(&lang, key, None));
        AppendMenuW(menu, MF_STRING, id as usize, label.as_ptr());
    }

    let mut point: POINT = std::mem::zeroed();
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let selected = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        point.x,
        point.y,
        0,
        hwnd,
        std::ptr::null(),
    ) as u32;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    let action = match selected {
        1 => {
            show_main_window();
            return;
        }
        2 => TrayAction::StartClient,
        3 => TrayAction::StopClient,
        4 => TrayAction::StartServer,
        5 => TrayAction::StopServer,
        6 => TrayAction::FlushDns,
        7 => TrayAction::CleanHosts,
        8 => TrayAction::Quit,
        _ => return,
    };

    if let Some(tx) = SENDER.get() {
        let _ = tx.send_blocking(UiEvent::Tray(action));
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let event = (lparam as usize & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_main_window(),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_TRAY_EXIT => {
            remove_tray_icon(hwnd);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

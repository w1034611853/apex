pub fn bring_forward(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::SetForegroundWindow};
        let _ = unsafe { SetForegroundWindow(HWND(hwnd.0 as *mut _)) };
    }
    #[cfg(not(windows))]
    let _ = window;
}

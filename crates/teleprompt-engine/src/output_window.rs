use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use teleprompt_ipc::DisplayInfo;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassExW, SetCursor, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW,
    CS_VREDRAW, HCURSOR, HWND_NOTOPMOST, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_SETCURSOR, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);

pub fn take_display_changed() -> bool {
    DISPLAY_CHANGED.swap(false, Ordering::SeqCst)
}

unsafe extern "system" fn output_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            // Hide unwanted mouse cursor on the teleprompter output
            SetCursor(HCURSOR::default());
            LRESULT(1)
        }
        WM_DISPLAYCHANGE => {
            DISPLAY_CHANGED.store(true, Ordering::SeqCst);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct OutputWindow {
    pub hwnd: HWND,
    class_registered: Arc<AtomicBool>,
}

impl OutputWindow {
    pub fn create(display: &DisplayInfo, always_on_top: bool) -> Result<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let class_name = w!("TelePromptPPT_DesviewOutput");

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(output_wnd_proc),
                hInstance: hinstance.into(),
                hbrBackground: HBRUSH::default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            // RegisterClassExW is idempotent if already registered (returns 0 with ERROR_CLASS_ALREADY_EXISTS)
            let _ = RegisterClassExW(&wc);

            let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if always_on_top {
                ex_style |= WS_EX_TOPMOST;
            }

            let w = (display.bounds_right - display.bounds_left).max(1);
            let h = (display.bounds_bottom - display.bounds_top).max(1);

            let hwnd = CreateWindowExW(
                ex_style,
                class_name,
                w!("TelePrompt PPT Output"),
                WS_POPUP,
                display.bounds_left,
                display.bounds_top,
                w,
                h,
                None,
                None,
                hinstance,
                None,
            )
            .context("Failed to create DESVIEW output window")?;

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            Ok(Self {
                hwnd,
                class_registered: Arc::new(AtomicBool::new(true)),
            })
        }
    }

    pub fn reposition(&self, display: &DisplayInfo, always_on_top: bool) -> Result<()> {
        unsafe {
            let w = (display.bounds_right - display.bounds_left).max(1);
            let h = (display.bounds_bottom - display.bounds_top).max(1);
            let insert_after = if always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                self.hwnd,
                insert_after,
                display.bounds_left,
                display.bounds_top,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn pump_messages(&self) {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, self.hwnd, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for OutputWindow {
    fn drop(&mut self) {
        if self.class_registered.load(Ordering::Relaxed) && !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

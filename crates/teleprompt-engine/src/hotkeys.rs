use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use teleprompt_ipc::KeyBindings;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetWindowTextW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    NextSlide,
    PreviousSlide,
    FirstSlide,
    LastSlide,
    ToggleBlackScreen,
    ExitPresentation,
}

struct HookShared {
    enabled: AtomicBool,
    bindings: Mutex<KeyBindings>,
    pressed_vks: Mutex<HashSet<u32>>,
    last_trigger: Mutex<Option<(HotkeyAction, Instant)>>,
    tx: mpsc::Sender<HotkeyAction>,
}

static HOOK_SHARED: Mutex<Option<Arc<HookShared>>> = Mutex::new(None);

unsafe fn is_powerpoint_slideshow_foreground() -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return false;
    }
    let mut cls = [0u16; 128];
    let cls_len = GetClassNameW(fg, &mut cls);
    if cls_len > 0 {
        let cls_name = String::from_utf16_lossy(&cls[..cls_len as usize]);
        if cls_name == "screenClass" {
            return true;
        }
    }
    let mut title = [0u16; 256];
    let title_len = GetWindowTextW(fg, &mut title);
    if title_len > 0 {
        let t = String::from_utf16_lossy(&title[..title_len as usize]);
        if t.contains("PowerPoint Slide Show") {
            return true;
        }
    }
    false
}

unsafe extern "system" fn ll_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let vk = kb.vkCode;
        let msg = wparam.0 as u32;

        if msg == WM_KEYUP || msg == WM_SYSKEYUP {
            if let Ok(guard) = HOOK_SHARED.lock() {
                if let Some(shared) = guard.as_ref() {
                    if let Ok(mut pressed) = shared.pressed_vks.lock() {
                        pressed.remove(&vk);
                    }
                }
            }
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        }

        if msg == WM_KEYDOWN {
            if let Ok(guard) = HOOK_SHARED.lock() {
                if let Some(shared) = guard.as_ref() {
                    if shared.enabled.load(Ordering::Relaxed) {
                        // Ignore key auto-repeats while key is held down
                        let newly_pressed = shared
                            .pressed_vks
                            .lock()
                            .map(|mut p| p.insert(vk))
                            .unwrap_or(true);
                        if newly_pressed {
                            if let Ok(b) = shared.bindings.lock() {
                                let action = if b.next_slide.contains(&vk) {
                                    Some(HotkeyAction::NextSlide)
                                } else if b.previous_slide.contains(&vk) {
                                    Some(HotkeyAction::PreviousSlide)
                                } else if b.first_slide.contains(&vk) {
                                    Some(HotkeyAction::FirstSlide)
                                } else if b.last_slide.contains(&vk) {
                                    Some(HotkeyAction::LastSlide)
                                } else if b.black_screen.contains(&vk) {
                                    Some(HotkeyAction::ToggleBlackScreen)
                                } else if b.exit_presentation.contains(&vk) {
                                    Some(HotkeyAction::ExitPresentation)
                                } else {
                                    None
                                };
                                if let Some(act) = action {
                                    // Avoid double-triggering when PowerPoint's own slideshow window has focus
                                    let skip_for_ppt = is_powerpoint_slideshow_foreground()
                                        && !matches!(act, HotkeyAction::ToggleBlackScreen);
                                    if !skip_for_ppt {
                                        let allow = shared
                                            .last_trigger
                                            .lock()
                                            .map(|mut lt| {
                                                let now = Instant::now();
                                                let ok = match *lt {
                                                    Some((prev_act, t))
                                                        if prev_act == act
                                                            && now.duration_since(t)
                                                                < Duration::from_millis(180) =>
                                                    {
                                                        false
                                                    }
                                                    _ => true,
                                                };
                                                if ok {
                                                    *lt = Some((act, now));
                                                }
                                                ok
                                            })
                                            .unwrap_or(true);
                                        if allow {
                                            let _ = shared.tx.send(act);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

pub struct GlobalHotkeyManager {
    shared: Arc<HookShared>,
    thread_id: u32,
}

impl GlobalHotkeyManager {
    pub fn spawn() -> (Self, mpsc::Receiver<HotkeyAction>) {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(HookShared {
            enabled: AtomicBool::new(false),
            bindings: Mutex::new(KeyBindings::default()),
            pressed_vks: Mutex::new(HashSet::new()),
            last_trigger: Mutex::new(None),
            tx,
        });

        if let Ok(mut g) = HOOK_SHARED.lock() {
            *g = Some(shared.clone());
        }

        let (tid_tx, tid_rx) = mpsc::channel();
        thread::spawn(move || unsafe {
            let tid = windows::Win32::System::Threading::GetCurrentThreadId();
            let _ = tid_tx.send(tid);
            let hook = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(ll_keyboard_proc),
                HINSTANCE::default(),
                0,
            );
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Ok(h) = hook {
                let _ = UnhookWindowsHookEx(h);
            }
        });

        let thread_id = tid_rx.recv().unwrap_or(0);
        (Self { shared, thread_id }, rx)
    }

    pub fn configure(&self, enabled: bool, bindings: KeyBindings) {
        self.shared.enabled.store(enabled, Ordering::SeqCst);
        if let Ok(mut b) = self.shared.bindings.lock() {
            *b = bindings;
        }
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

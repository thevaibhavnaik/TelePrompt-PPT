use anyhow::{Context, Result};
use std::path::Path;
use std::sync::{mpsc, Mutex};
use std::thread;
use teleprompt_ipc::{DisplayInfo, PresentationMode, RunningPresentationInfo};
use windows::core::{BSTR, GUID, PCWSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
use windows::Win32::System::Com::{
    CLSIDFromProgID, CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO,
};
use windows::Win32::System::Ole::{GetActiveObject, DISPID_PROPERTYPUT};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, FindWindowW, GetWindowTextW, IsWindow, IsWindowVisible,
    MoveWindow, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};

const MSO_TRUE: i32 = -1;
const MSO_FALSE: i32 = 0;
const PP_SHOW_TYPE_SPEAKER: i32 = 1;
const PP_SHOW_TYPE_WINDOW: i32 = 2;
const PP_SLIDE_SHOW_MANUAL_ADVANCE: i32 = 1;

const RPC_E_CALL_REJECTED: i32 = 0x80010001u32 as i32;
const RPC_E_SERVERCALL_RETRYLATER: i32 = 0x8001010Au32 as i32;
const RPC_S_SERVER_UNAVAILABLE: i32 = 0x800706BAu32 as i32;
const RPC_E_DISCONNECTED: i32 = 0x80010108u32 as i32;

fn is_transient_com_busy(hr: windows::core::HRESULT) -> bool {
    hr.0 == RPC_E_CALL_REJECTED || hr.0 == RPC_E_SERVERCALL_RETRYLATER
}

fn is_dead_com_server(hr: windows::core::HRESULT) -> bool {
    hr.0 == RPC_S_SERVER_UNAVAILABLE || hr.0 == RPC_E_DISCONNECTED
}

unsafe extern "system" fn enum_slideshow_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd).as_bool() {
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.contains("PowerPoint Slide Show") {
                *(lparam.0 as *mut isize) = hwnd.0 as isize;
                return BOOL(0);
            }
        }
    }
    TRUE
}

fn find_slideshow_hwnd_fallback() -> isize {
    unsafe {
        if let Ok(found) = FindWindowW(windows::core::w!("screenClass"), None) {
            if !found.0.is_null() {
                return found.0 as isize;
            }
        }
        let mut hwnd_out: isize = 0;
        let _ = EnumWindows(Some(enum_slideshow_proc), LPARAM(&mut hwnd_out as *mut isize as isize));
        hwnd_out
    }
}

pub fn detect_powerpoint_exe() -> Option<String> {
    unsafe {
        let subkey = windows::core::w!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\POWERPNT.EXE"
        );
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut buf_len = (buf.len() * 2) as u32;
        let res = RegQueryValueExW(
            hkey,
            PCWSTR::null(),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut buf_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && buf_len >= 2 {
            let char_len = (buf_len as usize / 2).min(buf.len());
            let end = buf[..char_len]
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(char_len);
            let path = String::from_utf16_lossy(&buf[..end]);
            if !path.is_empty() && Path::new(&path).exists() {
                return Some(path);
            }
        }
        None
    }
}

fn make_variant_i4(val: i32) -> VARIANT {
    VARIANT::from(val)
}

fn make_variant_bstr(s: &str) -> VARIANT {
    VARIANT::from(BSTR::from(s))
}

fn variant_to_i32(v: &VARIANT) -> Option<i32> {
    i32::try_from(v)
        .ok()
        .or_else(|| bool::try_from(v).ok().map(|b| if b { 1 } else { 0 }))
}

fn variant_to_isize(v: &VARIANT) -> Option<isize> {
    i64::try_from(v)
        .ok()
        .map(|n| n as isize)
        .or_else(|| i32::try_from(v).ok().map(|n| n as isize))
        .or_else(|| u64::try_from(v).ok().map(|n| n as isize))
        .or_else(|| u32::try_from(v).ok().map(|n| n as isize))
}

fn variant_to_string(v: &VARIANT) -> Option<String> {
    BSTR::try_from(v).ok().map(|b| b.to_string())
}

fn variant_to_dispatch(v: &VARIANT) -> Option<IDispatch> {
    IDispatch::try_from(v).ok()
}

struct ComDispatch(IDispatch);

impl ComDispatch {
    fn dispid(&self, name: &str) -> Result<i32> {
        unsafe {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let ptr = PCWSTR(wide.as_ptr());
            let mut dispid = 0i32;
            for attempt in 0..10 {
                match self
                    .0
                    .GetIDsOfNames(&GUID::zeroed(), &ptr, 1, 0x0409, &mut dispid)
                {
                    Ok(()) => return Ok(dispid),
                    Err(e) if is_transient_com_busy(e.code()) && attempt < 9 => {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        continue;
                    }
                    Err(e) => {
                        return Err(e)
                            .with_context(|| format!("COM GetIDsOfNames failed for '{}'", name));
                    }
                }
            }
            unreachable!()
        }
    }

    fn get(&self, name: &str) -> Result<VARIANT> {
        let dispid = self.dispid(name)?;
        unsafe {
            for attempt in 0..8 {
                let dp = DISPPARAMS::default();
                let mut result = VARIANT::default();
                let mut excep = EXCEPINFO::default();
                let mut arg_err = 0u32;
                let res = self.0.Invoke(
                    dispid,
                    &GUID::zeroed(),
                    0x0409,
                    DISPATCH_PROPERTYGET,
                    &dp,
                    Some(&mut result),
                    Some(&mut excep),
                    Some(&mut arg_err),
                );
                match res {
                    Ok(()) => return Ok(result),
                    Err(e) if is_transient_com_busy(e.code()) && attempt < 7 => {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        continue;
                    }
                    Err(e) => {
                        return Err(e).with_context(|| format_com_err("get", name, &excep));
                    }
                }
            }
            unreachable!()
        }
    }

    fn get_dispatch(&self, name: &str) -> Result<ComDispatch> {
        let v = self.get(name)?;
        let disp = variant_to_dispatch(&v)
            .with_context(|| format!("Property '{}' did not return IDispatch", name))?;
        Ok(ComDispatch(disp))
    }

    fn put_i4(&self, name: &str, val: i32) -> Result<()> {
        let dispid = self.dispid(name)?;
        unsafe {
            for attempt in 0..8 {
                let mut arg = make_variant_i4(val);
                let mut named_arg = DISPID_PROPERTYPUT;
                let dp = DISPPARAMS {
                    rgvarg: &mut arg,
                    rgdispidNamedArgs: &mut named_arg,
                    cArgs: 1,
                    cNamedArgs: 1,
                };
                let mut excep = EXCEPINFO::default();
                let mut arg_err = 0u32;
                let res = self.0.Invoke(
                    dispid,
                    &GUID::zeroed(),
                    0x0409,
                    DISPATCH_PROPERTYPUT,
                    &dp,
                    None,
                    Some(&mut excep),
                    Some(&mut arg_err),
                );
                match res {
                    Ok(()) => return Ok(()),
                    Err(e) if is_transient_com_busy(e.code()) && attempt < 7 => {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        continue;
                    }
                    Err(e) => {
                        return Err(e).with_context(|| format_com_err("put", name, &excep));
                    }
                }
            }
            unreachable!()
        }
    }

    /// Invokes a method with arguments in natural left-to-right order.
    fn call(&self, name: &str, mut args_ltr: Vec<VARIANT>) -> Result<VARIANT> {
        let dispid = self.dispid(name)?;
        args_ltr.reverse(); // IDispatch expects arguments in reverse order
        unsafe {
            for attempt in 0..8 {
                let dp = DISPPARAMS {
                    rgvarg: if args_ltr.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        args_ltr.as_mut_ptr()
                    },
                    rgdispidNamedArgs: std::ptr::null_mut(),
                    cArgs: args_ltr.len() as u32,
                    cNamedArgs: 0,
                };
                let mut result = VARIANT::default();
                let mut excep = EXCEPINFO::default();
                let mut arg_err = 0u32;
                let res = self.0.Invoke(
                    dispid,
                    &GUID::zeroed(),
                    0x0409,
                    DISPATCH_METHOD,
                    &dp,
                    Some(&mut result),
                    Some(&mut excep),
                    Some(&mut arg_err),
                );
                match res {
                    Ok(()) => return Ok(result),
                    Err(e) if is_transient_com_busy(e.code()) && attempt < 7 => {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        continue;
                    }
                    Err(e) => {
                        return Err(e).with_context(|| format_com_err("call", name, &excep));
                    }
                }
            }
            unreachable!()
        }
    }

    fn call_dispatch(&self, name: &str, args_ltr: Vec<VARIANT>) -> Result<ComDispatch> {
        let v = self.call(name, args_ltr)?;
        let disp = variant_to_dispatch(&v)
            .with_context(|| format!("Method '{}' did not return IDispatch", name))?;
        Ok(ComDispatch(disp))
    }

    fn get_i32(&self, name: &str) -> Result<i32> {
        let v = self.get(name)?;
        variant_to_i32(&v)
            .with_context(|| format!("Property '{}' did not return i32", name))
    }

    fn get_isize(&self, name: &str) -> Result<isize> {
        let v = self.get(name)?;
        variant_to_isize(&v)
            .with_context(|| format!("Property '{}' did not return integer/HWND", name))
    }

    fn get_string(&self, name: &str) -> Result<String> {
        let v = self.get(name)?;
        variant_to_string(&v)
            .with_context(|| format!("Property '{}' did not return BSTR", name))
    }
}

fn format_com_err(op: &str, name: &str, excep: &EXCEPINFO) -> String {
    let desc = excep.bstrDescription.to_string();
    if !desc.is_empty() {
        format!("PowerPoint COM {} '{}' failed: {}", op, name, desc)
    } else {
        format!("PowerPoint COM {} '{}' failed (scode=0x{:08X})", op, name, excep.scode)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SlideShowState {
    pub connected: bool,
    pub presentation_loaded: bool,
    pub presentation_path: Option<String>,
    pub presentation_name: Option<String>,
    pub slideshow_running: bool,
    pub slideshow_hwnd: Option<isize>,
    pub current_slide: u32,
    pub total_slides: u32,
}

enum PptCmd {
    ListOpen(mpsc::Sender<Result<Vec<RunningPresentationInfo>>>),
    Open {
        path: String,
        attach_running: bool,
        presentation_name: Option<String>,
        read_only: bool,
        reply: mpsc::Sender<Result<SlideShowState>>,
    },
    StartSlideshow {
        mode: PresentationMode,
        target_display: Option<DisplayInfo>,
        visible_source_window: bool,
        reply: mpsc::Sender<Result<SlideShowState>>,
    },
    StopSlideshow(mpsc::Sender<Result<SlideShowState>>),
    NextSlide(mpsc::Sender<Result<SlideShowState>>),
    PreviousSlide(mpsc::Sender<Result<SlideShowState>>),
    FirstSlide(mpsc::Sender<Result<SlideShowState>>),
    LastSlide(mpsc::Sender<Result<SlideShowState>>),
    JumpToSlide {
        slide: u32,
        reply: mpsc::Sender<Result<SlideShowState>>,
    },
    PollState(mpsc::Sender<SlideShowState>),
    Shutdown(mpsc::Sender<()>),
}

pub struct PowerPointController {
    tx: mpsc::Sender<PptCmd>,
    last_state: Mutex<SlideShowState>,
    _thread: thread::JoinHandle<()>,
}

impl PowerPointController {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<PptCmd>();
        let thread = thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let mut sta = PptStaState::default();
            loop {
                // Pump COM/Win32 STA messages
                unsafe {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                match rx.recv_timeout(std::time::Duration::from_millis(25)) {
                    Ok(cmd) => match cmd {
                        PptCmd::ListOpen(reply) => {
                            let _ = reply.send(sta.list_open_presentations());
                        }
                        PptCmd::Open {
                            path,
                            attach_running,
                            presentation_name,
                            read_only,
                            reply,
                        } => {
                            let _ = reply.send(sta.open_presentation(
                                &path,
                                attach_running,
                                presentation_name.as_deref(),
                                read_only,
                            ));
                        }
                        PptCmd::StartSlideshow {
                            mode,
                            target_display,
                            visible_source_window,
                            reply,
                        } => {
                            let _ = reply.send(sta.start_slideshow(
                                mode,
                                target_display.as_ref(),
                                visible_source_window,
                            ));
                        }
                        PptCmd::StopSlideshow(reply) => {
                            let _ = reply.send(sta.stop_slideshow());
                        }
                        PptCmd::NextSlide(reply) => {
                            let _ = reply.send(sta.navigate("Next", None));
                        }
                        PptCmd::PreviousSlide(reply) => {
                            let _ = reply.send(sta.navigate("Previous", None));
                        }
                        PptCmd::FirstSlide(reply) => {
                            let _ = reply.send(sta.navigate("First", None));
                        }
                        PptCmd::LastSlide(reply) => {
                            let _ = reply.send(sta.navigate("Last", None));
                        }
                        PptCmd::JumpToSlide { slide, reply } => {
                            let _ = reply.send(sta.navigate("GotoSlide", Some(slide)));
                        }
                        PptCmd::PollState(reply) => {
                            let _ = reply.send(sta.snapshot());
                        }
                        PptCmd::Shutdown(reply) => {
                            sta.cleanup();
                            let _ = reply.send(());
                            break;
                        }
                    },
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        sta.cleanup();
                        break;
                    }
                }
            }
            unsafe {
                CoUninitialize();
            }
        });

        Self {
            tx,
            last_state: Mutex::new(SlideShowState::default()),
            _thread: thread,
        }
    }

    fn cache_state(&self, res: Result<SlideShowState>) -> Result<SlideShowState> {
        if let Ok(ref s) = res {
            if let Ok(mut g) = self.last_state.lock() {
                *g = s.clone();
            }
        }
        res
    }

    pub fn list_open_presentations(&self) -> Result<Vec<RunningPresentationInfo>> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::ListOpen(reply))?;
        rx.recv()?
    }

    pub fn open_presentation(
        &self,
        path: String,
        attach_running: bool,
        presentation_name: Option<String>,
        read_only: bool,
    ) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::Open {
            path,
            attach_running,
            presentation_name,
            read_only,
            reply,
        })?;
        self.cache_state(rx.recv()?)
    }

    pub fn start_slideshow(
        &self,
        mode: PresentationMode,
        target_display: Option<DisplayInfo>,
        visible_source_window: bool,
    ) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::StartSlideshow {
            mode,
            target_display,
            visible_source_window,
            reply,
        })?;
        self.cache_state(rx.recv()?)
    }

    pub fn stop_slideshow(&self) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::StopSlideshow(reply))?;
        self.cache_state(rx.recv()?)
    }

    pub fn next_slide(&self) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::NextSlide(reply))?;
        self.cache_state(rx.recv()?)
    }

    pub fn previous_slide(&self) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::PreviousSlide(reply))?;
        self.cache_state(rx.recv()?)
    }

    pub fn first_slide(&self) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::FirstSlide(reply))?;
        self.cache_state(rx.recv()?)
    }

    pub fn last_slide(&self) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::LastSlide(reply))?;
        self.cache_state(rx.recv()?)
    }

    pub fn jump_to_slide(&self, slide: u32) -> Result<SlideShowState> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(PptCmd::JumpToSlide { slide, reply })?;
        self.cache_state(rx.recv()?)
    }

    pub fn poll_state(&self) -> SlideShowState {
        let (reply, rx) = mpsc::channel();
        if self.tx.send(PptCmd::PollState(reply)).is_ok() {
            if let Ok(s) = rx.recv_timeout(std::time::Duration::from_millis(800)) {
                if let Ok(mut g) = self.last_state.lock() {
                    *g = s.clone();
                }
                return s;
            }
        }
        self.last_state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn shutdown(&self) {
        let (reply, rx) = mpsc::channel();
        if self.tx.send(PptCmd::Shutdown(reply)).is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
        }
    }
}

#[derive(Default)]
struct PptStaState {
    app: Option<ComDispatch>,
    owned_app: bool,
    presentation: Option<ComDispatch>,
    owned_presentation: bool,
    slideshow_window: Option<ComDispatch>,
    slideshow_hwnd: Option<isize>,
    presentation_path: Option<String>,
    presentation_name: Option<String>,
}

impl PptStaState {
    fn get_clsid() -> Result<GUID> {
        unsafe {
            CLSIDFromProgID(windows::core::w!("PowerPoint.Application"))
                .context("Microsoft PowerPoint COM ProgID is not registered on this computer.")
        }
    }

    fn connect_existing(&self) -> Result<ComDispatch> {
        let clsid = Self::get_clsid()?;
        unsafe {
            let mut unk = None;
            GetActiveObject(&clsid, None, &mut unk)
                .context("No active Microsoft PowerPoint session is currently running.")?;
            let unk = unk.context("GetActiveObject returned null")?;
            let disp: IDispatch = windows::core::Interface::cast(&unk)?;
            Ok(ComDispatch(disp))
        }
    }

    fn create_dedicated(&mut self) -> Result<ComDispatch> {
        let clsid = Self::get_clsid()?;
        unsafe {
            let disp: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
                .context("Failed to launch Microsoft PowerPoint via COM.")?;
            let app = ComDispatch(disp);
            // PowerPoint requires Visible = msoTrue to open windows/slideshows reliably
            let _ = app.put_i4("Visible", MSO_TRUE);
            Ok(app)
        }
    }

    fn list_open_presentations(&self) -> Result<Vec<RunningPresentationInfo>> {
        let app = self.connect_existing()?;
        let presentations = app.get_dispatch("Presentations")?;
        let count = presentations.get_i32("Count").unwrap_or(0);
        let mut out = Vec::new();
        for i in 1..=count {
            if let Ok(pres) = presentations.call_dispatch("Item", vec![make_variant_i4(i)]) {
                let name = pres.get_string("Name").unwrap_or_default();
                let full_name = pres.get_string("FullName").unwrap_or_default();
                let slides_count = pres
                    .get_dispatch("Slides")
                    .and_then(|s| s.get_i32("Count"))
                    .unwrap_or(0)
                    .max(0) as u32;
                out.push(RunningPresentationInfo {
                    name,
                    full_name,
                    slides_count,
                });
            }
        }
        Ok(out)
    }

    fn open_presentation(
        &mut self,
        path: &str,
        attach_running: bool,
        presentation_name: Option<&str>,
        read_only: bool,
    ) -> Result<SlideShowState> {
        // Close previously owned presentation if any
        self.close_current_presentation();

        if attach_running {
            let app = self.connect_existing()?;
            let presentations = app.get_dispatch("Presentations")?;
            let count = presentations.get_i32("Count").unwrap_or(0);
            let mut target: Option<ComDispatch> = None;

            for i in 1..=count {
                if let Ok(pres) = presentations.call_dispatch("Item", vec![make_variant_i4(i)]) {
                    let name = pres.get_string("Name").unwrap_or_default();
                    let full = pres.get_string("FullName").unwrap_or_default();
                    let matches = presentation_name
                        .map(|n| n.eq_ignore_ascii_case(&name) || n.eq_ignore_ascii_case(&full))
                        .unwrap_or_else(|| path.eq_ignore_ascii_case(&full));
                    if matches {
                        target = Some(pres);
                        break;
                    }
                }
            }

            let pres = target.context("Selected presentation is no longer open in PowerPoint.")?;
            let full = pres.get_string("FullName").unwrap_or_else(|_| path.to_string());
            let name = pres.get_string("Name").unwrap_or_default();
            self.app = Some(app);
            self.owned_app = false;
            self.presentation = Some(pres);
            self.owned_presentation = false;
            self.presentation_path = Some(full);
            self.presentation_name = Some(name);
            return Ok(self.snapshot());
        }

        // Dedicated application-managed PowerPoint session
        if self.app.is_none() || !self.owned_app {
            let app = self.create_dedicated()?;
            self.app = Some(app);
            self.owned_app = true;
        }
        let app = self.app.as_ref().unwrap();
        let presentations = app.get_dispatch("Presentations")?;

        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_template = matches!(ext.as_str(), "pot" | "potx" | "potm");

        // Presentations.Open(FileName, ReadOnly, Untitled, WithWindow)
        let ro_flag = if read_only { MSO_TRUE } else { MSO_FALSE };
        let untitled_flag = if is_template { MSO_TRUE } else { MSO_FALSE };
        let pres = presentations
            .call_dispatch(
                "Open",
                vec![
                    make_variant_bstr(path),
                    make_variant_i4(ro_flag),
                    make_variant_i4(untitled_flag),
                    make_variant_i4(MSO_TRUE),
                ],
            )
            .with_context(|| {
                format!(
                    "Could not open '{}'. Check if the file is password-protected, in Protected View, or unsupported.",
                    path
                )
            })?;

        let name = pres
            .get_string("Name")
            .unwrap_or_else(|_| Path::new(path).file_name().unwrap_or_default().to_string_lossy().to_string());

        self.presentation = Some(pres);
        self.owned_presentation = true;
        self.presentation_path = Some(path.to_string());
        self.presentation_name = Some(name);

        if self.is_in_protected_view()
            && self
                .presentation
                .as_ref()
                .and_then(|p| p.get_dispatch("SlideShowSettings").ok())
                .is_none()
        {
            anyhow::bail!(
                "PowerPoint opened '{}' in Protected View (common for files from Downloads). Click 'Enable Editing' in the PowerPoint window and then click Start Presentation, or unblock the file in Windows File Properties.",
                path
            );
        }

        Ok(self.snapshot())
    }

    fn is_in_protected_view(&self) -> bool {
        self.app
            .as_ref()
            .and_then(|a| a.get_dispatch("ProtectedViewWindows").ok())
            .and_then(|pv| pv.get_i32("Count").ok())
            .map(|c| c > 0)
            .unwrap_or(false)
    }

    fn rebind_presentation_if_needed(&mut self) {
        let needs_rebind = self
            .presentation
            .as_ref()
            .map(|p| p.get_dispatch("SlideShowSettings").is_err())
            .unwrap_or(false);
        if !needs_rebind {
            return;
        }
        let Some(app) = &self.app else { return };
        let Ok(presentations) = app.get_dispatch("Presentations") else { return };
        let count = presentations.get_i32("Count").unwrap_or(0);
        for i in 1..=count {
            if let Ok(p) = presentations.call_dispatch("Item", vec![make_variant_i4(i)]) {
                let name = p.get_string("Name").unwrap_or_default();
                let full = p.get_string("FullName").unwrap_or_default();
                let matches = self
                    .presentation_name
                    .as_deref()
                    .map(|n| n.eq_ignore_ascii_case(&name))
                    .unwrap_or(false)
                    || self
                        .presentation_path
                        .as_deref()
                        .map(|fp| fp.eq_ignore_ascii_case(&full))
                        .unwrap_or(false)
                    || count == 1;
                if matches && p.get_dispatch("SlideShowSettings").is_ok() {
                    self.presentation = Some(p);
                    return;
                }
            }
        }
    }

    fn start_slideshow(
        &mut self,
        mode: PresentationMode,
        target_display: Option<&DisplayInfo>,
        visible_source_window: bool,
    ) -> Result<SlideShowState> {
        self.rebind_presentation_if_needed();

        if self.presentation.is_none() {
            anyhow::bail!("No presentation is currently loaded.");
        }

        // Stop existing slideshow if running
        let _ = self.stop_slideshow();

        let pres = self.presentation.as_ref().unwrap();

        let settings = match pres.get_dispatch("SlideShowSettings") {
            Ok(s) => s,
            Err(e) => {
                if self.is_in_protected_view() {
                    anyhow::bail!(
                        "This presentation is in Microsoft PowerPoint Protected View. Click 'Enable Editing' in the PowerPoint window, then click Start Presentation again (or unblock the file in Windows File Properties)."
                    );
                }
                return Err(e);
            }
        };
        match mode {
            PresentationMode::SoftwareMirror => {
                settings.put_i4("ShowType", PP_SHOW_TYPE_WINDOW)?;
                // Keep presenter view off so PowerPoint doesn't spawn extra windows
                let _ = settings.put_i4("ShowPresenterView", MSO_FALSE);
            }
            PresentationMode::NativePowerPoint => {
                settings.put_i4("ShowType", PP_SHOW_TYPE_SPEAKER)?;
            }
        }
        // Prevent automatic slide timings from skipping slides without explicit user Next clicks
        let _ = settings.put_i4("AdvanceMode", PP_SLIDE_SHOW_MANUAL_ADVANCE);

        let ssw = settings.call_dispatch("Run", vec![])?;
        let mut hwnd_val = ssw.get_isize("HWND").unwrap_or(0);
        if hwnd_val == 0 {
            for _ in 0..15 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                hwnd_val = ssw.get_isize("HWND").unwrap_or(0);
                if hwnd_val == 0 {
                    hwnd_val = find_slideshow_hwnd_fallback();
                }
                if hwnd_val != 0 {
                    break;
                }
            }
        }
        tracing::info!("PowerPoint slideshow started; resolved HWND=0x{:X}", hwnd_val);

        if mode == PresentationMode::SoftwareMirror && hwnd_val != 0 {
            let hwnd = HWND(hwnd_val as *mut _);
            if visible_source_window {
                // Keep source window at a clean 1280x720 on primary area so WGC captures crisp frames
                unsafe {
                    let _ = MoveWindow(hwnd, 40, 40, 1280, 720, true);
                }
            }
        } else if mode == PresentationMode::NativePowerPoint && hwnd_val != 0 {
            if let Some(disp) = target_display {
                let hwnd = HWND(hwnd_val as *mut _);
                let w = (disp.bounds_right - disp.bounds_left).max(1);
                let h = (disp.bounds_bottom - disp.bounds_top).max(1);
                unsafe {
                    let _ = MoveWindow(hwnd, disp.bounds_left, disp.bounds_top, w, h, true);
                }
            }
        }

        self.slideshow_window = Some(ssw);
        self.slideshow_hwnd = if hwnd_val != 0 { Some(hwnd_val) } else { None };
        Ok(self.snapshot())
    }

    fn stop_slideshow(&mut self) -> Result<SlideShowState> {
        self.slideshow_hwnd = None;
        if let Some(ssw) = self.slideshow_window.take() {
            if let Ok(view) = ssw.get_dispatch("View") {
                let _ = view.call("Exit", vec![]);
            }
        }
        Ok(self.snapshot())
    }

    fn navigate(&mut self, method: &str, slide: Option<u32>) -> Result<SlideShowState> {
        let ssw = self
            .slideshow_window
            .as_ref()
            .context("Slideshow is not currently running.")?;
        let view = ssw
            .get_dispatch("View")
            .context("Slideshow view is unavailable (slideshow may have ended).")?;
        if let Some(s) = slide {
            let _ = view.call(method, vec![make_variant_i4(s as i32), make_variant_i4(MSO_TRUE)]);
        } else {
            let _ = view.call(method, vec![]);
        }
        Ok(self.snapshot())
    }

    fn snapshot(&mut self) -> SlideShowState {
        let connected = match self.app.as_ref() {
            Some(a) => match a.get_i32("Visible") {
                Ok(_) => true,
                Err(e) => {
                    let is_dead = e
                        .chain()
                        .filter_map(|c| c.downcast_ref::<windows::core::Error>())
                        .any(|we| is_dead_com_server(we.code()));
                    if is_dead {
                        self.app = None;
                        self.presentation = None;
                        self.slideshow_window = None;
                        self.slideshow_hwnd = None;
                        false
                    } else {
                        // PowerPoint may simply be momentarily busy
                        true
                    }
                }
            },
            None => false,
        };

        let mut slides_count_opt = self
            .presentation
            .as_ref()
            .and_then(|p| p.get_dispatch("Slides").ok())
            .and_then(|s| s.get_i32("Count").ok());

        if connected && self.presentation.is_some() && slides_count_opt.is_none() {
            self.rebind_presentation_if_needed();
            slides_count_opt = self
                .presentation
                .as_ref()
                .and_then(|p| p.get_dispatch("Slides").ok())
                .and_then(|s| s.get_i32("Count").ok());
        }

        let total_slides = slides_count_opt.unwrap_or(0).max(0) as u32;

        let mut slideshow_running = false;
        let mut slideshow_hwnd = None;
        let mut current_slide = 0u32;

        if let Some(ssw) = &self.slideshow_window {
            match ssw.get_dispatch("View") {
                Ok(view) => {
                    slideshow_running = true;
                    if let Ok(pos) = view.get_i32("CurrentShowPosition") {
                        current_slide = pos.max(0) as u32;
                    }
                    let mut hwnd = ssw.get_isize("HWND").unwrap_or(0);
                    if hwnd == 0 {
                        if let Some(saved) = self.slideshow_hwnd {
                            if unsafe { IsWindow(HWND(saved as *mut _)).as_bool() } {
                                hwnd = saved;
                            }
                        }
                    }
                    if hwnd == 0 {
                        hwnd = find_slideshow_hwnd_fallback();
                    }
                    if hwnd != 0 {
                        self.slideshow_hwnd = Some(hwnd);
                        slideshow_hwnd = Some(hwnd);
                    }
                }
                Err(e) => {
                    let window_alive = self
                        .slideshow_hwnd
                        .map(|h| unsafe { IsWindow(HWND(h as *mut _)).as_bool() })
                        .unwrap_or(false);
                    let is_busy = e
                        .chain()
                        .filter_map(|c| c.downcast_ref::<windows::core::Error>())
                        .any(|we| is_transient_com_busy(we.code()));
                    if is_busy && window_alive {
                        slideshow_running = true;
                        slideshow_hwnd = self.slideshow_hwnd;
                    } else {
                        tracing::warn!("snapshot(): ssw.View failed: {:#}", e);
                        self.slideshow_window = None;
                        self.slideshow_hwnd = None;
                    }
                }
            }
        }

        SlideShowState {
            connected,
            presentation_loaded: self.presentation.is_some(),
            presentation_path: self.presentation_path.clone(),
            presentation_name: self.presentation_name.clone(),
            slideshow_running,
            slideshow_hwnd,
            current_slide,
            total_slides,
        }
    }

    fn close_current_presentation(&mut self) {
        let _ = self.stop_slideshow();
        if self.owned_presentation {
            if let Some(pres) = self.presentation.take() {
                // Only close if we opened it; Saved=msoTrue prevents prompt on read-only
                let _ = pres.put_i4("Saved", MSO_TRUE);
                let _ = pres.call("Close", vec![]);
            }
        } else {
            self.presentation = None;
        }
        self.presentation_path = None;
        self.presentation_name = None;
    }

    fn cleanup(&mut self) {
        self.close_current_presentation();
        if self.owned_app {
            if let Some(app) = self.app.take() {
                let _ = app.call("Quit", vec![]);
            }
        } else {
            self.app = None;
        }
    }
}

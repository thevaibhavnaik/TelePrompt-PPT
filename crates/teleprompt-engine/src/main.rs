mod capture;
mod d3d_renderer;
mod display;
mod hotkeys;
mod output_window;
mod pipe_server;
mod powerpoint;

use anyhow::Result;
use capture::WindowCapture;
use d3d_renderer::D3dRenderer;
use directories::BaseDirs;
use hotkeys::{GlobalHotkeyManager, HotkeyAction};
use output_window::{take_display_changed, OutputWindow};
use powerpoint::{detect_powerpoint_exe, PowerPointController};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use teleprompt_ipc::{
    DiagnosticsInfo, DisplayInfo, EngineStatus, IpcCommand, IpcResponse, PresentationMode,
    TransformConfig,
};
use tracing::{error, info, warn};
use windows::Win32::Foundation::HWND;

struct RenderShared {
    active: bool,
    mode: PresentationMode,
    target_hwnd: Option<isize>,
    target_display: Option<DisplayInfo>,
    transform: TransformConfig,
    black_screen: bool,
    always_on_top: bool,
    capture_active: bool,
    gpu_renderer_active: bool,
    output_window_active: bool,
    diagnostics: DiagnosticsInfo,
    last_error: Option<String>,
    warnings: Vec<String>,
    recreate_output: bool,
    recreate_capture: bool,
}

impl Default for RenderShared {
    fn default() -> Self {
        Self {
            active: false,
            mode: PresentationMode::SoftwareMirror,
            target_hwnd: None,
            target_display: None,
            transform: TransformConfig::default(),
            black_screen: false,
            always_on_top: true,
            capture_active: false,
            gpu_renderer_active: false,
            output_window_active: false,
            diagnostics: DiagnosticsInfo::default(),
            last_error: None,
            warnings: Vec::new(),
            recreate_output: false,
            recreate_capture: false,
        }
    }
}

struct EngineContext {
    ppt: PowerPointController,
    hotkeys: GlobalHotkeyManager,
    render: Arc<Mutex<RenderShared>>,
    displays: Vec<DisplayInfo>,
    selected_display_id: Option<String>,
    powerpoint_installed: bool,
    powerpoint_path: Option<String>,
    global_hotkeys_enabled: bool,
    start_time: Instant,
}

impl EngineContext {
    fn refresh_displays(&mut self) {
        self.displays = display::enumerate_displays();
        if let Some(sel) = &self.selected_display_id {
            if !self.displays.iter().any(|d| &d.id == sel && d.connected) {
                // Keep selected_display_id remembered, but note disconnection
            }
        } else if let Some(d) = display::find_display(&self.displays, None) {
            self.selected_display_id = Some(d.id.clone());
        }
    }

    fn current_target_display(&self) -> Option<DisplayInfo> {
        display::find_display(&self.displays, self.selected_display_id.as_deref()).cloned()
    }

    fn build_status(&mut self) -> EngineStatus {
        self.refresh_displays();
        let ppt_state = self.ppt.poll_state();
        let r = self.render.lock().unwrap();

        let desview_connected = self
            .displays
            .iter()
            .any(|d| (d.likely_desview || d.is_external) && d.connected);

        let mut diag = r.diagnostics.clone();
        diag.session_uptime_secs = self.start_time.elapsed().as_secs();

        EngineStatus {
            engine_running: true,
            powerpoint_installed: self.powerpoint_installed,
            powerpoint_path: self.powerpoint_path.clone(),
            powerpoint_connected: ppt_state.connected,
            presentation_loaded: ppt_state.presentation_loaded,
            presentation_path: ppt_state.presentation_path,
            presentation_name: ppt_state.presentation_name,
            slideshow_running: ppt_state.slideshow_running,
            capture_active: r.capture_active,
            gpu_renderer_active: r.gpu_renderer_active,
            desview_connected,
            output_window_active: r.output_window_active,
            black_screen: r.black_screen,
            output_always_on_top: r.always_on_top,
            global_hotkeys_enabled: self.global_hotkeys_enabled,
            mode: r.mode,
            current_slide: ppt_state.current_slide,
            total_slides: ppt_state.total_slides,
            selected_display_id: self.selected_display_id.clone(),
            transform: r.transform.clone(),
            displays: self.displays.clone(),
            diagnostics: diag,
            last_error: r.last_error.clone(),
            warnings: r.warnings.clone(),
        }
    }

    fn handle_command(&mut self, cmd: IpcCommand) -> (IpcResponse, bool) {
        match cmd {
            IpcCommand::Ping | IpcCommand::GetStatus => {
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "OK".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::EnumerateDisplays => {
                self.refresh_displays();
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: format!("Detected {} display(s)", status.displays.len()),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::DetectPowerPoint => {
                self.powerpoint_path = detect_powerpoint_exe();
                self.powerpoint_installed = self.powerpoint_path.is_some();
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: if self.powerpoint_installed {
                            "Microsoft PowerPoint detected".to_string()
                        } else {
                            "Microsoft PowerPoint was not found".to_string()
                        },
                        status,
                    },
                    false,
                )
            }
            IpcCommand::ListOpenPresentations => match self.ppt.list_open_presentations() {
                Ok(presentations) => (IpcResponse::OpenPresentations { presentations }, false),
                Err(e) => (
                    IpcResponse::Error {
                        code: "PPT_LIST_FAILED".to_string(),
                        message: e.to_string(),
                        status: Some(self.build_status()),
                    },
                    false,
                ),
            },
            IpcCommand::OpenPresentation {
                path,
                attach_running,
                presentation_name,
                read_only,
            } => match self
                .ppt
                .open_presentation(path, attach_running, presentation_name, read_only)
            {
                Ok(_) => {
                    if let Ok(mut r) = self.render.lock() {
                        r.last_error = None;
                    }
                    let status = self.build_status();
                    (
                        IpcResponse::Ok {
                            message: "Presentation opened".to_string(),
                            status,
                        },
                        false,
                    )
                }
                Err(e) => {
                    let msg = format!("{:#}", e);
                    if let Ok(mut r) = self.render.lock() {
                        r.last_error = Some(msg.clone());
                    }
                    (
                        IpcResponse::Error {
                            code: "PPT_OPEN_FAILED".to_string(),
                            message: msg,
                            status: Some(self.build_status()),
                        },
                        false,
                    )
                }
            },
            IpcCommand::StartPresentation {
                mode,
                display_id,
                visible_source_window,
            } => {
                self.refresh_displays();
                if let Some(id) = display_id {
                    self.selected_display_id = Some(id);
                }
                let target_disp = self.current_target_display();
                if target_disp.is_none() {
                    return (
                        IpcResponse::Error {
                            code: "NO_DISPLAY".to_string(),
                            message: "No target display is available.".to_string(),
                            status: Some(self.build_status()),
                        },
                        false,
                    );
                }

                match self
                    .ppt
                    .start_slideshow(mode, target_disp.clone(), visible_source_window)
                {
                    Ok(ss) => {
                        {
                            let mut r = self.render.lock().unwrap();
                            r.mode = mode;
                            r.target_display = target_disp;
                            r.target_hwnd = ss.slideshow_hwnd;
                            r.black_screen = false;
                            r.last_error = None;
                            r.warnings.clear();

                            if mode == PresentationMode::SoftwareMirror {
                                if ss.slideshow_hwnd.is_none() {
                                    r.last_error = Some(
                                        "PowerPoint slideshow started but window handle was unavailable.".to_string(),
                                    );
                                    r.active = false;
                                } else if !WindowCapture::is_supported() {
                                    r.last_error = Some(
                                        "Windows Graphics Capture is unavailable on this OS. Switch to Native PowerPoint Mode.".to_string(),
                                    );
                                    r.active = false;
                                } else {
                                    r.active = true;
                                    r.recreate_output = true;
                                    r.recreate_capture = true;
                                }
                            } else {
                                // Native PowerPoint mode does not use software capture/output window
                                r.active = false;
                                r.recreate_output = false;
                                r.recreate_capture = false;
                            }
                        }

                        // Wait briefly for capture/output initialization to settle
                        thread::sleep(Duration::from_millis(120));
                        let status = self.build_status();
                        (
                            IpcResponse::Ok {
                                message: "Presentation started".to_string(),
                                status,
                            },
                            false,
                        )
                    }
                    Err(e) => (
                        IpcResponse::Error {
                            code: "START_FAILED".to_string(),
                            message: format!("{:#}", e),
                            status: Some(self.build_status()),
                        },
                        false,
                    ),
                }
            }
            IpcCommand::StopPresentation | IpcCommand::ExitPresentation => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.active = false;
                    r.target_hwnd = None;
                    r.black_screen = false;
                }
                let _ = self.ppt.stop_slideshow();
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Presentation stopped".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::NextSlide => self.nav_reply(self.ppt.next_slide()),
            IpcCommand::PreviousSlide => self.nav_reply(self.ppt.previous_slide()),
            IpcCommand::FirstSlide => self.nav_reply(self.ppt.first_slide()),
            IpcCommand::LastSlide => self.nav_reply(self.ppt.last_slide()),
            IpcCommand::JumpToSlide { slide } => self.nav_reply(self.ppt.jump_to_slide(slide)),
            IpcCommand::SetHorizontalMirror { enabled } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.transform.horizontal_mirror = enabled;
                    r.transform.sync_preset();
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated horizontal mirror".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetVerticalFlip { enabled } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.transform.vertical_flip = enabled;
                    r.transform.sync_preset();
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated vertical flip".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetRotation { degrees } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.transform.rotation = degrees;
                    r.transform.sync_preset();
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated rotation".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetScaling {
                mode,
                preserve_aspect_ratio,
            } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.transform.scaling = mode;
                    r.transform.preserve_aspect_ratio = preserve_aspect_ratio;
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated scaling".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetTransformPreset { preset } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.transform.apply_preset(preset);
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Applied transform preset".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SelectDisplay { display_id } => {
                self.selected_display_id = Some(display_id);
                self.refresh_displays();
                let target = self.current_target_display();
                {
                    let mut r = self.render.lock().unwrap();
                    r.target_display = target;
                    if r.active {
                        r.recreate_output = true;
                    }
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Display selected".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetOutputAlwaysOnTop { enabled } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.always_on_top = enabled;
                    if r.active {
                        r.recreate_output = true;
                    }
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated always-on-top".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetBlackScreen { enabled } => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.black_screen = enabled;
                }
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: if enabled {
                            "Black screen enabled".to_string()
                        } else {
                            "Screen resumed".to_string()
                        },
                        status,
                    },
                    false,
                )
            }
            IpcCommand::SetGlobalHotkeys { enabled, bindings } => {
                self.global_hotkeys_enabled = enabled;
                self.hotkeys.configure(enabled, bindings);
                let status = self.build_status();
                (
                    IpcResponse::Ok {
                        message: "Updated global hotkeys".to_string(),
                        status,
                    },
                    false,
                )
            }
            IpcCommand::ShutdownEngine => {
                {
                    let mut r = self.render.lock().unwrap();
                    r.active = false;
                }
                self.ppt.shutdown();
                let status = EngineStatus::default();
                (
                    IpcResponse::Ok {
                        message: "Engine shutting down".to_string(),
                        status,
                    },
                    true,
                )
            }
        }
    }

    fn nav_reply(&mut self, res: Result<powerpoint::SlideShowState>) -> (IpcResponse, bool) {
        match res {
            Ok(_) => (
                IpcResponse::Ok {
                    message: "OK".to_string(),
                    status: self.build_status(),
                },
                false,
            ),
            Err(e) => (
                IpcResponse::Error {
                    code: "NAV_FAILED".to_string(),
                    message: e.to_string(),
                    status: Some(self.build_status()),
                },
                false,
            ),
        }
    }
}

fn spawn_render_thread(shared: Arc<Mutex<RenderShared>>, shutdown_flag: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut renderer = match D3dRenderer::new() {
            Ok(r) => {
                if let Ok(mut s) = shared.lock() {
                    s.gpu_renderer_active = true;
                    s.diagnostics.gpu_adapter = r.adapter_name.clone();
                }
                r
            }
            Err(e) => {
                error!("D3D11 initialization failed: {:#}", e);
                if let Ok(mut s) = shared.lock() {
                    s.gpu_renderer_active = false;
                    s.last_error = Some(format!("Direct3D 11 initialization failed: {}", e));
                }
                return;
            }
        };

        let mut output_win: Option<OutputWindow> = None;
        let mut capture: Option<WindowCapture> = None;

        let mut fps_window_start = Instant::now();
        let mut render_frames = 0u64;
        let mut capture_frames = 0u64;

        while !shutdown_flag.load(Ordering::Relaxed) {
            if let Some(win) = &output_win {
                win.pump_messages();
            }

            // Handle HDMI display hotplug events
            if take_display_changed() {
                info!("WM_DISPLAYCHANGE detected; checking target display status");
                let displays = display::enumerate_displays();
                let mut s = shared.lock().unwrap();
                if let Some(target) = s.target_display.clone() {
                    let still_connected = displays
                        .iter()
                        .find(|d| d.id == target.id && d.connected)
                        .cloned();
                    if let Some(updated) = still_connected {
                        s.target_display = Some(updated);
                        if s.active {
                            s.recreate_output = true;
                        }
                        s.warnings.retain(|w| !w.contains("disconnected"));
                    } else {
                        warn!("Selected output display '{}' disconnected", target.friendly_name);
                        if !s.warnings.iter().any(|w| w.contains("disconnected")) {
                            s.warnings.push(format!(
                                "Display '{}' was disconnected. Output paused safely.",
                                target.friendly_name
                            ));
                        }
                        if let Some(win) = &output_win {
                            win.set_visible(false);
                        }
                        s.output_window_active = false;
                    }
                }
            }

            let (active, recreate_out, recreate_cap, target_disp, target_hwnd, always_on_top, transform, black_screen) = {
                let mut s = shared.lock().unwrap();
                let ro = s.recreate_output;
                let rc = s.recreate_capture;
                s.recreate_output = false;
                s.recreate_capture = false;
                (
                    s.active,
                    ro,
                    rc,
                    s.target_display.clone(),
                    s.target_hwnd,
                    s.always_on_top,
                    s.transform.clone(),
                    s.black_screen,
                )
            };

            if !active {
                if capture.is_some() || output_win.is_some() {
                    capture = None;
                    renderer.detach();
                    output_win = None;
                    let mut s = shared.lock().unwrap();
                    s.capture_active = false;
                    s.output_window_active = false;
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }

            if recreate_out || output_win.is_none() {
                if let Some(disp) = &target_disp {
                    let w = (disp.bounds_right - disp.bounds_left).max(1) as u32;
                    let h = (disp.bounds_bottom - disp.bounds_top).max(1) as u32;
                    if let Some(win) = &output_win {
                        let _ = win.reposition(disp, always_on_top);
                        let _ = renderer.resize(w, h);
                        if let Ok(mut s) = shared.lock() {
                            s.output_window_active = true;
                        }
                    } else {
                        match OutputWindow::create(disp, always_on_top) {
                            Ok(win) => {
                                if let Err(e) = renderer.attach_hwnd(win.hwnd, w, h) {
                                    error!("SwapChain attach failed: {:#}", e);
                                    if let Ok(mut s) = shared.lock() {
                                        s.last_error = Some(format!("Output swap chain error: {}", e));
                                    }
                                } else {
                                    output_win = Some(win);
                                    if let Ok(mut s) = shared.lock() {
                                        s.output_window_active = true;
                                    }
                                }
                            }
                            Err(e) => {
                                error!("OutputWindow creation failed: {:#}", e);
                                if let Ok(mut s) = shared.lock() {
                                    s.last_error = Some(format!("Output window creation failed: {}", e));
                                    s.output_window_active = false;
                                }
                            }
                        }
                    }
                }
            }

            if recreate_cap || capture.is_none() {
                if let Some(hwnd_val) = target_hwnd {
                    capture = None;
                    let hwnd = HWND(hwnd_val as *mut _);
                    match WindowCapture::start(hwnd, &renderer.winrt_device) {
                        Ok(cap) => {
                            capture = Some(cap);
                            if let Ok(mut s) = shared.lock() {
                                s.capture_active = true;
                            }
                        }
                        Err(e) => {
                            error!("WGC start failed: {:#}", e);
                            if let Ok(mut s) = shared.lock() {
                                s.capture_active = false;
                                s.last_error = Some(format!(
                                    "Windows Graphics Capture failed: {}. You can switch to Native PowerPoint Mode.",
                                    e
                                ));
                            }
                        }
                    }
                }
            }

            if let Some(cap) = &mut capture {
                let cap_start = Instant::now();
                match cap.try_acquire_latest_texture() {
                    Ok(Some((tex, w, h))) => {
                        if let Err(e) = renderer.update_source_texture(&tex, w, h) {
                            warn!("GPU texture copy error: {}", e);
                            if let Ok(mut s) = shared.lock() {
                                s.diagnostics.frame_drops += 1;
                            }
                        } else {
                            capture_frames += 1;
                            let latency_ms = cap_start.elapsed().as_secs_f32() * 1000.0;
                            if let Ok(mut s) = shared.lock() {
                                s.diagnostics.capture_latency_ms = latency_ms;
                                s.diagnostics.total_frames += 1;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!("Capture error (will attempt recovery): {}", e);
                        capture = None;
                        if let Ok(mut s) = shared.lock() {
                            s.capture_active = false;
                            s.diagnostics.frame_drops += 1;
                        }
                    }
                }
            }

            if output_win.is_some() {
                if let Err(e) = renderer.render_frame(&transform, black_screen) {
                    error!("Render error: {:#}", e);
                    if let Ok(mut s) = shared.lock() {
                        s.last_error = Some(format!("Direct3D render error: {}", e));
                        s.gpu_renderer_active = false;
                    }
                    // Attempt D3D device recovery
                    if let Ok(new_r) = D3dRenderer::new() {
                        renderer = new_r;
                        capture = None;
                        if let Some(win) = &output_win {
                            if let Some(disp) = &target_disp {
                                let w = (disp.bounds_right - disp.bounds_left).max(1) as u32;
                                let h = (disp.bounds_bottom - disp.bounds_top).max(1) as u32;
                                let _ = renderer.attach_hwnd(win.hwnd, w, h);
                            }
                        }
                        if let Ok(mut s) = shared.lock() {
                            s.gpu_renderer_active = true;
                            s.recreate_capture = true;
                        }
                    }
                } else {
                    render_frames += 1;
                }
            }

            let elapsed = fps_window_start.elapsed();
            if elapsed >= Duration::from_secs(1) {
                let secs = elapsed.as_secs_f32();
                let (cw, ch) = renderer.source_dimensions();
                let (ow, oh) = renderer.output_dimensions();
                if let Ok(mut s) = shared.lock() {
                    s.diagnostics.capture_fps = capture_frames as f32 / secs;
                    s.diagnostics.render_fps = render_frames as f32 / secs;
                    s.diagnostics.capture_width = cw;
                    s.diagnostics.capture_height = ch;
                    s.diagnostics.output_width = ow;
                    s.diagnostics.output_height = oh;
                }
                capture_frames = 0;
                render_frames = 0;
                fps_window_start = Instant::now();
            }

            thread::sleep(Duration::from_millis(2));
        }
    });
}

fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let log_dir = BaseDirs::new()
        .map(|b| b.data_local_dir().join("TelePromptPPT").join("logs"))
        .unwrap_or_else(|| std::path::PathBuf::from("logs"));
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::daily(log_dir, "teleprompt-engine.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .init();
    Some(guard)
}

fn main() -> Result<()> {
    let _log_guard = init_logging();
    info!("teleprompt-engine starting");

    let render = Arc::new(Mutex::new(RenderShared::default()));
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    spawn_render_thread(render.clone(), shutdown_flag.clone());

    let ppt = PowerPointController::spawn();
    let (hotkeys, hotkey_rx) = GlobalHotkeyManager::spawn();

    let ppt_path = detect_powerpoint_exe();
    let ppt_installed = ppt_path.is_some();

    let ctx = Arc::new(Mutex::new(EngineContext {
        ppt,
        hotkeys,
        render: render.clone(),
        displays: display::enumerate_displays(),
        selected_display_id: None,
        powerpoint_installed: ppt_installed,
        powerpoint_path: ppt_path,
        global_hotkeys_enabled: false,
        start_time: Instant::now(),
    }));

    // Hotkey listener thread
    let ctx_hk = ctx.clone();
    let shutdown_hk = shutdown_flag.clone();
    thread::spawn(move || {
        while !shutdown_hk.load(Ordering::Relaxed) {
            match hotkey_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(action) => {
                    let mut guard = ctx_hk.lock().unwrap();
                    let state = guard.ppt.poll_state();
                    if !state.slideshow_running {
                        continue;
                    }
                    match action {
                        HotkeyAction::NextSlide => {
                            let _ = guard.ppt.next_slide();
                        }
                        HotkeyAction::PreviousSlide => {
                            let _ = guard.ppt.previous_slide();
                        }
                        HotkeyAction::FirstSlide => {
                            let _ = guard.ppt.first_slide();
                        }
                        HotkeyAction::LastSlide => {
                            let _ = guard.ppt.last_slide();
                        }
                        HotkeyAction::ToggleBlackScreen => {
                            let mut r = guard.render.lock().unwrap();
                            r.black_screen = !r.black_screen;
                        }
                        HotkeyAction::ExitPresentation => {
                            let _ = guard.handle_command(IpcCommand::StopPresentation);
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    pipe_server::run_pipe_server(|cmd| {
        let mut guard = ctx.lock().unwrap();
        guard.handle_command(cmd)
    })?;

    shutdown_flag.store(true, Ordering::SeqCst);
    info!("teleprompt-engine exiting cleanly");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerate_displays_finds_at_least_one() {
        let displays = display::enumerate_displays();
        assert!(!displays.is_empty(), "Expected at least one connected display");
        assert!(displays.iter().any(|d| d.width > 0 && d.height > 0));
    }

    #[test]
    fn d3d11_renderer_and_hlsl_compile() {
        let renderer = D3dRenderer::new().expect("D3D11 hardware device & HLSL shaders should initialize");
        assert!(!renderer.adapter_name.is_empty());
    }

    #[test]
    fn wgc_support_check_runs() {
        let _supported = WindowCapture::is_supported();
    }

    #[test]
    fn powerpoint_detection_runs() {
        let path = detect_powerpoint_exe();
        assert!(path.is_some(), "Expected PowerPoint to be detected on this test machine");
    }
}

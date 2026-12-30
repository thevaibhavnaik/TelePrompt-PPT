#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod pipe_client;
mod settings;

use directories::BaseDirs;
use pipe_client::send_pipe_command;
use settings::{add_recent_presentation, load_settings, save_settings, AppSettings};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use teleprompt_ipc::{
    EngineStatus, IpcCommand, IpcResponse, KeyBindings, PresentationMode, RotationDegrees,
    RunningPresentationInfo, ScalingMode, TransformPreset,
};
use tracing::{error, info, warn};

struct AppState {
    engine_child: Mutex<Option<Child>>,
    settings: Mutex<AppSettings>,
    last_status: Mutex<EngineStatus>,
    consecutive_failures: Mutex<u32>,
}

fn find_engine_binary() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    if let Some(dir) = &exe_dir {
        let candidates = [
            dir.join("teleprompt-engine.exe"),
            dir.join("teleprompt-engine-x86_64-pc-windows-msvc.exe"),
            dir.join("binaries").join("teleprompt-engine.exe"),
            dir.join("binaries").join("teleprompt-engine-x86_64-pc-windows-msvc.exe"),
        ];
        for c in candidates {
            if c.exists() {
                return Some(c);
            }
        }
    }

    // Fallback to workspace target directory during development
    let cwd_candidates = [
        PathBuf::from("target/debug/teleprompt-engine.exe"),
        PathBuf::from("target/release/teleprompt-engine.exe"),
        PathBuf::from("../target/debug/teleprompt-engine.exe"),
        PathBuf::from("../target/release/teleprompt-engine.exe"),
    ];
    for c in cwd_candidates {
        if c.exists() {
            return Some(c);
        }
    }
    None
}

fn ensure_engine_running(state: &AppState) -> Result<(), String> {
    let mut child_guard = state.engine_child.lock().map_err(|e| e.to_string())?;
    let child_alive = match child_guard.as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        None => false,
    };

    if child_alive {
        return Ok(());
    }

    // Also check if an external/already-running engine pipe is responding
    if send_pipe_command(&IpcCommand::Ping).is_ok() {
        return Ok(());
    }

    let bin = find_engine_binary().ok_or_else(|| {
        "Could not locate teleprompt-engine.exe. Please build or reinstall the application.".to_string()
    })?;
    info!("Spawning presentation engine: {:?}", bin);
    #[cfg(target_os = "windows")]
    let child = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        Command::new(&bin)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to start teleprompt-engine.exe: {}", e))?
    };
    *child_guard = Some(child);

    // Wait up to 3 seconds for named pipe to come up
    for _ in 0..30 {
        if send_pipe_command(&IpcCommand::Ping).is_ok() {
            drop(child_guard);
            sync_settings_to_engine(state);
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }

    Ok(())
}

fn sync_settings_to_engine(state: &AppState) {
    let s = state.settings.lock().unwrap().clone();
    if let Some(id) = s.selected_display_id {
        let _ = send_pipe_command(&IpcCommand::SelectDisplay { display_id: id });
    }
    let _ = send_pipe_command(&IpcCommand::SetHorizontalMirror {
        enabled: s.transform.horizontal_mirror,
    });
    let _ = send_pipe_command(&IpcCommand::SetVerticalFlip {
        enabled: s.transform.vertical_flip,
    });
    let _ = send_pipe_command(&IpcCommand::SetRotation {
        degrees: s.transform.rotation,
    });
    let _ = send_pipe_command(&IpcCommand::SetScaling {
        mode: s.transform.scaling,
        preserve_aspect_ratio: s.transform.preserve_aspect_ratio,
    });
    let _ = send_pipe_command(&IpcCommand::SetOutputAlwaysOnTop {
        enabled: s.output_always_on_top,
    });
    let _ = send_pipe_command(&IpcCommand::SetGlobalHotkeys {
        enabled: s.global_hotkeys_enabled,
        bindings: s.key_bindings,
    });
}

fn dispatch_engine(state: &AppState, cmd: IpcCommand) -> Result<EngineStatus, String> {
    ensure_engine_running(state)?;
    match send_pipe_command(&cmd) {
        Ok(IpcResponse::Ok { status, .. }) => Ok(status),
        Ok(IpcResponse::Error { message, .. }) => Err(message),
        Ok(IpcResponse::OpenPresentations { .. }) => {
            Err("Unexpected response type from engine".to_string())
        }
        Err(e) => {
            warn!("IPC error: {}", e);
            Err(e.to_string())
        }
    }
}

#[tauri::command]
fn get_status(state: tauri::State<'_, AppState>) -> EngineStatus {
    match dispatch_engine(&state, IpcCommand::GetStatus) {
        Ok(s) => {
            *state.consecutive_failures.lock().unwrap() = 0;
            *state.last_status.lock().unwrap() = s.clone();
            s
        }
        Err(e) => {
            let mut fails = state.consecutive_failures.lock().unwrap();
            *fails += 1;
            if *fails < 3 {
                // Avoid flickering the UI on a single transient IPC hiccup
                return state.last_status.lock().unwrap().clone();
            }
            EngineStatus {
                engine_running: false,
                last_error: Some(e),
                ..Default::default()
            }
        }
    }
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> AppSettings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn reset_settings(state: tauri::State<'_, AppState>) -> Result<AppSettings, String> {
    let def = AppSettings::default();
    save_settings(&def).map_err(|e| e.to_string())?;
    *state.settings.lock().unwrap() = def.clone();
    sync_settings_to_engine(&state);
    Ok(def)
}

#[tauri::command]
fn restart_engine(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    let _ = send_pipe_command(&IpcCommand::ShutdownEngine);
    {
        let mut g = state.engine_child.lock().map_err(|e| e.to_string())?;
        if let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    thread::sleep(Duration::from_millis(200));
    dispatch_engine(&state, IpcCommand::GetStatus)
}

#[tauri::command]
fn enumerate_displays(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::EnumerateDisplays)
}

#[tauri::command]
fn list_open_presentations(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<RunningPresentationInfo>, String> {
    ensure_engine_running(&state)?;
    match send_pipe_command(&IpcCommand::ListOpenPresentations) {
        Ok(IpcResponse::OpenPresentations { presentations }) => Ok(presentations),
        Ok(IpcResponse::Error { message, .. }) => Err(message),
        Ok(_) => Err("Unexpected response".to_string()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
fn open_presentation(
    state: tauri::State<'_, AppState>,
    path: String,
    attach_running: bool,
    presentation_name: Option<String>,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(
        &state,
        IpcCommand::OpenPresentation {
            path: path.clone(),
            attach_running,
            presentation_name,
            read_only: true,
        },
    )?;

    if !path.trim().is_empty() {
        let mut s = state.settings.lock().unwrap();
        add_recent_presentation(&mut s, &path);
        let _ = save_settings(&s);
    }
    Ok(status)
}

#[tauri::command]
fn start_presentation(
    state: tauri::State<'_, AppState>,
    mode: PresentationMode,
    display_id: Option<String>,
) -> Result<EngineStatus, String> {
    let visible_source = {
        let mut s = state.settings.lock().unwrap();
        s.presentation_mode = mode;
        if let Some(id) = &display_id {
            s.selected_display_id = Some(id.clone());
        }
        let _ = save_settings(&s);
        s.visible_source_window
    };
    dispatch_engine(
        &state,
        IpcCommand::StartPresentation {
            mode,
            display_id,
            visible_source_window: visible_source,
        },
    )
}

#[tauri::command]
fn stop_presentation(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::StopPresentation)
}

#[tauri::command]
fn next_slide(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::NextSlide)
}

#[tauri::command]
fn previous_slide(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::PreviousSlide)
}

#[tauri::command]
fn first_slide(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::FirstSlide)
}

#[tauri::command]
fn last_slide(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::LastSlide)
}

#[tauri::command]
fn jump_to_slide(state: tauri::State<'_, AppState>, slide: u32) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::JumpToSlide { slide })
}

#[tauri::command]
fn set_horizontal_mirror(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(&state, IpcCommand::SetHorizontalMirror { enabled })?;
    let mut s = state.settings.lock().unwrap();
    s.transform = status.transform.clone();
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_vertical_flip(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(&state, IpcCommand::SetVerticalFlip { enabled })?;
    let mut s = state.settings.lock().unwrap();
    s.transform = status.transform.clone();
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_rotation(
    state: tauri::State<'_, AppState>,
    degrees: u32,
) -> Result<EngineStatus, String> {
    let rot = RotationDegrees::from_u32(degrees)
        .ok_or_else(|| "Rotation must be 0, 90, 180, or 270".to_string())?;
    let status = dispatch_engine(&state, IpcCommand::SetRotation { degrees: rot })?;
    let mut s = state.settings.lock().unwrap();
    s.transform = status.transform.clone();
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_scaling(
    state: tauri::State<'_, AppState>,
    mode: ScalingMode,
    preserve_aspect_ratio: bool,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(
        &state,
        IpcCommand::SetScaling {
            mode,
            preserve_aspect_ratio,
        },
    )?;
    let mut s = state.settings.lock().unwrap();
    s.transform = status.transform.clone();
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_transform_preset(
    state: tauri::State<'_, AppState>,
    preset: TransformPreset,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(&state, IpcCommand::SetTransformPreset { preset })?;
    let mut s = state.settings.lock().unwrap();
    s.transform = status.transform.clone();
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn reset_transform(state: tauri::State<'_, AppState>) -> Result<EngineStatus, String> {
    set_transform_preset(state, TransformPreset::Normal)
}

#[tauri::command]
fn select_display(
    state: tauri::State<'_, AppState>,
    display_id: String,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(
        &state,
        IpcCommand::SelectDisplay {
            display_id: display_id.clone(),
        },
    )?;
    let mut s = state.settings.lock().unwrap();
    s.selected_display_id = Some(display_id);
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_output_always_on_top(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(&state, IpcCommand::SetOutputAlwaysOnTop { enabled })?;
    let mut s = state.settings.lock().unwrap();
    s.output_always_on_top = enabled;
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_visible_source_window(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> AppSettings {
    let mut s = state.settings.lock().unwrap();
    s.visible_source_window = enabled;
    let _ = save_settings(&s);
    s.clone()
}

#[tauri::command]
fn set_black_screen(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<EngineStatus, String> {
    dispatch_engine(&state, IpcCommand::SetBlackScreen { enabled })
}

#[tauri::command]
fn set_global_hotkeys(
    state: tauri::State<'_, AppState>,
    enabled: bool,
    bindings: KeyBindings,
) -> Result<EngineStatus, String> {
    let status = dispatch_engine(
        &state,
        IpcCommand::SetGlobalHotkeys {
            enabled,
            bindings: bindings.clone(),
        },
    )?;
    let mut s = state.settings.lock().unwrap();
    s.global_hotkeys_enabled = enabled;
    s.key_bindings = bindings;
    let _ = save_settings(&s);
    Ok(status)
}

#[tauri::command]
fn set_presentation_mode(
    state: tauri::State<'_, AppState>,
    mode: PresentationMode,
) -> AppSettings {
    let mut s = state.settings.lock().unwrap();
    s.presentation_mode = mode;
    let _ = save_settings(&s);
    s.clone()
}

#[tauri::command]
fn get_log_path() -> String {
    BaseDirs::new()
        .map(|b| b.data_local_dir().join("TelePromptPPT").join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"))
        .to_string_lossy()
        .to_string()
}

fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let log_dir = BaseDirs::new()
        .map(|b| b.data_local_dir().join("TelePromptPPT").join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"));
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::daily(log_dir, "teleprompt-controller.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .init();
    Some(guard)
}

fn main() {
    let _log_guard = init_logging();
    info!("TelePrompt PPT controller starting");

    let initial_settings = load_settings();
    let app_state = AppState {
        engine_child: Mutex::new(None),
        settings: Mutex::new(initial_settings),
        last_status: Mutex::new(EngineStatus::default()),
        consecutive_failures: Mutex::new(0),
    };

    if let Err(e) = ensure_engine_running(&app_state) {
        error!("Initial engine startup warning: {}", e);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_settings,
            reset_settings,
            restart_engine,
            enumerate_displays,
            list_open_presentations,
            open_presentation,
            start_presentation,
            stop_presentation,
            next_slide,
            previous_slide,
            first_slide,
            last_slide,
            jump_to_slide,
            set_horizontal_mirror,
            set_vertical_flip,
            set_rotation,
            set_scaling,
            set_transform_preset,
            reset_transform,
            select_display,
            set_output_always_on_top,
            set_visible_source_window,
            set_black_screen,
            set_global_hotkeys,
            set_presentation_mode,
            get_log_path,
        ])
        .build(tauri::generate_context!())
        .expect("error while building TelePrompt PPT")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                let _ = send_pipe_command(&IpcCommand::ShutdownEngine);
                use tauri::Manager;
                if let Some(st) = app_handle.try_state::<AppState>() {
                    if let Ok(mut g) = st.engine_child.lock() {
                        if let Some(mut child) = g.take() {
                            let _ = child.wait();
                        }
                    }
                }
            }
        });
}

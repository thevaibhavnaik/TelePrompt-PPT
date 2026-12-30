use anyhow::Result;
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use teleprompt_ipc::{KeyBindings, PresentationMode, TransformConfig};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub selected_display_id: Option<String>,
    pub presentation_mode: PresentationMode,
    pub transform: TransformConfig,
    pub output_always_on_top: bool,
    pub visible_source_window: bool,
    pub global_hotkeys_enabled: bool,
    pub key_bindings: KeyBindings,
    pub recent_presentations: Vec<String>,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            selected_display_id: None,
            presentation_mode: PresentationMode::SoftwareMirror,
            transform: TransformConfig::default(),
            output_always_on_top: true,
            visible_source_window: true,
            global_hotkeys_enabled: true,
            key_bindings: KeyBindings::default(),
            recent_presentations: Vec::new(),
            window_x: None,
            window_y: None,
            window_width: None,
            window_height: None,
        }
    }
}

pub fn settings_path() -> PathBuf {
    let base = BaseDirs::new()
        .map(|b| b.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("TelePromptPPT").join("settings.json")
}

pub fn load_settings() -> AppSettings {
    let path = settings_path();
    if let Ok(data) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<AppSettings>(&data) {
            return parsed;
        }
    }
    AppSettings::default()
}

pub fn save_settings(settings: &AppSettings) -> Result<()> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    std::fs::write(path, json)?;
    Ok(())
}

pub fn add_recent_presentation(settings: &mut AppSettings, file_path: &str) {
    settings
        .recent_presentations
        .retain(|p| !p.eq_ignore_ascii_case(file_path));
    settings.recent_presentations.insert(0, file_path.to_string());
    settings.recent_presentations.truncate(10);
}

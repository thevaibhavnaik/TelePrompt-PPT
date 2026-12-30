use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Returns the user-scoped Windows named pipe path for the current session.
pub fn default_pipe_name() -> String {
    if let Ok(custom) = std::env::var("TELEPROMPT_PIPE_NAME") {
        if !custom.trim().is_empty() {
            return custom;
        }
    }
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "default".to_string());
    let sanitized: String = user
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!(r"\\.\pipe\TelePromptPPT_Engine_{}", sanitized)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PresentationMode {
    #[default]
    SoftwareMirror,
    NativePowerPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RotationDegrees {
    #[default]
    Deg0 = 0,
    Deg90 = 90,
    Deg180 = 180,
    Deg270 = 270,
}

impl Serialize for RotationDegrees {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(*self as u32)
    }
}

impl<'de> Deserialize<'de> for RotationDegrees {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RotVal {
            Num(u32),
            Str(String),
        }
        match RotVal::deserialize(deserializer)? {
            RotVal::Num(n) => Self::from_u32(n)
                .ok_or_else(|| serde::de::Error::custom(format!("Invalid rotation: {}", n))),
            RotVal::Str(s) => match s.as_str() {
                "Deg0" | "0" => Ok(Self::Deg0),
                "Deg90" | "90" => Ok(Self::Deg90),
                "Deg180" | "180" => Ok(Self::Deg180),
                "Deg270" | "270" => Ok(Self::Deg270),
                other => Err(serde::de::Error::custom(format!(
                    "Invalid rotation string: {}",
                    other
                ))),
            },
        }
    }
}

impl RotationDegrees {
    pub fn from_u32(val: u32) -> Option<Self> {
        match val {
            0 => Some(Self::Deg0),
            90 => Some(Self::Deg90),
            180 => Some(Self::Deg180),
            270 => Some(Self::Deg270),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScalingMode {
    #[default]
    Fit,
    Fill,
    Stretch,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransformPreset {
    Normal,
    #[default]
    DesviewHorizontalMirror,
    VerticalFlip,
    Rotate180,
    Rotate90,
    Rotate270,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransformConfig {
    pub horizontal_mirror: bool,
    pub vertical_flip: bool,
    pub rotation: RotationDegrees,
    pub scaling: ScalingMode,
    pub preserve_aspect_ratio: bool,
    pub preset: TransformPreset,
}

impl Default for TransformConfig {
    fn default() -> Self {
        Self {
            horizontal_mirror: true,
            vertical_flip: false,
            rotation: RotationDegrees::Deg0,
            scaling: ScalingMode::Fit,
            preserve_aspect_ratio: true,
            preset: TransformPreset::DesviewHorizontalMirror,
        }
    }
}

impl TransformConfig {
    pub fn apply_preset(&mut self, preset: TransformPreset) {
        self.preset = preset;
        match preset {
            TransformPreset::Normal => {
                self.horizontal_mirror = false;
                self.vertical_flip = false;
                self.rotation = RotationDegrees::Deg0;
            }
            TransformPreset::DesviewHorizontalMirror => {
                self.horizontal_mirror = true;
                self.vertical_flip = false;
                self.rotation = RotationDegrees::Deg0;
            }
            TransformPreset::VerticalFlip => {
                self.horizontal_mirror = false;
                self.vertical_flip = true;
                self.rotation = RotationDegrees::Deg0;
            }
            TransformPreset::Rotate180 => {
                self.horizontal_mirror = false;
                self.vertical_flip = false;
                self.rotation = RotationDegrees::Deg180;
            }
            TransformPreset::Rotate90 => {
                self.horizontal_mirror = false;
                self.vertical_flip = false;
                self.rotation = RotationDegrees::Deg90;
            }
            TransformPreset::Rotate270 => {
                self.horizontal_mirror = false;
                self.vertical_flip = false;
                self.rotation = RotationDegrees::Deg270;
            }
            TransformPreset::Custom => {}
        }
    }

    pub fn sync_preset(&mut self) {
        self.preset = match (self.horizontal_mirror, self.vertical_flip, self.rotation) {
            (false, false, RotationDegrees::Deg0) => TransformPreset::Normal,
            (true, false, RotationDegrees::Deg0) => TransformPreset::DesviewHorizontalMirror,
            (false, true, RotationDegrees::Deg0) => TransformPreset::VerticalFlip,
            (false, false, RotationDegrees::Deg180) => TransformPreset::Rotate180,
            (false, false, RotationDegrees::Deg90) => TransformPreset::Rotate90,
            (false, false, RotationDegrees::Deg270) => TransformPreset::Rotate270,
            _ => TransformPreset::Custom,
        };
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub friendly_name: String,
    pub adapter_name: String,
    pub index: u32,
    pub is_primary: bool,
    pub is_external: bool,
    pub likely_desview: bool,
    pub width: u32,
    pub height: u32,
    pub refresh_rate_hz: u32,
    pub orientation_deg: u32,
    pub bounds_left: i32,
    pub bounds_top: i32,
    pub bounds_right: i32,
    pub bounds_bottom: i32,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DiagnosticsInfo {
    pub capture_fps: f32,
    pub render_fps: f32,
    pub capture_latency_ms: f32,
    pub frame_drops: u64,
    pub total_frames: u64,
    pub capture_width: u32,
    pub capture_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub gpu_adapter: String,
    pub session_uptime_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBindings {
    pub next_slide: Vec<u32>,
    pub previous_slide: Vec<u32>,
    pub first_slide: Vec<u32>,
    pub last_slide: Vec<u32>,
    pub black_screen: Vec<u32>,
    pub exit_presentation: Vec<u32>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        // Windows Virtual-Key codes:
        // VK_RIGHT=0x27, VK_NEXT(PgDn)=0x22, VK_LEFT=0x25, VK_PRIOR(PgUp)=0x21,
        // VK_HOME=0x24, VK_END=0x23, 'B'=0x42, VK_ESCAPE=0x1B
        Self {
            next_slide: vec![0x27, 0x22],
            previous_slide: vec![0x25, 0x21],
            first_slide: vec![0x24],
            last_slide: vec![0x23],
            black_screen: vec![0x42],
            exit_presentation: vec![0x1B],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningPresentationInfo {
    pub name: String,
    pub full_name: String,
    pub slides_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EngineStatus {
    pub engine_running: bool,
    pub powerpoint_installed: bool,
    pub powerpoint_path: Option<String>,
    pub powerpoint_connected: bool,
    pub presentation_loaded: bool,
    pub presentation_path: Option<String>,
    pub presentation_name: Option<String>,
    pub slideshow_running: bool,
    pub capture_active: bool,
    pub gpu_renderer_active: bool,
    pub desview_connected: bool,
    pub output_window_active: bool,
    pub black_screen: bool,
    pub output_always_on_top: bool,
    pub global_hotkeys_enabled: bool,
    pub mode: PresentationMode,
    pub current_slide: u32,
    pub total_slides: u32,
    pub selected_display_id: Option<String>,
    pub transform: TransformConfig,
    pub displays: Vec<DisplayInfo>,
    pub diagnostics: DiagnosticsInfo,
    pub last_error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", content = "payload", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IpcCommand {
    Ping,
    GetStatus,
    EnumerateDisplays,
    DetectPowerPoint,
    ListOpenPresentations,
    OpenPresentation {
        path: String,
        attach_running: bool,
        presentation_name: Option<String>,
        read_only: bool,
    },
    StartPresentation {
        mode: PresentationMode,
        display_id: Option<String>,
        visible_source_window: bool,
    },
    StopPresentation,
    NextSlide,
    PreviousSlide,
    FirstSlide,
    LastSlide,
    JumpToSlide {
        slide: u32,
    },
    SetHorizontalMirror {
        enabled: bool,
    },
    SetVerticalFlip {
        enabled: bool,
    },
    SetRotation {
        degrees: RotationDegrees,
    },
    SetScaling {
        mode: ScalingMode,
        preserve_aspect_ratio: bool,
    },
    SetTransformPreset {
        preset: TransformPreset,
    },
    SelectDisplay {
        display_id: String,
    },
    SetOutputAlwaysOnTop {
        enabled: bool,
    },
    SetBlackScreen {
        enabled: bool,
    },
    SetGlobalHotkeys {
        enabled: bool,
        bindings: KeyBindings,
    },
    ExitPresentation,
    ShutdownEngine,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        message: String,
        status: EngineStatus,
    },
    OpenPresentations {
        presentations: Vec<RunningPresentationInfo>,
    },
    Error {
        code: String,
        message: String,
        status: Option<EngineStatus>,
    },
}

/// Validates an IPC command before execution.
pub fn validate_command(cmd: &IpcCommand) -> Result<(), String> {
    match cmd {
        IpcCommand::OpenPresentation {
            path,
            attach_running,
            presentation_name,
            ..
        } => {
            if *attach_running {
                if presentation_name
                    .as_deref()
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true)
                    && path.trim().is_empty()
                {
                    return Err("A presentation name or path is required to attach.".to_string());
                }
            } else if path.trim().is_empty() {
                return Err("Presentation file path cannot be empty.".to_string());
            }
            Ok(())
        }
        IpcCommand::JumpToSlide { slide } => {
            if *slide == 0 {
                return Err("Slide number must be >= 1.".to_string());
            }
            Ok(())
        }
        IpcCommand::SelectDisplay { display_id } => {
            if display_id.trim().is_empty() {
                return Err("Display ID cannot be empty.".to_string());
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_and_sync_roundtrip() {
        let mut t = TransformConfig::default();
        assert_eq!(t.preset, TransformPreset::DesviewHorizontalMirror);
        assert!(t.horizontal_mirror);

        t.apply_preset(TransformPreset::Rotate90);
        assert!(!t.horizontal_mirror);
        assert!(!t.vertical_flip);
        assert_eq!(t.rotation, RotationDegrees::Deg90);

        t.horizontal_mirror = true;
        t.sync_preset();
        assert_eq!(t.preset, TransformPreset::Custom);
    }

    #[test]
    fn validate_commands() {
        assert!(validate_command(&IpcCommand::JumpToSlide { slide: 0 }).is_err());
        assert!(validate_command(&IpcCommand::JumpToSlide { slide: 2 }).is_ok());
        assert!(validate_command(&IpcCommand::SelectDisplay {
            display_id: "".to_string()
        })
        .is_err());
        assert!(validate_command(&IpcCommand::OpenPresentation {
            path: "   ".to_string(),
            attach_running: false,
            presentation_name: None,
            read_only: true
        })
        .is_err());
    }
}

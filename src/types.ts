export type PresentationMode = "software_mirror" | "native_power_point";

export type RotationDegrees = 0 | 90 | 180 | 270;

export type ScalingMode = "fit" | "fill" | "stretch" | "center";

export type TransformPreset =
  | "normal"
  | "desview_horizontal_mirror"
  | "vertical_flip"
  | "rotate180"
  | "rotate90"
  | "rotate270"
  | "custom";

export interface TransformConfig {
  horizontal_mirror: boolean;
  vertical_flip: boolean;
  rotation: RotationDegrees;
  scaling: ScalingMode;
  preserve_aspect_ratio: boolean;
  preset: TransformPreset;
}

export interface DisplayInfo {
  id: string;
  friendly_name: string;
  adapter_name: string;
  index: number;
  is_primary: boolean;
  is_external: boolean;
  likely_desview: boolean;
  width: number;
  height: number;
  refresh_rate_hz: number;
  orientation_deg: number;
  bounds_left: number;
  bounds_top: number;
  bounds_right: number;
  bounds_bottom: number;
  connected: boolean;
}

export interface DiagnosticsInfo {
  capture_fps: number;
  render_fps: number;
  capture_latency_ms: number;
  frame_drops: number;
  total_frames: number;
  capture_width: number;
  capture_height: number;
  output_width: number;
  output_height: number;
  gpu_adapter: string;
  session_uptime_secs: number;
}

export interface KeyBindings {
  next_slide: number[];
  previous_slide: number[];
  first_slide: number[];
  last_slide: number[];
  black_screen: number[];
  exit_presentation: number[];
}

export interface RunningPresentationInfo {
  name: string;
  full_name: string;
  slides_count: number;
}

export interface EngineStatus {
  engine_running: boolean;
  powerpoint_installed: boolean;
  powerpoint_path: string | null;
  powerpoint_connected: boolean;
  presentation_loaded: boolean;
  presentation_path: string | null;
  presentation_name: string | null;
  slideshow_running: boolean;
  capture_active: boolean;
  gpu_renderer_active: boolean;
  desview_connected: boolean;
  output_window_active: boolean;
  black_screen: boolean;
  output_always_on_top: boolean;
  global_hotkeys_enabled: boolean;
  mode: PresentationMode;
  current_slide: number;
  total_slides: number;
  selected_display_id: string | null;
  transform: TransformConfig;
  displays: DisplayInfo[];
  diagnostics: DiagnosticsInfo;
  last_error: string | null;
  warnings: string[];
}

export interface AppSettings {
  selected_display_id: string | null;
  presentation_mode: PresentationMode;
  transform: TransformConfig;
  output_always_on_top: boolean;
  visible_source_window: boolean;
  global_hotkeys_enabled: boolean;
  key_bindings: KeyBindings;
  recent_presentations: string[];
}

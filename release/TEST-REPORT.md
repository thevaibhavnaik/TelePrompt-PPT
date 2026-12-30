# TelePrompt PPT – DESVIEW Edition: Test Report

## 1. Environment

- **OS**: Windows (x64)
- **Rust Toolchain**: `rustc 1.99.0` (`x86_64-pc-windows-msvc`)
- **Installed PowerPoint**: Microsoft PowerPoint Desktop (`Office15\POWERPNT.EXE`)
- **Build Target**: `x86_64-pc-windows-msvc`

## 2. Automated Unit Tests (`cargo test -p teleprompt-ipc -p teleprompt-engine`)

All 6 unit tests passed:
- `teleprompt_ipc::tests::preset_and_sync_roundtrip` — PASS
- `teleprompt_ipc::tests::validate_commands` — PASS
- `teleprompt_engine::tests::enumerate_displays_finds_at_least_one` — PASS
- `teleprompt_engine::tests::powerpoint_detection_runs` — PASS
- `teleprompt_engine::tests::wgc_support_check_runs` — PASS
- `teleprompt_engine::tests::d3d11_renderer_and_hlsl_compile` — PASS

## 3. End-to-End Live Integration Test (`e2e_test.ps1`)

Executed `teleprompt-engine.exe` against the installed Microsoft PowerPoint desktop application over the user-scoped Windows Named Pipe:
- **PowerPoint Detection**: `powerpoint_installed = true` — PASS
- **Display Enumeration**: `displays = 1` (single-monitor test environment) — PASS
- **Open Presentation (Read-Only)**: Opened 3-slide `test_deck.pptx` — PASS
- **Start Presentation (Software Mirror Mode)**:
  - `slideshow_running = true`
  - `capture_active = true` (Windows Graphics Capture at `1600x900`)
  - `gpu_renderer_active = true` (Direct3D 11 + HLSL)
  - `output_window_active = true`
  - Observed `render_fps = 144.07 FPS`, `capture_latency_ms = 0.55 ms` — PASS
- **Slide Navigation**: `NEXT_SLIDE` (slide 2), `JUMP_TO_SLIDE(3)` (slide 3), `PREVIOUS_SLIDE` (slide 2) — PASS
- **GPU Transformations & Black Screen**: `SET_HORIZONTAL_MIRROR`, `SET_VERTICAL_FLIP`, `SET_ROTATION(90°)`, `SET_BLACK_SCREEN(true/false)` — PASS
- **Source File Integrity (Test 13)**: SHA-256 hash before and after (`D84A2D3B5249EF142D4C77D4F9537AD222DBD4F71E7F5C6F1DC4D90B31FAD816`) was identical — PASS

## 4. Hardware & Extended Test Status

- **Physical DESVIEW DT20 / DT22 / DT24 HDMI Output & Dual-Monitor Operator Verification**: Not executed in this automated test environment because no physical DESVIEW HDMI monitor was attached. Display hotplug (`WM_DISPLAYCHANGE`) and multi-monitor bounds positioning are implemented in `display.rs` and `output_window.rs` and require physical dual-monitor / DESVIEW hardware for visual sign-off.
- **60-Minute Soak Test**: Not executed in this session.

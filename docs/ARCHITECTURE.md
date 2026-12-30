# TelePrompt PPT – DESVIEW Edition: Technical Architecture

## 1. Overview

**TelePrompt PPT – DESVIEW Edition** is a Rust-first Windows desktop application designed for broadcast, studio, and educational production environments using **DESVIEW DT20 / DT22 / DT24** teleprompters.

It preserves **100% native Microsoft PowerPoint rendering fidelity** by using the installed Microsoft PowerPoint desktop application as the rendering engine, capturing the live slideshow window via **Windows Graphics Capture**, applying **Direct3D 11 HLSL GPU mirroring/flip/rotation** with zero CPU frame copies, and presenting the transformed output on an independent borderless full-screen Win32 window on the DESVIEW HDMI monitor.

## 2. Process & Crate Architecture

```text
+-------------------------------------------------------------------+
|  TelePrompt PPT Controller (Tauri 2 + React/TypeScript UI)        |
|  - Presentation selection, display config, mirroring controls     |
|  - Live orientation preview, diagnostics, settings persistence    |
+---------------------------------+---------------------------------+
                                  |
             Windows Named Pipe (User-SID Restricted)
             \\.\pipe\TelePromptPPT_Engine_<USERNAME>
                                  |
+---------------------------------v---------------------------------+
|  teleprompt-engine.exe (Dedicated Rust Worker Process)            |
|                                                                   |
|  [PowerPoint COM STA Thread]     [D3D11 + WGC Render Thread]      |
|  - CoInitializeEx(STA)           - OutputWindow (WS_POPUP)        |
|  - Win32 Message Pump            - IDXGISwapChain1 (FLIP_DISCARD) |
|  - IDispatch Late-Binding        - HLSL Mirror/Flip/Rotate Shader |
|  - Read-Only / Template Open     - Windows Graphics Capture       |
|  - Windowed / Native Slideshow   - WM_DISPLAYCHANGE Hotplug       |
|                                                                   |
|  [Opt-in Global Hotkey Thread]                                    |
|  - WH_KEYBOARD_LL for presentation remotes & clickers             |
+-------------------------------------------------------------------+
```

## 3. Core Subsystems

### 3.1 `teleprompt-ipc`
Shared protocol crate defining `IpcCommand`, `IpcResponse`, `EngineStatus`, `TransformConfig`, `DisplayInfo`, `DiagnosticsInfo`, `KeyBindings`, and command validation. No raw video frames or presentation contents are ever serialized over IPC.

### 3.2 PowerPoint COM Automation (`powerpoint.rs`)
- Runs on a dedicated **Single-Threaded Apartment (STA)** thread with a `PeekMessageW` / `DispatchMessageW` pump.
- Uses `IDispatch` late-binding so it works across installed desktop versions of Microsoft PowerPoint without compile-time typelib coupling.
- Opens presentations read-only (`ReadOnly = msoTrue`) and templates as untitled (`Untitled = msoTrue`) so source files are never modified.
- Supports attaching to an already-running PowerPoint session without taking over unrelated documents.
- Only calls `Application.Quit()` on PowerPoint instances owned by TelePrompt PPT.

### 3.3 Live Windows Graphics Capture (`capture.rs`)
- Uses `IGraphicsCaptureItemInterop::CreateForWindow` targeting the PowerPoint slideshow `HWND`.
- Uses `Direct3D11CaptureFramePool::CreateFreeThreaded` with `B8G8R8A8UIntNormalized`.
- Extracts `ID3D11Texture2D` via `IDirect3DDxgiInterfaceAccess::GetInterface` and copies GPU-to-GPU (`CopyResource`) into the renderer's shader resource texture.

### 3.4 Direct3D 11 GPU Mirroring Engine (`d3d_renderer.rs`)
- Compiles HLSL vertex and pixel shaders at runtime via `D3DCompile`.
- Performs horizontal mirror, vertical flip, 0°/90°/180°/270° rotation, aspect-ratio-preserving scaling (`Fit`, `Fill`, `Stretch`, `Center`), and instant `Black Screen` output in a single GPU pass.

### 3.5 DESVIEW Display Detection & Output Window (`display.rs`, `output_window.rs`)
- Enumerates monitors via `EnumDisplayMonitors`, `GetMonitorInfoW`, `EnumDisplayDevicesW`, and `EnumDisplaySettingsW`.
- Identifies DESVIEW monitors by device/EDID strings (`DESVIEW`, `DT20`, `DT22`, `DT24`) or external display topology.
- Creates a borderless `WS_POPUP` + `WS_EX_TOOLWINDOW` + `WS_EX_NOACTIVATE` window positioned on the target monitor bounds with cursor hiding (`WM_SETCURSOR`) and `WM_DISPLAYCHANGE` hotplug monitoring.

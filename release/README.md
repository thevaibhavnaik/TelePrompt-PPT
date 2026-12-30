# TelePrompt PPT – DESVIEW Edition

**Professional PowerPoint Presentation Mirroring for DESVIEW Teleprompters (DT20 / DT22 / DT24)**

## System Requirements

- **OS**: Windows 10 (1903 or newer) or Windows 11 (x64)
- **Graphics**: Direct3D 11 compatible GPU
- **Presentation Engine**: Microsoft PowerPoint Desktop (Office 2013 / 2016 / 2019 / 2021 / Microsoft 365)
- **WebView**: Microsoft Edge WebView2 Runtime (automatically checked/installed by setup)
- **Hardware**: DESVIEW DT20, DT22, or DT24 teleprompter connected via HDMI

## Installation

1. Run `TelePrompt-PPT-Setup.exe` (per-user installation, no administrator privileges required) or `TelePrompt-PPT.msi`.
2. Launch **TelePrompt PPT** from the Start Menu or Desktop shortcut.

## Quick Start (Software Mirror Mode)

1. Connect your DESVIEW teleprompter to your Windows PC via HDMI and set Windows Display Settings to **Extend these displays**.
2. Open **TelePrompt PPT**.
3. Click **Open Presentation** to select a `.pptx`, `.ppt`, `.pptm`, `.ppsx`, `.potx`, or `.odp` file (opened read-only; your original file is never modified). Alternatively, click **Attach Running Session** to connect to an already-open PowerPoint presentation.
4. Under **DESVIEW Display & Mode**, select your DESVIEW HDMI monitor and ensure **Software Mirror Mode** is selected.
5. Under **Mirroring & GPU Transform**, choose **DESVIEW Horizontal Mirror** (or customize Horizontal Mirror, Vertical Flip, 0°/90°/180°/270° Rotation, and Scaling).
6. Click **Start Presentation**. The live PowerPoint slideshow is captured via Windows Graphics Capture, mirrored on the GPU via Direct3D 11, and displayed full-screen on the DESVIEW monitor while the controller remains on your primary screen.

## Native PowerPoint Mode (Fallback / Hardware Flip)

If you prefer PowerPoint to output directly to the DESVIEW monitor without software capture:
1. Select **Native PowerPoint Mode** in **DESVIEW Display & Mode**.
2. Click **Start Presentation**.
3. Press the **Mirror / Flip** button on your DESVIEW remote or OSD menu.

## Keyboard & Presentation Remote Controls

Enable **Global Remote / Keyboard Interception (Opt-In)** to control slides even when another window is focused:
- **Right Arrow / Page Down**: Next slide
- **Left Arrow / Page Up**: Previous slide
- **Home / End**: First / Last slide
- **B**: Toggle Black Screen
- **Escape**: Exit presentation

## Technical Limitations & Notes

- **Window Occlusion**: In Software Mirror Mode, PowerPoint runs in windowed slideshow mode as the capture source. Keep the source slideshow window unminimized; if another window completely covers it on some Windows builds, keep **Visible Source Window** enabled.
- **Protected Media / Missing Fonts**: Rendering fidelity matches the installed desktop version of Microsoft PowerPoint. Missing fonts or DRM-protected media cannot be repaired by the capture/mirroring layer.
- **Logs & Settings**: Logs are stored locally in `%LOCALAPPDATA%\TelePromptPPT\logs\`, and settings in `%APPDATA%\TelePromptPPT\settings.json`. No presentation content is logged or uploaded.

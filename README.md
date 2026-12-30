# TelePrompt-PPT
An open-source, GPU-accelerated Windows teleprompter for Microsoft PowerPoint, featuring native presentation rendering, real-time mirroring, rotation, and independent full-screen DESVIEW teleprompter output. Built with Rust, Tauri, React, Direct3D 11 and Windows Graphics Capture.

About
TelePrompt PPT is an open-source desktop application designed for professional broadcast studios, educational institutions, presentation environments and video production teams. It enables users to display Microsoft PowerPoint presentations on dedicated teleprompter monitors while maintaining the original PowerPoint rendering experience. The application captures the live PowerPoint slideshow, processes the captured output using GPU-accelerated Direct3D 11 shaders and displays the transformed presentation on an independent external monitor.Developed primarily for DESVIEW DT20, DT22 and DT24 teleprompter systems, TelePrompt PPT aims to make professional teleprompter technology more accessible.

Key Features
Native PowerPoint Rendering: Uses the installed Microsoft PowerPoint desktop application as its rendering engine.
Real-Time Mirroring: Supports horizontal mirroring and vertical flipping.
Multiple Rotations: Supports 0°, 90°, 180° and 270° display rotation.
GPU Acceleration: Uses Direct3D 11 and HLSL shaders for GPU-based image transformation.
Independent Display Output: Provides a dedicated borderless full-screen window for external teleprompter monitors.
DESVIEW Compatibility: Designed for DT20, DT22 and DT24 teleprompters.
Aspect Ratio Controls: Supports Fit, Fill, Stretch and Center scaling modes.
Black Screen Mode: Instantly blacks out the teleprompter output.
Remote Control Support: Opt-in global hotkey support for presentation remotes and clickers.
Display Detection: Detects connected monitors and handles display changes.
Presentation Safety: Opens presentation files in read-only mode to prevent accidental modifications.

How It Works
TelePrompt PPT uses a multi-process architecture to separate the user interface, presentation automation and graphics rendering.
The user selects a PowerPoint presentation through the TelePrompt PPT controller.
The Rust engine automates Microsoft PowerPoint using COM automation.
PowerPoint runs the presentation using its native slideshow renderer.
Windows Graphics Capture captures the live slideshow window.
Direct3D 11 processes the captured frames using GPU shaders.
Mirroring, flipping, rotation and scaling transformations are applied.
The transformed output is displayed on an independent external teleprompter monitor.
The application uses GPU-to-GPU texture transfers to avoid unnecessary CPU frame copies.
Supported Hardware

Designed primarily for:
DESVIEW DT20
DESVIEW DT22
DESVIEW DT24
Other Windows-compatible external displays may also work, subject to testing and display compatibility.

Prebuilt releases
Visit the Releases page to check for available Windows installers.


Contributing
TelePrompt PPT is intended to be an open-source project.
Developers, broadcast professionals, educators and technology enthusiasts are welcome to contribute through:
Bug reports.
Feature requests.
Code improvements.
Hardware compatibility testing.
Documentation.
Performance optimisation.
Please use GitHub Issues to report bugs or suggest improvements.

Acknowledgements
TelePrompt PPT is an independent open-source software project built using Rust, Tauri, React, Microsoft Windows graphics technologies and PowerPoint automation.
Microsoft PowerPoint and DESVIEW are trademarks or products of their respective owners. This project is not affiliated with or endorsed by Microsoft or DESVIEW.

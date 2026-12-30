import { useEffect, useState, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Play,
  Square,
  FolderOpen,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  FlipHorizontal,
  FlipVertical,
  RotateCw,
  EyeOff,
  Eye,
  RefreshCw,
  AlertTriangle,
  RotateCcw,
  Link2,
  SlidersHorizontal,
  X,
  Monitor,
  Info,
  Tv,
  Settings,
} from "lucide-react";
import type {
  AppSettings,
  EngineStatus,
  PresentationMode,
  RotationDegrees,
  RunningPresentationInfo,
  ScalingMode,
} from "./types";

const DEFAULT_STATUS: EngineStatus = {
  engine_running: false,
  powerpoint_installed: false,
  powerpoint_path: null,
  powerpoint_connected: false,
  presentation_loaded: false,
  presentation_path: null,
  presentation_name: null,
  slideshow_running: false,
  capture_active: false,
  gpu_renderer_active: false,
  desview_connected: false,
  output_window_active: false,
  black_screen: false,
  output_always_on_top: true,
  global_hotkeys_enabled: true,
  mode: "software_mirror",
  current_slide: 0,
  total_slides: 0,
  selected_display_id: null,
  transform: {
    horizontal_mirror: true,
    vertical_flip: false,
    rotation: 0,
    scaling: "fit",
    preserve_aspect_ratio: true,
    preset: "desview_horizontal_mirror",
  },
  displays: [],
  diagnostics: {
    capture_fps: 0,
    render_fps: 0,
    capture_latency_ms: 0,
    frame_drops: 0,
    total_frames: 0,
    capture_width: 0,
    capture_height: 0,
    output_width: 0,
    output_height: 0,
    gpu_adapter: "",
    session_uptime_secs: 0,
  },
  last_error: null,
  warnings: [],
};

export function App() {
  const [status, setStatus] = useState<EngineStatus>(DEFAULT_STATUS);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [uiError, setUiError] = useState<string | null>(null);
  const [jumpInput, setJumpInput] = useState("1");
  const [runningList, setRunningList] = useState<RunningPresentationInfo[]>([]);
  const [showRunningPicker, setShowRunningPicker] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showDisplays, setShowDisplays] = useState(false);
  const [showAbout, setShowAbout] = useState(false);
  const [logPath, setLogPath] = useState("");
  const [navBusy, setNavBusy] = useState(false);
  const navBusyRef = useRef(false);
  const actionEpochRef = useRef(0);

  const fetchStatus = useCallback(async () => {
    const epoch = actionEpochRef.current;
    try {
      const s = await invoke<EngineStatus>("get_status");
      if (actionEpochRef.current === epoch) {
        setStatus(s);
      }
    } catch (e) {
      if (actionEpochRef.current === epoch) {
        setUiError(String(e));
      }
    }
  }, []);

  // Sequential polling loop (never overlaps concurrent IPC calls)
  useEffect(() => {
    let cancelled = false;
    invoke<AppSettings>("get_settings").then(setSettings).catch(() => {});
    invoke<string>("get_log_path").then(setLogPath).catch(() => {});

    const loop = async () => {
      await fetchStatus();
      if (!cancelled) {
        setTimeout(loop, 600);
      }
    };
    loop();

    return () => {
      cancelled = true;
    };
  }, [fetchStatus]);

  const runAction = async (fn: () => Promise<EngineStatus>) => {
    actionEpochRef.current += 1;
    setUiError(null);
    try {
      const s = await fn();
      setStatus(s);
    } catch (e) {
      setUiError(String(e));
    }
  };

  const runNavAction = useCallback(async (fn: () => Promise<EngineStatus>) => {
    if (navBusyRef.current) return;
    navBusyRef.current = true;
    setNavBusy(true);
    actionEpochRef.current += 1;
    setUiError(null);
    try {
      const s = await fn();
      setStatus(s);
    } catch (e) {
      setUiError(String(e));
    } finally {
      setTimeout(() => {
        navBusyRef.current = false;
        setNavBusy(false);
      }, 150);
    }
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.repeat) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "SELECT") return;
      if (!status.slideshow_running) return;
      // When global hotkeys are enabled, the engine handles keyboard navigation globally;
      // firing here as well would advance 2 slides per keypress.
      if (status.global_hotkeys_enabled) return;

      if (e.key === "ArrowRight" || e.key === "PageDown") {
        e.preventDefault();
        runNavAction(() => invoke("next_slide"));
      } else if (e.key === "ArrowLeft" || e.key === "PageUp") {
        e.preventDefault();
        runNavAction(() => invoke("previous_slide"));
      } else if (e.key === "Home") {
        e.preventDefault();
        runNavAction(() => invoke("first_slide"));
      } else if (e.key === "End") {
        e.preventDefault();
        runNavAction(() => invoke("last_slide"));
      } else if (e.key === "b" || e.key === "B") {
        e.preventDefault();
        runAction(() =>
          invoke("set_black_screen", { enabled: !status.black_screen })
        );
      } else if (e.key === "Escape") {
        e.preventDefault();
        runAction(() => invoke("stop_presentation"));
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [status.slideshow_running, status.black_screen, status.global_hotkeys_enabled, runNavAction]);

  const handleOpenFile = async () => {
    setUiError(null);
    const selected = await open({
      multiple: false,
      filters: [
        {
          name: "PowerPoint Presentations",
          extensions: [
            "pptx",
            "ppt",
            "pptm",
            "ppsx",
            "pps",
            "ppsm",
            "potx",
            "pot",
            "potm",
            "odp",
          ],
        },
      ],
    });
    if (typeof selected === "string" && selected.length > 0) {
      await runAction(() =>
        invoke("open_presentation", {
          path: selected,
          attachRunning: false,
          presentationName: null,
        })
      );
      invoke<AppSettings>("get_settings").then(setSettings).catch(() => {});
    }
  };

  const handleFetchRunning = async () => {
    setUiError(null);
    try {
      const list = await invoke<RunningPresentationInfo[]>(
        "list_open_presentations"
      );
      setRunningList(list);
      setShowRunningPicker(true);
    } catch (e) {
      setUiError(String(e));
    }
  };

  const progressPct =
    status.total_slides > 0
      ? Math.min(100, Math.round((status.current_slide / status.total_slides) * 100))
      : 0;

  const previewTransform = [
    status.transform.horizontal_mirror ? "scaleX(-1)" : "",
    status.transform.vertical_flip ? "scaleY(-1)" : "",
    status.transform.rotation !== 0
      ? `rotate(${status.transform.rotation}deg)`
      : "",
  ]
    .filter(Boolean)
    .join(" ");

  const activeMode = settings?.presentation_mode ?? status.mode;
  const systemReady = status.engine_running && status.powerpoint_installed;
  const activeDisplay = status.displays.find(
    (d) => d.id === status.selected_display_id
  );

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-logo">TP</div>
          <div>
            <div className="brand-title">TelePrompt PPT</div>
            <div className="brand-sub">DESVIEW Edition</div>
          </div>
        </div>

        <nav className="toolbar-nav">
          <button
            className={`toolbar-btn ${
              !showDisplays && !showSettings && !showAbout ? "primary" : "ghost"
            }`}
            onClick={() => {
              setShowDisplays(false);
              setShowSettings(false);
              setShowAbout(false);
            }}
          >
            <Play size={13} />
            Present
          </button>
          <button
            className={`toolbar-btn ${showDisplays ? "active" : "ghost"}`}
            onClick={() => {
              setShowSettings(false);
              setShowAbout(false);
              setShowDisplays(true);
            }}
          >
            <Tv size={14} />
            Display
          </button>
          <button
            className={`toolbar-btn ${showSettings ? "active" : "ghost"}`}
            onClick={() => {
              setShowDisplays(false);
              setShowAbout(false);
              setShowSettings(true);
            }}
          >
            <Settings size={14} />
            Settings
          </button>
          <button
            className={`toolbar-btn ${showAbout ? "active" : "ghost"}`}
            onClick={() => {
              setShowDisplays(false);
              setShowSettings(false);
              setShowAbout(true);
            }}
          >
            <Info size={14} />
            About
          </button>
        </nav>

        <div className="status-pills">
          <StatusPill
            ok={systemReady}
            warn={!systemReady}
            label={systemReady ? "Ready" : "Check Engine / PPT"}
          />
          <button
            className={`pill ${status.desview_connected ? "ok" : "warn"}`}
            style={{ cursor: "pointer" }}
            title="Manage connected monitors"
            onClick={() => setShowDisplays(true)}
          >
            <span className="dot" />
            {status.desview_connected ? "DESVIEW Connected" : "Single Display"}
          </button>
          <StatusPill
            ok={
              status.slideshow_running &&
              (activeMode === "native_power_point" || status.output_window_active)
            }
            label={status.slideshow_running ? "Live" : "Standby"}
          />
        </div>
      </header>

      {(uiError || status.last_error) && (
        <div className="banner error">
          <div className="row">
            <AlertTriangle size={16} />
            <span>{uiError || status.last_error}</span>
          </div>
          <div className="row">
            {activeMode === "software_mirror" && (
              <button
                onClick={async () => {
                  const s = await invoke<AppSettings>("set_presentation_mode", {
                    mode: "native_power_point",
                  });
                  setSettings(s);
                }}
              >
                Use Native Mode
              </button>
            )}
            <button onClick={() => setUiError(null)}>Dismiss</button>
          </div>
        </div>
      )}

      {status.warnings.map((w, i) => (
        <div className="banner warning" key={i}>
          <div className="row">
            <AlertTriangle size={16} />
            <span>{w}</span>
          </div>
        </div>
      ))}

      <main className="workspace">
        {/* LEFT COLUMN: PRESENTATION, DISPLAY & LIVE CONTROL */}
        <section className="col">
          <div className="card">
            <div className="card-title">
              <span className="card-title-left">
                <FolderOpen size={15} className="card-title-icon" />
                1. Presentation
              </span>
              <button className="ghost-accent" onClick={handleFetchRunning}>
                <Link2 size={13} />
                Attach Open PPT
              </button>
            </div>

            <div className="file-box">
              <div className="row" style={{ flex: 1, minWidth: 0, flexWrap: "nowrap" }}>
                <div className="ppt-badge">P</div>
                <div style={{ minWidth: 0 }}>
                  <div className="file-name">
                    {status.presentation_name || "No presentation selected"}
                  </div>
                  <div className="file-meta">
                    {status.presentation_loaded
                      ? `PowerPoint Presentation • ${status.total_slides} Slides • Read-only safe`
                      : "Supports PPT, PPTX, PPSX, POTX, ODP"}
                  </div>
                </div>
              </div>
              <button
                className={status.presentation_loaded ? "" : "primary"}
                onClick={handleOpenFile}
              >
                {status.presentation_loaded ? "Change..." : "Open File"}
              </button>
            </div>

            {showRunningPicker && (
              <div
                className="col"
                style={{
                  background: "var(--surface-2)",
                  padding: 10,
                  borderRadius: 10,
                  border: "1px solid var(--border)",
                }}
              >
                <div className="row" style={{ justifyContent: "space-between" }}>
                  <strong style={{ fontSize: 12 }}>Open PowerPoint Sessions</strong>
                  <button className="ghost" onClick={() => setShowRunningPicker(false)}>
                    <X size={14} />
                  </button>
                </div>
                {runningList.length === 0 ? (
                  <span style={{ color: "var(--muted)", fontSize: 12 }}>
                    No open presentations found in PowerPoint.
                  </span>
                ) : (
                  runningList.map((p, idx) => (
                    <div
                      className="row"
                      style={{ justifyContent: "space-between" }}
                      key={idx}
                    >
                      <span style={{ fontSize: 12 }}>
                        {p.name} ({p.slides_count} slides)
                      </span>
                      <button
                        className="outline-accent"
                        onClick={() => {
                          setShowRunningPicker(false);
                          runAction(() =>
                            invoke("open_presentation", {
                              path: p.full_name,
                              attachRunning: true,
                              presentationName: p.name,
                            })
                          );
                        }}
                      >
                        Attach
                      </button>
                    </div>
                  ))
                )}
              </div>
            )}

            {settings && settings.recent_presentations.length > 0 && (
              <div className="row">
                <span style={{ fontSize: 11.5, color: "var(--muted)" }}>Recent:</span>
                {settings.recent_presentations.slice(0, 2).map((p, i) => (
                  <button
                    key={i}
                    className="recent-chip"
                    title={p}
                    onClick={() =>
                      runAction(() =>
                        invoke("open_presentation", {
                          path: p,
                          attachRunning: false,
                          presentationName: null,
                        })
                      )
                    }
                  >
                    <span className="ppt-badge-sm">P</span>
                    <span className="chip-text">{p.split(/[\\/]/).pop()}</span>
                  </button>
                ))}
              </div>
            )}
          </div>

          <div className="card">
            <div className="card-title">
              <span className="card-title-left">
                <Monitor size={15} className="card-title-icon" />
                2. Output Display
              </span>
              <button
                className="ghost"
                onClick={() => runAction(() => invoke("enumerate_displays"))}
              >
                <RefreshCw size={13} />
                Refresh
              </button>
            </div>

            <div className="row">
              <select
                style={{ flex: 1 }}
                value={status.selected_display_id || ""}
                onChange={(e) =>
                  runAction(() =>
                    invoke("select_display", { displayId: e.target.value })
                  )
                }
              >
                {status.displays.map((d) => (
                  <option key={d.id} value={d.id}>
                    #{d.index} {d.friendly_name} ({d.width}×{d.height} @{" "}
                    {d.refresh_rate_hz} Hz)
                    {d.likely_desview ? " — DESVIEW" : d.is_primary ? " — Primary" : ""}
                  </option>
                ))}
              </select>
            </div>

            <div className="segmented">
              <button
                className={activeMode === "software_mirror" ? "active" : ""}
                onClick={async () => {
                  const s = await invoke<AppSettings>("set_presentation_mode", {
                    mode: "software_mirror" as PresentationMode,
                  });
                  setSettings(s);
                }}
              >
                <Monitor size={14} />
                Software Mirror (GPU)
              </button>
              <button
                className={activeMode === "native_power_point" ? "active" : ""}
                onClick={async () => {
                  const s = await invoke<AppSettings>("set_presentation_mode", {
                    mode: "native_power_point" as PresentationMode,
                  });
                  setSettings(s);
                }}
              >
                <SlidersHorizontal size={14} />
                Native PowerPoint
              </button>
            </div>

            {activeMode === "native_power_point" && (
              <div className="info-note">
                <Info size={14} style={{ color: "var(--accent)", flexShrink: 0 }} />
                <span>
                  Use the Mirror / Flip button on your DESVIEW remote or OSD menu for
                  optical mirroring.
                </span>
              </div>
            )}
          </div>

          <div className="card">
            <div className="card-title">
              <span className="card-title-left">
                <Play size={15} className="card-title-icon" />
                3. Live Control
              </span>
              {status.slideshow_running && (
                <button
                  className={status.black_screen ? "active" : ""}
                  disabled={activeMode !== "software_mirror"}
                  style={{ padding: "4px 10px", fontSize: 11.5 }}
                  onClick={() =>
                    runAction(() =>
                      invoke("set_black_screen", { enabled: !status.black_screen })
                    )
                  }
                >
                  {status.black_screen ? <Eye size={13} /> : <EyeOff size={13} />}
                  {status.black_screen ? "Resume" : "Black Screen"}
                </button>
              )}
            </div>

            <div className="row" style={{ justifyContent: "space-between" }}>
              <div className="status-hero">
                <div
                  className={`hero-indicator ${
                    status.slideshow_running ? "live" : ""
                  }`}
                >
                  <span className="dot" />
                </div>
                <div>
                  <div className="slide-counter">
                    {status.slideshow_running
                      ? `Slide ${status.current_slide} / ${status.total_slides}`
                      : status.presentation_loaded
                        ? `Ready • ${status.total_slides} Slides`
                        : "Standby"}
                  </div>
                  <div className="slide-sub">
                    {status.slideshow_running
                      ? `Live on ${activeDisplay?.friendly_name || "Output Display"}`
                      : status.presentation_loaded
                        ? "Presentation ready to start"
                        : "Presentation not started"}
                  </div>
                </div>
              </div>

              {!status.slideshow_running ? (
                <button
                  className="primary lg"
                  disabled={!status.presentation_loaded}
                  onClick={() =>
                    runAction(() =>
                      invoke("start_presentation", {
                        mode: activeMode,
                        displayId: status.selected_display_id,
                      })
                    )
                  }
                >
                  <Play size={15} />
                  Start Presentation
                </button>
              ) : (
                <button
                  className="danger lg"
                  onClick={() => runAction(() => invoke("stop_presentation"))}
                >
                  <Square size={15} />
                  Stop
                </button>
              )}
            </div>

            <div className="progress-bar">
              <div className="progress-fill" style={{ width: `${progressPct}%` }} />
            </div>

            <div className="nav-main">
              <button
                className="lg"
                disabled={!status.slideshow_running || navBusy}
                onClick={(e) => {
                  e.currentTarget.blur();
                  runNavAction(() => invoke("previous_slide"));
                }}
              >
                <ChevronLeft size={17} />
                Previous
              </button>
              <button
                className="outline-accent lg"
                disabled={!status.slideshow_running || navBusy}
                onClick={(e) => {
                  e.currentTarget.blur();
                  runNavAction(() => invoke("next_slide"));
                }}
              >
                Next
                <ChevronRight size={17} />
              </button>
            </div>

            <div className="row" style={{ justifyContent: "space-between" }}>
              <div className="row">
                <button
                  disabled={!status.slideshow_running || navBusy}
                  onClick={(e) => {
                    e.currentTarget.blur();
                    runNavAction(() => invoke("first_slide"));
                  }}
                  title="First Slide (Home)"
                >
                  <ChevronsLeft size={14} />
                  First
                </button>
                <button
                  disabled={!status.slideshow_running || navBusy}
                  onClick={(e) => {
                    e.currentTarget.blur();
                    runNavAction(() => invoke("last_slide"));
                  }}
                  title="Last Slide (End)"
                >
                  Last
                  <ChevronsRight size={14} />
                </button>
              </div>
              <div className="row">
                <span style={{ fontSize: 12, color: "var(--muted)" }}>Slide</span>
                <input
                  type="number"
                  min={1}
                  max={Math.max(1, status.total_slides)}
                  value={jumpInput}
                  onChange={(e) => setJumpInput(e.target.value)}
                  style={{ width: 64, padding: "6px 8px" }}
                />
                {status.total_slides > 0 && (
                  <span style={{ fontSize: 12, color: "var(--muted)" }}>
                    / {status.total_slides}
                  </span>
                )}
                <button
                  disabled={!status.slideshow_running || navBusy}
                  onClick={(e) => {
                    e.currentTarget.blur();
                    const n = parseInt(jumpInput, 10);
                    if (n >= 1) {
                      runNavAction(() => invoke("jump_to_slide", { slide: n }));
                    }
                  }}
                >
                  Go
                </button>
              </div>
            </div>
          </div>
        </section>

        {/* RIGHT COLUMN: TELEPROMPTER ORIENTATION */}
        <section className="col">
          <div className="card" style={{ height: "100%" }}>
            <div className="card-title">
              <span className="card-title-left">
                <Monitor size={15} className="card-title-icon" />
                Teleprompter Orientation
              </span>
              <button
                onClick={() => runAction(() => invoke("reset_transform"))}
              >
                <RotateCcw size={13} />
                Reset
              </button>
            </div>

            <div className="preview-box">
              <div
                className="preview-slide"
                style={{
                  transform: previewTransform || "none",
                  opacity: status.black_screen ? 0.18 : 1,
                }}
              >
                <div style={{ fontSize: 9.5, color: "#64748b", letterSpacing: 0.6 }}>
                  MIRROR PREVIEW
                </div>
                <div
                  style={{
                    fontWeight: 800,
                    fontSize: 16,
                    color: "#007aff",
                    marginTop: 4,
                    letterSpacing: 0.3,
                  }}
                >
                  TELEPROMPT
                </div>
              </div>
              <div className="preview-badge">
                {[
                  status.transform.horizontal_mirror ? "Mirror H" : null,
                  status.transform.vertical_flip ? "Flip V" : null,
                  status.transform.rotation !== 0
                    ? `${status.transform.rotation}°`
                    : null,
                ]
                  .filter(Boolean)
                  .join(" • ") || "Normal (0°)"}
              </div>
            </div>

            <div className="switch-grid">
              <button
                type="button"
                role="switch"
                aria-checked={status.transform.horizontal_mirror}
                className={`switch-card ${
                  status.transform.horizontal_mirror ? "on" : ""
                }`}
                onClick={() =>
                  runAction(() =>
                    invoke("set_horizontal_mirror", {
                      enabled: !status.transform.horizontal_mirror,
                    })
                  )
                }
              >
                <span className="switch-label">
                  <FlipHorizontal size={15} />
                  Horizontal Mirror
                </span>
                <span
                  className={`apple-switch ${
                    status.transform.horizontal_mirror ? "on" : ""
                  }`}
                >
                  <span className="apple-switch-knob" />
                </span>
              </button>

              <button
                type="button"
                role="switch"
                aria-checked={status.transform.vertical_flip}
                className={`switch-card ${
                  status.transform.vertical_flip ? "on" : ""
                }`}
                onClick={() =>
                  runAction(() =>
                    invoke("set_vertical_flip", {
                      enabled: !status.transform.vertical_flip,
                    })
                  )
                }
              >
                <span className="switch-label">
                  <FlipVertical size={15} />
                  Vertical Flip
                </span>
                <span
                  className={`apple-switch ${
                    status.transform.vertical_flip ? "on" : ""
                  }`}
                >
                  <span className="apple-switch-knob" />
                </span>
              </button>
            </div>

            <div className="col" style={{ gap: 7 }}>
              <span style={{ fontSize: 12, color: "var(--muted)", fontWeight: 500 }}>
                Rotation
              </span>
              <div className="orient-grid">
                {([0, 90, 180, 270] as RotationDegrees[]).map((deg) => (
                  <button
                    key={deg}
                    className={status.transform.rotation === deg ? "active" : ""}
                    onClick={() =>
                      runAction(() => invoke("set_rotation", { degrees: deg }))
                    }
                  >
                    <RotateCw size={13} />
                    {deg}°
                  </button>
                ))}
              </div>
            </div>

            <div className="info-note" style={{ marginTop: "auto" }}>
              <Info size={14} style={{ color: "var(--accent)", flexShrink: 0 }} />
              <span>
                Changes apply instantly on the GPU without interrupting PowerPoint
                animations or video.
              </span>
            </div>
          </div>
        </section>
      </main>

      {/* SETTINGS & DIAGNOSTICS MODAL */}
      {showSettings && (
        <div className="modal-backdrop" onClick={() => setShowSettings(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="row" style={{ justifyContent: "space-between" }}>
              <strong style={{ fontSize: 15 }}>Settings & Diagnostics</strong>
              <button className="ghost" onClick={() => setShowSettings(false)}>
                <X size={16} />
              </button>
            </div>

            <div className="col" style={{ gap: 4 }}>
              <div className="toggle-line">
                <span>Scaling Mode</span>
                <select
                  value={status.transform.scaling}
                  onChange={(e) =>
                    runAction(() =>
                      invoke("set_scaling", {
                        mode: e.target.value as ScalingMode,
                        preserveAspectRatio: status.transform.preserve_aspect_ratio,
                      })
                    )
                  }
                >
                  <option value="fit">Fit (Preserve Aspect)</option>
                  <option value="fill">Fill (Crop)</option>
                  <option value="stretch">Stretch</option>
                  <option value="center">Center (1:1)</option>
                </select>
              </div>

              <div className="toggle-line">
                <span>Preserve Aspect Ratio</span>
                <AppleSwitchButton
                  checked={status.transform.preserve_aspect_ratio}
                  onClick={() =>
                    runAction(() =>
                      invoke("set_scaling", {
                        mode: status.transform.scaling,
                        preserveAspectRatio: !status.transform.preserve_aspect_ratio,
                      })
                    )
                  }
                />
              </div>

              <div className="toggle-line">
                <span>DESVIEW Window Always On Top</span>
                <AppleSwitchButton
                  checked={status.output_always_on_top}
                  onClick={() =>
                    runAction(() =>
                      invoke("set_output_always_on_top", {
                        enabled: !status.output_always_on_top,
                      })
                    )
                  }
                />
              </div>

              <div className="toggle-line">
                <span>Global Presentation Remote Hotkeys</span>
                <AppleSwitchButton
                  checked={status.global_hotkeys_enabled}
                  onClick={() => {
                    if (!settings) return;
                    runAction(() =>
                      invoke("set_global_hotkeys", {
                        enabled: !status.global_hotkeys_enabled,
                        bindings: settings.key_bindings,
                      })
                    );
                  }}
                />
              </div>
            </div>

            <div className="col">
              <strong style={{ fontSize: 11.5, color: "var(--muted)", letterSpacing: 0.5 }}>
                LIVE DIAGNOSTICS
              </strong>
              <div className="diag-grid">
                <div className="diag-box">
                  <div className="diag-label">Capture FPS</div>
                  <div className="diag-val">
                    {status.diagnostics.capture_fps.toFixed(1)}
                  </div>
                </div>
                <div className="diag-box">
                  <div className="diag-label">Render FPS</div>
                  <div className="diag-val">
                    {status.diagnostics.render_fps.toFixed(1)}
                  </div>
                </div>
                <div className="diag-box">
                  <div className="diag-label">Latency</div>
                  <div className="diag-val">
                    {status.diagnostics.capture_latency_ms.toFixed(2)} ms
                  </div>
                </div>
                <div className="diag-box">
                  <div className="diag-label">Capture Res</div>
                  <div className="diag-val">
                    {status.diagnostics.capture_width}×{status.diagnostics.capture_height}
                  </div>
                </div>
                <div className="diag-box">
                  <div className="diag-label">Output Res</div>
                  <div className="diag-val">
                    {status.diagnostics.output_width}×{status.diagnostics.output_height}
                  </div>
                </div>
                <div className="diag-box">
                  <div className="diag-label">Frame Drops</div>
                  <div className="diag-val">{status.diagnostics.frame_drops}</div>
                </div>
              </div>
              <div style={{ fontSize: 11.5, color: "var(--muted)", lineHeight: 1.5 }}>
                GPU: {status.diagnostics.gpu_adapter || "Detecting..."}
                <br />
                Logs: {logPath}
              </div>
            </div>

            <div className="row" style={{ justifyContent: "space-between" }}>
              <button onClick={() => runAction(() => invoke("restart_engine"))}>
                <RefreshCw size={14} />
                Restart Engine
              </button>
              <button
                onClick={async () => {
                  const s = await invoke<AppSettings>("reset_settings");
                  setSettings(s);
                  fetchStatus();
                }}
              >
                Reset All Settings
              </button>
            </div>
          </div>
        </div>
      )}

      {/* DISPLAY MANAGER MODAL */}
      {showDisplays && (
        <div className="modal-backdrop" onClick={() => setShowDisplays(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="row" style={{ justifyContent: "space-between" }}>
              <strong style={{ fontSize: 15 }}>Connected Displays</strong>
              <div className="row">
                <button
                  onClick={() => runAction(() => invoke("enumerate_displays"))}
                >
                  <RefreshCw size={13} />
                  Scan
                </button>
                <button className="ghost" onClick={() => setShowDisplays(false)}>
                  <X size={16} />
                </button>
              </div>
            </div>

            <div className="col">
              {status.displays.map((d) => {
                const selected = status.selected_display_id === d.id;
                return (
                  <div
                    key={d.id}
                    className={`display-row ${selected ? "selected" : ""}`}
                    onClick={() =>
                      runAction(() => invoke("select_display", { displayId: d.id }))
                    }
                  >
                    <div>
                      <div style={{ fontWeight: 600 }}>
                        #{d.index} {d.friendly_name}
                      </div>
                      <div style={{ fontSize: 11.5, color: "var(--muted)", marginTop: 2 }}>
                        {d.width}×{d.height} @ {d.refresh_rate_hz} Hz • Rotation{" "}
                        {d.orientation_deg}° • Bounds ({d.bounds_left},{" "}
                        {d.bounds_top})
                      </div>
                    </div>
                    <div className="row">
                      {d.likely_desview && (
                        <span className="pill ok">DESVIEW</span>
                      )}
                      {d.is_primary && <span className="pill">Primary</span>}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {/* ABOUT MODAL */}
      {showAbout && (
        <div className="modal-backdrop" onClick={() => setShowAbout(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="row" style={{ justifyContent: "space-between" }}>
              <div className="brand">
                <div className="brand-logo">TP</div>
                <div>
                  <div className="brand-title">TelePrompt PPT – DESVIEW Edition</div>
                  <div className="brand-sub">Version 1.0.0</div>
                </div>
              </div>
              <button className="ghost" onClick={() => setShowAbout(false)}>
                <X size={16} />
              </button>
            </div>

            <div className="info-note">
              <span>
                Native Microsoft PowerPoint presentation rendering via COM Automation,
                captured live with Windows Graphics Capture and mirrored on the GPU
                using Direct3D 11 for DESVIEW DT20, DT22, and DT24 teleprompters.
              </span>
            </div>

            <div style={{ fontSize: 12, color: "var(--text-2)", lineHeight: 1.6 }}>
              <strong>Supported Formats:</strong> PPT, PPTX, PPTM, PPS, PPSX, PPSM,
              POT, POTX, POTM, ODP (opened read-only; source files remain unchanged).
              <br />
              <strong>Keyboard Shortcuts:</strong> Right / Page Down (Next), Left /
              Page Up (Previous), Home (First), End (Last), B (Black Screen), Esc
              (Stop).
            </div>
          </div>
        </div>
      )}

      <footer className="app-footer">
        Software Developed by : Vaibhav Vithuray Naik
      </footer>
    </div>
  );
}

export default App;

function StatusPill({
  ok,
  warn,
  label,
}: {
  ok: boolean;
  warn?: boolean;
  label: string;
}) {
  const cls = ok ? "pill ok" : warn ? "pill warn" : "pill";
  return (
    <span className={cls}>
      <span className="dot" />
      {label}
    </span>
  );
}

function AppleSwitchButton({
  checked,
  onClick,
}: {
  checked: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      className="ghost"
      style={{ padding: 2 }}
      onClick={onClick}
    >
      <span className={`apple-switch ${checked ? "on" : ""}`}>
        <span className="apple-switch-knob" />
      </span>
    </button>
  );
}

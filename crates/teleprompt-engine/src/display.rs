use std::mem::size_of;
use teleprompt_ipc::DisplayInfo;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW,
    DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, ENUM_CURRENT_SETTINGS, HDC, HMONITOR,
    MONITORINFOEXW,
};

const MONITORINFOF_PRIMARY: u32 = 1;

fn utf16_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

unsafe extern "system" fn monitor_enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<DisplayInfo>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;

    if !GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
        return TRUE;
    }

    let device_name = utf16_to_string(&info.szDevice);
    let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;

    // Query adapter & monitor device strings
    let mut adapter_dev = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let mut adapter_name = String::new();
    let mut friendly_name = String::new();
    let mut connected = true;

    if EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut adapter_dev, 0).as_bool() {
        adapter_name = utf16_to_string(&adapter_dev.DeviceString);
        connected = (adapter_dev.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) != 0;

        let mut mon_dev = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut mon_dev, 1).as_bool() {
            let mon_str = utf16_to_string(&mon_dev.DeviceString);
            if !mon_str.is_empty() {
                friendly_name = mon_str;
            }
        }
    }

    if friendly_name.is_empty() {
        friendly_name = if is_primary {
            format!("Primary Display ({})", device_name.trim_start_matches(r"\\.\"))
        } else {
            format!("External Display ({})", device_name.trim_start_matches(r"\\.\"))
        };
    }

    // Query current resolution, refresh rate, orientation
    let mut devmode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let mut width = (info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left).max(0) as u32;
    let mut height = (info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top).max(0) as u32;
    let mut refresh_rate_hz = 60u32;
    let mut orientation_deg = 0u32;

    if EnumDisplaySettingsW(
        PCWSTR(info.szDevice.as_ptr()),
        ENUM_CURRENT_SETTINGS,
        &mut devmode,
    )
    .as_bool()
    {
        if devmode.dmPelsWidth > 0 && devmode.dmPelsHeight > 0 {
            width = devmode.dmPelsWidth;
            height = devmode.dmPelsHeight;
        }
        if devmode.dmDisplayFrequency > 0 {
            refresh_rate_hz = devmode.dmDisplayFrequency;
        }
        let orient = devmode.Anonymous1.Anonymous2.dmDisplayOrientation.0;
        orientation_deg = match orient {
            1 => 90,
            2 => 180,
            3 => 270,
            _ => 0,
        };
    }

    let upper_friendly = friendly_name.to_uppercase();
    let upper_adapter = adapter_name.to_uppercase();
    let likely_desview = upper_friendly.contains("DESVIEW")
        || upper_friendly.contains("DT20")
        || upper_friendly.contains("DT22")
        || upper_friendly.contains("DT24")
        || upper_adapter.contains("DESVIEW");

    let index = list.len() as u32 + 1;
    list.push(DisplayInfo {
        id: device_name,
        friendly_name,
        adapter_name,
        index,
        is_primary,
        is_external: !is_primary,
        likely_desview,
        width,
        height,
        refresh_rate_hz,
        orientation_deg,
        bounds_left: info.monitorInfo.rcMonitor.left,
        bounds_top: info.monitorInfo.rcMonitor.top,
        bounds_right: info.monitorInfo.rcMonitor.right,
        bounds_bottom: info.monitorInfo.rcMonitor.bottom,
        connected,
    });

    TRUE
}

pub fn enumerate_displays() -> Vec<DisplayInfo> {
    let mut list: Vec<DisplayInfo> = Vec::new();
    unsafe {
        let ptr = &mut list as *mut Vec<DisplayInfo> as isize;
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(monitor_enum_proc), LPARAM(ptr));
    }
    // Sort primary first or keep index order; also mark likely_desview if there is a single external monitor
    let external_count = list.iter().filter(|d| d.is_external && d.connected).count();
    if external_count == 1 && !list.iter().any(|d| d.likely_desview) {
        if let Some(ext) = list.iter_mut().find(|d| d.is_external && d.connected) {
            ext.likely_desview = true;
        }
    }
    list
}

pub fn find_display<'a>(displays: &'a [DisplayInfo], id: Option<&str>) -> Option<&'a DisplayInfo> {
    if let Some(target) = id {
        if let Some(found) = displays.iter().find(|d| d.id.eq_ignore_ascii_case(target)) {
            return Some(found);
        }
    }
    // Prefer likely DESVIEW, then any external, then primary
    displays
        .iter()
        .find(|d| d.likely_desview && d.connected)
        .or_else(|| displays.iter().find(|d| d.is_external && d.connected))
        .or_else(|| displays.iter().find(|d| d.is_primary))
        .or_else(|| displays.first())
}

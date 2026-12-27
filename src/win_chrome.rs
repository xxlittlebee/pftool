#![allow(dead_code)]
use super::*;
use std::sync::Arc;

#[repr(C)]
struct OsVerInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVerInfo) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

fn reg_str(name: &str) -> Option<String> {
    let sub: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0".encode_utf16().collect();
    let val: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            0x8000_0002u32 as isize,
            sub.as_ptr(),
            val.as_ptr(),
            2, // RRF_RT_REG_SZ
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut size,
        )
    };
    if rc != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]).trim().to_string())
}

fn reg_dword(name: &str) -> Option<u32> {
    let sub: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0".encode_utf16().collect();
    let val: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = 0u32;
    let mut size = 4u32;
    let rc = unsafe {
        RegGetValueW(
            0x8000_0002u32 as isize,
            sub.as_ptr(),
            val.as_ptr(),
            0x10, // RRF_RT_REG_DWORD
            std::ptr::null_mut(),
            &mut out as *mut u32 as *mut _,
            &mut size,
        )
    };
    if rc == 0 { Some(out) } else { None }
}

pub(super) fn os_subtitle() -> String {
    let mut vi = OsVerInfo { size: std::mem::size_of::<OsVerInfo>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
    let build = unsafe {
        if RtlGetVersion(&mut vi) == 0 { vi.build } else { 0 }
    };
    let family = if build >= 22000 { "Windows 11" } else if build > 0 { "Windows 10" } else { "Windows" };
    let pname = reg_str("ProductName").unwrap_or_else(|| family.to_string());
    let mut edition = pname.trim_start_matches("Windows 10").trim_start_matches("Windows 11").trim().to_string();
    if edition.is_empty() {
        if let Some(eid) = reg_str("EditionID") {
            edition = match eid.as_str() {
                "Professional" => "专业版".into(),
                "Core" => "家庭版".into(),
                "Enterprise" => "企业版".into(),
                "Education" => "教育版".into(),
                "ProfessionalWorkstation" => "专业工作站版".into(),
                other => other.to_string(),
            };
        }
    }
    let release = reg_str("DisplayVersion").or_else(|| reg_str("ReleaseId")).unwrap_or_default();
    let ubr = reg_dword("UBR");
    let arch = match std::env::consts::ARCH {
        "x86_64" => "64 位 (x64)",
        "x86" => "32 位 (x86)",
        "aarch64" => "ARM64",
        other => other,
    };
    let build_str = match ubr {
        Some(u) => format!("{build}.{u}"),
        None if build > 0 => format!("{build}"),
        None => reg_str("CurrentBuildNumber").unwrap_or_else(|| "未知".into()),
    };
    let rel_part = if release.is_empty() { String::new() } else { format!(" {release}") };
    format!("{family} {edition}{rel_part}（Build {build_str}，{arch}）  ·  先复制验证再清源")
        .replace("  ", " ")
}

pub(super) fn make_icon() -> Arc<egui::IconData> {
    let size = 64u32;
    let rgba = pftool::icon::render_rgba(size as usize);
    Arc::new(egui::IconData { rgba, width: size, height: size })
}

pub(super) fn apply_rounded_corners() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId};
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() && GetWindowTextLengthW(hwnd) > 0 {
            *(lp as *mut isize) = hwnd as isize;
            return 0;
        }
        1
    }
    let mut found: isize = 0;
    unsafe {
        EnumWindows(Some(cb), &mut found as *mut isize as isize);
        if found != 0 {
            use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
            type DwmFn = unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const std::ffi::c_void, u32) -> i32;
            let lib = LoadLibraryA(b"dwmapi.dll\0".as_ptr());
            if !lib.is_null() {
                if let Some(sym) = GetProcAddress(lib, b"DwmSetWindowAttribute\0".as_ptr()) {
                    let f: DwmFn = std::mem::transmute(sym);
                    let hwnd = found as *mut std::ffi::c_void;
                    let pref: u32 = 2; // DWMWCP_ROUND：Win11 圆角
                    f(hwnd, 33, &pref as *const u32 as *const _, 4);
                }
            }
        }
    }
}

pub(super) fn initial_center_logical() -> (f32, f32) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    unsafe {
        // 先把本进程设为 DPI 感知，确保 GetDpiForSystem 返回真实缩放（如 144 = 150%）
        let u32lib = LoadLibraryA(b"user32.dll\0".as_ptr());
        if !u32lib.is_null() {
            type SetAware = unsafe extern "system" fn() -> i32;
            type GetSysDpi = unsafe extern "system" fn() -> u32;
            if let Some(p) = GetProcAddress(u32lib, b"SetProcessDPIAware\0".as_ptr()) {
                let f: SetAware = std::mem::transmute(p);
                f();
            }
            let dpi = if let Some(p) = GetProcAddress(u32lib, b"GetDpiForSystem\0".as_ptr()) {
                let f: GetSysDpi = std::mem::transmute(p);
                f()
            } else { 96 };
            let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
            let _ = MONITOR_DEFAULTTOPRIMARY;
            let mon = MonitorFromPoint(POINT { x: 1, y: 1 }, MONITOR_DEFAULTTOPRIMARY);
            if !mon.is_null() {
                let z = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, rcMonitor: z, rcWork: z, dwFlags: 0 };
                if GetMonitorInfoW(mon, &mut mi) != 0 {
                    let mw = (mi.rcWork.right - mi.rcWork.left) as f32;
                    let mh = (mi.rcWork.bottom - mi.rcWork.top) as f32;
                    let phys_w = 900.0 * scale;
                    let phys_h = 628.0 * scale;
                    let px = mi.rcWork.left as f32 + (mw - phys_w) / 2.0;
                    let py = mi.rcWork.top as f32 + (mh - phys_h) / 2.0;
                    return (px / scale, py / scale);
                }
            }
        }
    }
    (680.0, 300.0)
}

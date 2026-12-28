//! 文件夹自定义图标支持：通过 Windows 标准 desktop.ini 机制设置/恢复文件夹图标，
//! 并从系统 DLL（如 imageres.dll）或本地 .ico 提取图标像素供 egui 预览。
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_SYSTEM,
};
use windows_sys::Win32::UI::Shell::{ExtractIconExW, SHChangeNotify, SHCNE_UPDATEITEM, SHCNE_UPDATEDIR, SHCNF_PATHW};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL};

/// 默认推荐图标：imageres.dll 正数资源 ID #179（青绿色文件夹）。
pub const RECOMMENDED_ICON_INDEX: i32 = 179;

/// 主界面六个文件夹卡片各自对应的 Win11 原生图标资源 ID（顺序：桌面/文档/下载/图片/音乐/视频）。
pub const CARD_ICON_RESOURCE_IDS: [i32; 6] = [183, 112, 184, 113, 108, 189];

pub fn recommended_icon_ref() -> String {
    system_imageres_ref(RECOMMENDED_ICON_INDEX)
}

pub fn native_imageres_ref(resource_id: i32) -> String {
    system_imageres_ref(-resource_id.abs())
}

pub fn system_imageres_ref(index: i32) -> String {
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{}\\System32\\imageres.dll,{}", sysroot, index)
}

fn expand_icon_env(s: &str) -> String {
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let lower = s.to_ascii_lowercase();
    let key = "%systemroot%";
    if let Some(pos) = lower.find(key) {
        format!("{}{}{}", &s[..pos], sysroot.trim_end_matches('\\'), &s[pos + key.len()..])
    } else {
        s.to_string()
    }
}

/// 写入 desktop.ini 时使用 %SystemRoot% 便携路径，避免 Windows 装在其他盘时换机失效。
pub fn to_portable_icon_ref(source: &str) -> String {
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let prefix = format!("{}\\", sysroot.trim_end_matches('\\'));
    // 用安全切片避免前缀字节数落在多字节中文字符内部时 panic（如 D:\我的图标\a.ico,0）
    if let Some(head) = source.get(..prefix.len()) {
        if source.len() > prefix.len() && head.eq_ignore_ascii_case(&prefix) {
            if let Some(rest) = source.get(prefix.len()..) {
                return format!("%SystemRoot%\\{}", rest);
            }
        }
    }
    source.to_string()
}

/// 图标源格式为 "路径,索引"（例如 ...\imageres.dll,83），也允许直接传 .ico 路径；内部展开 %SystemRoot%。
pub fn split_icon_source(source: &str) -> (String, i32) {
    if let Some((p, idx)) = source.rsplit_once(',') {
        if let Ok(n) = idx.trim().parse::<i32>() {
            return (expand_icon_env(p.trim()), n);
        }
    }
    (expand_icon_env(source.trim()), 0)
}

pub fn short_icon_label(source: &str) -> String {
    let (p, idx) = split_icon_source(source);
    let name = Path::new(&p)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or(p);
    format!("{} (#{})", name, idx)
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 提取图标为 size x size RGBA 像素（GDI 输出预乘 alpha，供 egui from_rgba_premultiplied 使用）。
pub fn extract_icon_rgba(source: &str, size: u32) -> Option<Vec<u8>> {
    let (path_str, index) = split_icon_source(source);
    let wpath = wide_null(&path_str);
    let mut hicon: *mut std::ffi::c_void = ptr::null_mut();
    unsafe {
        let got = ExtractIconExW(wpath.as_ptr(), index, &mut hicon, ptr::null_mut(), 1);
        if got == 0 || hicon.is_null() {
            return None;
        }
        let hdc = CreateCompatibleDC(ptr::null_mut());
        if hdc.is_null() {
            DestroyIcon(hicon);
            return None;
        }
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // 负值 = 自上而下 DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };
        let hbmp = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if hbmp.is_null() || bits.is_null() {
            DeleteDC(hdc);
            DestroyIcon(hicon);
            return None;
        }
        let old = SelectObject(hdc, hbmp as *mut std::ffi::c_void);
        DrawIconEx(hdc, 0, 0, hicon, size as i32, size as i32, 0, ptr::null_mut(), DI_NORMAL);
        let raw = std::slice::from_raw_parts(bits as *const u8, (size * size * 4) as usize);
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for px in raw.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        SelectObject(hdc, old);
        DeleteObject(hbmp as *mut std::ffi::c_void);
        DeleteDC(hdc);
        DestroyIcon(hicon);
        Some(rgba)
    }
}

fn desktop_ini_path(folder: &Path) -> PathBuf {
    folder.join("desktop.ini")
}

fn read_ini_text(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else { return String::new() };
    crate::core::decode_text_bytes(&bytes)
}

/// 遇到属性/文件写入拒绝访问时附加的排查提示（提醒杀毒信任区只管查杀扫描）。
const AV_HINT: &str = "可能被火绒等安全软件拦截，请在主动防御/防勒索防护中放行本程序（仅加入杀毒信任区可能无效），或临时关闭防护后重试";

fn last_error_text() -> String {
    let code = unsafe { GetLastError() } as i32;
    std::io::Error::from_raw_os_error(code).to_string()
}

fn set_attrs_checked(path: &Path, attrs: u32, action: &str) -> Result<(), String> {
    let wp = wide_null(&path.to_string_lossy());
    let ok = unsafe { SetFileAttributesW(wp.as_ptr(), attrs) };
    if ok == 0 {
        return Err(format!("{}（{}）失败：{}；{}", action, path.display(), last_error_text(), AV_HINT));
    }
    Ok(())
}

fn write_ini_text(path: &Path, text: &str) -> Result<(), String> {
    // 原子 rename 覆盖前先把旧文件清成普通属性（隐藏/系统/只读属性会导致 Windows 拒绝覆盖）
    if path.exists() {
        set_attrs_checked(path, 0x80, "清除 desktop.ini 原属性")?;
    }
    let norm = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let bytes: Vec<u8> = if norm.is_ascii() {
        norm.into_bytes()
    } else {
        let mut buf = vec![0xFF, 0xFE];
        for u in norm.encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf
    };
    crate::core::write_bytes_atomic(path, &bytes).map_err(|e| format!("写入 desktop.ini 失败：{}；{}", e, AV_HINT))
}

fn is_icon_key_line(line: &str) -> bool {
    let l = line.trim_start().to_ascii_lowercase();
    l.starts_with("iconresource=") || l.starts_with("iconfile=") || l.starts_with("iconindex=")
}

pub fn parse_icon_from_desktop_ini(text: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim();
        if let Some((k, v)) = l.split_once('=') {
            if k.trim().eq_ignore_ascii_case("iconresource") && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
            if k.trim().eq_ignore_ascii_case("iconfile") && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// 去掉所有图标相关键，同时保留 [.ShellClassInfo] 等原有区段与其他配置（如 LocalizedResourceName）。
pub fn strip_icon_lines(text: &str) -> String {
    let mut out: Vec<&str> = text.lines().filter(|l| !is_icon_key_line(l)).collect();
    while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        out.pop();
    }
    out.join("\r\n")
}

pub fn ini_has_only_empty_shellclassinfo(stripped: &str) -> bool {
    stripped
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .all(|l| l.eq_ignore_ascii_case("[.ShellClassInfo]"))
}

fn apply_ini(folder: &Path, content: Option<&str>) -> Result<(), String> {
    let ini = desktop_ini_path(folder);
    match content {
        Some(body) => {
            // write_ini_text 内部会先检查并清除原只读/隐藏属性后再原子写入
            write_ini_text(&ini, body)?;
            // 属性：隐藏 + 系统（0x2 | 0x4），让 Explorer 正常读取
            set_attrs_checked(&ini, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM, "设置 desktop.ini 隐藏/系统属性")?;
        }
        None => {
            if ini.exists() {
                set_attrs_checked(&ini, 0x80, "清除 desktop.ini 原属性")?;
                fs::remove_file(&ini).map_err(|e| format!("移除 desktop.ini（{}）失败：{}；{}", ini.display(), e, AV_HINT))?;
            }
        }
    }
    Ok(())
}

fn notify_folder_changed(folder: &Path) {
    let w = wide_null(&folder.to_string_lossy());
    unsafe {
        SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, w.as_ptr() as *const _, ptr::null());
    }
}

fn notify_name_changed(folder: &Path) {
    notify_folder_changed(folder);
    if let Some(parent) = folder.parent() {
        let wp = wide_null(&parent.to_string_lossy());
        unsafe {
            SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, wp.as_ptr() as *const _, ptr::null());
        }
    }
}

fn set_folder_readonly_flag(folder: &Path, readonly: bool, action: &str) -> Result<(), String> {
    let wpath = wide_null(&folder.to_string_lossy());
    unsafe {
        let cur = GetFileAttributesW(wpath.as_ptr());
        if cur == u32::MAX {
            return Err(format!("{}（{}）失败：读取当前文件夹属性出错 {}；{}", action, folder.display(), last_error_text(), AV_HINT));
        }
        let next = if readonly { cur | FILE_ATTRIBUTE_READONLY } else { cur & !FILE_ATTRIBUTE_READONLY };
        if SetFileAttributesW(wpath.as_ptr(), next) == 0 {
            return Err(format!("{}（{}）失败：{}；{}", action, folder.display(), last_error_text(), AV_HINT));
        }
    }
    Ok(())
}

fn mark_folder_for_ini(folder: &Path) -> Result<(), String> {
    set_folder_readonly_flag(folder, true, "设置文件夹只读标记")
}

// ---- 自定义显示名称（LocalizedResourceName）：只改资源管理器显示名，真实目录名与路径不变 ----

fn is_name_key_line(line: &str) -> bool {
    line.trim_start().to_ascii_lowercase().starts_with("localizedresourcename=")
}

fn strip_name_lines(text: &str) -> String {
    let mut out: Vec<&str> = text.lines().filter(|l| !is_name_key_line(l)).collect();
    while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        out.pop();
    }
    out.join("\r\n")
}

fn get_name_line(text: &str) -> String {
    text.lines().find(|l| is_name_key_line(l)).map(|l| l.trim().to_string()).unwrap_or_default()
}

fn name_backup_file() -> Result<PathBuf, String> {
    let dir = match std::env::var_os("PFT_NAME_BACKUP_DIR") {
        Some(custom) => PathBuf::from(custom),
        None => {
            let base = std::env::var_os("LOCALAPPDATA").ok_or("找不到 LOCALAPPDATA")?;
            PathBuf::from(base).join("pftool")
        }
    };
    fs::create_dir_all(&dir).map_err(|e| format!("创建应用数据目录失败：{}", e))?;
    Ok(dir.join("display_name_backup.tsv"))
}

fn read_name_backups() -> Vec<(String, String)> {
    let Ok(f) = name_backup_file() else { return Vec::new() };
    fs::read_to_string(f)
        .map(|t| t.lines().filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string()))).collect())
        .unwrap_or_default()
}

fn write_name_backups(items: &[(String, String)]) -> Result<(), String> {
    let f = name_backup_file()?;
    let body: String = items.iter().map(|(k, v)| format!("{}\t{}\n", k, v)).collect();
    crate::core::write_bytes_atomic(&f, body.as_bytes()).map_err(|e| format!("写入名称备份失败：{}", e))
}

pub fn set_folder_display_name(folder: &Path, name: &str) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("目标文件夹不存在：{}", folder.display()));
    }
    let clean_name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if clean_name.is_empty() {
        return Err("显示名称不能为空".into());
    }
    let folder_key = folder.to_string_lossy().to_string();
    let ini_path = desktop_ini_path(folder);
    let old = read_ini_text(&ini_path);

    // 第一次覆盖前备份原 LocalizedResourceName 行（保留真实原始值，便于精确恢复）
    let mut backups = read_name_backups();
    if !backups.iter().any(|(k, _)| k.eq_ignore_ascii_case(&folder_key)) {
        let orig = get_name_line(&old).replace(['\t', '\r', '\n'], "");
        backups.push((folder_key, orig));
        write_name_backups(&backups)?;
    }

    let mut stripped = strip_name_lines(&old);
    if !stripped.to_ascii_lowercase().contains("[.shellclassinfo]") {
        if !stripped.is_empty() { stripped.push_str("\r\n"); }
        stripped.push_str("[.ShellClassInfo]");
    }
    let body = format!("{}\r\nLocalizedResourceName={}\r\n", stripped.trim_end(), clean_name);
    apply_ini(folder, Some(&body))?;
    let ro_res = mark_folder_for_ini(folder);
    notify_name_changed(folder);
    ro_res.map_err(|e| format!("desktop.ini 已写入，但{}", e))?;
    Ok(())
}

pub fn clear_folder_display_name(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("目标文件夹不存在：{}", folder.display()));
    }
    let folder_key = folder.to_string_lossy().to_string();
    let mut backups = read_name_backups();
    let idx = backups.iter().position(|(k, _)| k.eq_ignore_ascii_case(&folder_key));
    let orig_line = idx.map(|i| backups.remove(i).1);
    if idx.is_some() {
        write_name_backups(&backups)?;
    }

    let ini_path = desktop_ini_path(folder);
    if ini_path.exists() {
        let old = read_ini_text(&ini_path);
        let mut stripped = strip_name_lines(&old);
        if let Some(orig) = orig_line.as_ref().filter(|s| !s.trim().is_empty()) {
            stripped.push_str("\r\n");
            stripped.push_str(orig);
        }
        let non_header = stripped.lines().map(|l| l.trim()).any(|l| !l.is_empty() && !l.eq_ignore_ascii_case("[.ShellClassInfo]"));
        if !non_header {
            apply_ini(folder, None)?;
        } else {
            apply_ini(folder, Some(&format!("{}\r\n", stripped.trim_end())))?;
        }
        // 若只剩图标配置则继续保留只读标记；若 ini 已清空则去掉只读标记，恢复普通目录属性
        let ro_res = set_folder_readonly_flag(folder, non_header, if non_header { "保留文件夹只读标记" } else { "清除文件夹只读标记" });
        notify_name_changed(folder);
        ro_res.map_err(|e| format!("desktop.ini 名称配置已更新，但{}", e))?;
    } else {
        notify_name_changed(folder);
    }
    Ok(())
}

pub fn get_folder_icon(folder: &Path) -> Option<String> {
    let ini = desktop_ini_path(folder);
    if !ini.exists() {
        return None;
    }
    parse_icon_from_desktop_ini(&read_ini_text(&ini)).map(|s| expand_icon_env(&s))
}

pub fn set_folder_icon(folder: &Path, icon_source: &str) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("目标文件夹不存在：{}", folder.display()));
    }
    let old = read_ini_text(&desktop_ini_path(folder));
    let mut stripped = strip_icon_lines(&old);
    if !stripped.to_ascii_lowercase().contains("[.shellclassinfo]") {
        if !stripped.is_empty() {
            stripped.push_str("\r\n");
        }
        stripped.push_str("[.ShellClassInfo]");
    }
    let body = format!("{}\r\nIconResource={}\r\n", stripped.trim_end(), to_portable_icon_ref(icon_source.trim()));
    apply_ini(folder, Some(&body))?;
    // 文件夹只读位是 Explorer 识别 desktop.ini 自定义图标的标志（不影响日常新建/写入文件）
    let ro_res = set_folder_readonly_flag(folder, true, "设置文件夹只读标记");
    notify_name_changed(folder);
    ro_res.map_err(|e| format!("desktop.ini 已写入，但{}", e))?;
    Ok(())
}

pub fn clear_folder_icon(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("目标文件夹不存在：{}", folder.display()));
    }
    let ini_path = desktop_ini_path(folder);
    let mut keep_readonly_flag = false;
    if ini_path.exists() {
        let old = read_ini_text(&ini_path);
        let stripped = strip_icon_lines(&old);
        keep_readonly_flag = !stripped.trim().is_empty() && !ini_has_only_empty_shellclassinfo(&stripped);
        if !keep_readonly_flag {
            apply_ini(folder, None)?;
        } else {
            apply_ini(folder, Some(&format!("{}\r\n", stripped)))?;
        }
    }
    // 若仍保留 LocalizedResourceName 等 desktop.ini 配置，必须保留只读标记让 Explorer 继续读取
    let ro_res = set_folder_readonly_flag(folder, keep_readonly_flag, if keep_readonly_flag { "保留文件夹只读标记" } else { "清除文件夹只读标记" });
    notify_folder_changed(folder);
    ro_res.map_err(|e| format!("desktop.ini 图标配置已更新，但{}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_ref_roundtrip_and_strip_preserves_other_keys() {
        let src = "C:\\Windows\\System32\\imageres.dll,83";
        let text = format!("[.ShellClassInfo]\r\nLocalizedResourceName=MyFolder\r\nIconResource={}\r\nIconIndex=83\r\n", src);
        assert_eq!(parse_icon_from_desktop_ini(&text).unwrap(), src);
        let cleaned = strip_icon_lines(&text);
        assert!(!cleaned.contains("IconResource="));
        assert!(!cleaned.contains("IconIndex="));
        assert!(cleaned.contains("LocalizedResourceName=MyFolder"));
        assert!(parse_icon_from_desktop_ini(&cleaned).is_none());
    }

    #[test]
    fn pure_icon_only_ini_is_cleanly_detected_for_removal() {
        let s = "[.ShellClassInfo]\r\nIconResource=C:\\Windows\\System32\\imageres.dll,83\r\n";
        let stripped = strip_icon_lines(s);
        assert!(ini_has_only_empty_shellclassinfo(&stripped));
        let (p, i) = split_icon_source("C:\\Windows\\System32\\imageres.dll,83");
        assert_eq!(i, 83);
        assert!(p.ends_with("imageres.dll"));
    }

    #[test]
    fn display_name_strip_keeps_icon_and_other_lines() {
        let src = "[.ShellClassInfo]\r\nLocalizedResourceName=iceshell\r\nIconResource=C:\\Windows\\System32\\imageres.dll,83\r\nInfoTip=hi\r\n";
        let s = strip_name_lines(src);
        assert!(!s.contains("LocalizedResourceName="));
        assert!(s.contains("IconResource="));
        assert!(s.contains("InfoTip=hi"));
        assert_eq!(get_name_line(src), "LocalizedResourceName=iceshell");
    }

    #[test]
    fn portable_icon_ref_never_panics_on_multibyte_boundary() {
        assert_eq!(to_portable_icon_ref("D:\\我的图标\\a.ico,0"), "D:\\我的图标\\a.ico,0");
        assert_eq!(to_portable_icon_ref("D:\\图\\标\\x.ico"), "D:\\图\\标\\x.ico");
        let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let src = format!("{}\\System32\\imageres.dll,9", sysroot.trim_end_matches('\\'));
        assert_eq!(to_portable_icon_ref(&src), "%SystemRoot%\\System32\\imageres.dll,9");
    }

    #[test]
    fn clear_icon_keeps_name_and_readonly_flag_and_gbk_ini_readable() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("pft-tests")
            .join(format!("pft_icon_flag_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        let bak_dir = dir.join("bak");
        std::env::set_var("PFT_NAME_BACKUP_DIR", &bak_dir);

        // 先放入一份 GBK(ANSI) 编码的 desktop.ini，验证读取不误伤中文
        fs::write(dir.join("desktop.ini"), b"[.ShellClassInfo]\r\nInfoTip=\xD6\xD0\xCE\xC4\r\n").unwrap();
        assert!(read_ini_text(&dir.join("desktop.ini")).contains("InfoTip=中文"));
        // 用覆盖写重置 ini（部分安全软件会拦截删除却返回成功，覆盖写最可靠）
        write_ini_text(&dir.join("desktop.ini"), "[.ShellClassInfo]\r\n").unwrap();
        assert!(!read_ini_text(&dir.join("desktop.ini")).contains("InfoTip"));

        set_folder_display_name(&dir, "测试名").unwrap();
        set_folder_icon(&dir, "C:\\Windows\\System32\\imageres.dll,9").unwrap();
        clear_folder_icon(&dir).unwrap();
        let left = read_ini_text(&dir.join("desktop.ini"));
        assert!(left.contains("LocalizedResourceName=测试名"), "只清图标时名称必须保留：{}", left);
        assert!(parse_icon_from_desktop_ini(&left).is_none());
        let w = wide_null(&dir.to_string_lossy());
        let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
        assert_ne!(attrs & FILE_ATTRIBUTE_READONLY, 0, "仍有名称配置时保留只读标记");

        clear_folder_display_name(&dir).unwrap();
        let attrs2 = unsafe { GetFileAttributesW(w.as_ptr()) };
        assert_eq!(attrs2 & FILE_ATTRIBUTE_READONLY, 0, "全部清完后恢复普通目录属性");
        std::env::remove_var("PFT_NAME_BACKUP_DIR");
        let _ = fs::remove_dir_all(&dir);
    }
}

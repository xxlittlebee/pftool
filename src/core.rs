use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;

use windows_sys::core::{GUID, PWSTR};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
const DRIVE_FIXED_KIND: u32 = 3;
use windows_sys::Win32::System::Com::{CoTaskMemFree, COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::UI::Shell::{
    SHGetKnownFolderPath, SHSetKnownFolderPath, FOLDERID_Desktop, FOLDERID_Documents,
    FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_CREATE,
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_PATHW,
};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;

#[derive(Clone)]
pub struct FolderSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub folder_name: &'static str,
    pub guid: GUID,
}

pub fn specs() -> Vec<FolderSpec> {
    vec![
        FolderSpec { key: "Desktop", label: "桌面", folder_name: "Desktop", guid: FOLDERID_Desktop },
        FolderSpec { key: "Documents", label: "文档", folder_name: "Documents", guid: FOLDERID_Documents },
        FolderSpec { key: "Downloads", label: "下载", folder_name: "Downloads", guid: FOLDERID_Downloads },
        FolderSpec { key: "Pictures", label: "图片", folder_name: "Pictures", guid: FOLDERID_Pictures },
        FolderSpec { key: "Music", label: "音乐", folder_name: "Music", guid: FOLDERID_Music },
        FolderSpec { key: "Videos", label: "视频", folder_name: "Videos", guid: FOLDERID_Videos },
    ]
}

pub fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(p, len);
    let out = String::from_utf16_lossy(slice);
    CoTaskMemFree(p as *mut core::ffi::c_void);
    out
}

pub fn init_com() {
    unsafe {
        CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
}

pub fn known_path_with_flags(spec: &FolderSpec, flags: u32) -> Result<PathBuf, String> {
    unsafe {
        let mut p: PWSTR = ptr::null_mut();
        let hr = SHGetKnownFolderPath(&spec.guid as *const GUID, flags, ptr::null_mut(), &mut p as *mut PWSTR);
        if hr < 0 {
            return Err(format!("读取 {} 路径失败 (HRESULT 0x{:08X})", spec.label, hr as u32));
        }
        let s = pwstr_to_string(p);
        if s.is_empty() {
            return Err(format!("系统返回的 {} 路径为空", spec.label));
        }
        Ok(PathBuf::from(s))
    }
}

pub fn current_path(spec: &FolderSpec) -> Result<PathBuf, String> {
    known_path_with_flags(spec, 0)
}

/// 返回 Windows 默认个人目录（%USERPROFILE%\<英文名>）。
/// 不用 KF_FLAG_DEFAULT_PATH：在已重定向过的 Win11 上实测它会返回当前路径而非初始默认路径。
pub fn default_windows_path(spec: &FolderSpec) -> Result<PathBuf, String> {
    let base = std::env::var_os("USERPROFILE").ok_or("找不到 USERPROFILE 环境变量")?;
    Ok(PathBuf::from(base).join(spec.folder_name))
}

pub fn set_known_path(spec: &FolderSpec, path: &Path) -> Result<(), String> {
    let s = path.to_string_lossy().replace('/', "\\");
    let w = wide_null(&s);
    unsafe {
        let hr = SHSetKnownFolderPath(&spec.guid as *const GUID, KF_FLAG_CREATE as u32, ptr::null_mut(), w.as_ptr());
        if hr < 0 {
            return Err(format!("写入 {} 的指向失败 (HRESULT 0x{:08X})", spec.label, hr as u32));
        }
    }
    Ok(())
}

pub fn notify_shell_changed() {
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, ptr::null(), ptr::null());
    }
}

/// 在重定向后对变更目录本身及其父目录发精确的刷新通知（比只发关联变化广播语义更贴切）。
pub fn notify_paths_changed(paths: &[Option<String>]) {
    unsafe {
        for item in paths.iter().flatten() {
            let w = wide_null(item);
            SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, w.as_ptr() as *const _, ptr::null());
            if let Some(parent) = Path::new(item).parent() {
                let wp = wide_null(&parent.to_string_lossy());
                SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, wp.as_ptr() as *const _, ptr::null());
            }
        }
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(code_page: u32, flags: u32, src: *const i8, src_len: i32, dst: *mut u16, dst_len: i32) -> i32;
}

/// 兼容读取 UTF-16LE/BE（带 BOM）、UTF-8（带或不带 BOM）与中文系统 ANSI(GBK/CP936) 文本。
pub fn decode_text_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    let body = if bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF { &bytes[3..] } else { bytes };
    if let Ok(s) = std::str::from_utf8(body) {
        return s.to_string();
    }
    // 非 UTF-8 字节流按中文 Windows 默认 ANSI 代码页 CP936 解码，避免改写旧 GBK desktop.ini / ini 时中文变乱码
    if body.is_empty() { return String::new(); }
    unsafe {
        let len = MultiByteToWideChar(936, 0, body.as_ptr() as *const i8, body.len() as i32, ptr::null_mut(), 0);
        if len > 0 {
            let mut buf = vec![0u16; len as usize];
            let got = MultiByteToWideChar(936, 0, body.as_ptr() as *const i8, body.len() as i32, buf.as_mut_ptr(), len);
            if got > 0 {
                buf.truncate(got as usize);
                return String::from_utf16_lossy(&buf);
            }
        }
    }
    String::from_utf8_lossy(body).to_string()
}

/// 先写同目录临时文件再原子替换，避免写一半断电/崩溃导致 ini 被截断。
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".pftmp");
    let tmp = PathBuf::from(tmp_os);
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件 {} 失败：{}", tmp.display(), e))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("原子替换 {} 失败：{}", path.display(), e));
    }
    Ok(())
}

/// 严格校验六个个人文件夹当前同属一个安全独立的父目录（手动设置图标/显示名与迁移后自动加图标共用同一套规则）。
pub fn unified_personal_root(current: &[Option<String>]) -> Result<PathBuf, String> {
    let sp = specs();
    let mut root: Option<PathBuf> = None;
    for idx in 0..6 {
        let label = sp[idx].label;
        let s = current.get(idx).and_then(|c| c.as_ref())
            .ok_or_else(|| format!("尚未读取到{}的当前路径，请刷新路径后重试", label))?;
        let parent = Path::new(s).parent()
            .ok_or_else(|| format!("{}路径 {} 没有上级目录", label, s))?.to_path_buf();
        match &root {
            None => root = Some(parent),
            Some(r) if norm_components(r) == norm_components(&parent) => {}
            Some(_) => return Err("当前六个文件夹不在同一个父目录下，没有统一的个人根目录（仅部分迁移时为避免把图标加到旧目录，自动图标也会跳过）".into()),
        }
    }
    let r = root.ok_or_else(|| "未能确定个人根目录".to_string())?;
    if let Some(reason) = personal_root_guard_error(&r) {
        return Err(reason);
    }
    Ok(r)
}

/// 校验某目录能否作为“六个个人文件夹共同根目录”去写 desktop.ini（图标/显示名），返回 Some(原因) 表示禁止。
pub fn personal_root_guard_error(dir: &Path) -> Option<String> {
    if !dir.is_absolute() || dir.file_name().is_none() {
        return Some("目标位于磁盘根目录或相对路径，不能作为个人根目录整体改图标/名称".into());
    }
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let d = norm(dir);
    if let Ok(up) = std::env::var("USERPROFILE") {
        if d == norm(&PathBuf::from(up)) {
            return Some(format!("当前六个文件夹的直接上级是 Windows 用户目录 {}（%USERPROFILE%）；为避免把整个用户配置目录改名为「个人」，请先把文件夹迁移到独立个人目录（如 D:\\Personal）再设置", dir.display()));
        }
    }
    for key in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
        if let Ok(v) = std::env::var(key) {
            let base = norm(&PathBuf::from(v));
            if !base.is_empty() && (d == base || d.starts_with(&(base.clone() + "\\"))) {
                return Some(format!("目标位于系统/程序目录 {} 内，已拒绝写入", dir.display()));
            }
        }
    }
    None
}

fn norm_components(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// 词法规范化（不解析盘符联接点），去除 `.` 和多余的 `..`。
pub fn lexical_clean(p: &Path) -> PathBuf {
    let mut prefix: Option<OsString> = None;
    let mut rooted = false;
    let mut parts: Vec<OsString> = Vec::new();
    for c in p.components() {
        match c {
            Component::Prefix(pr) => prefix = Some(pr.as_os_str().to_os_string()),
            Component::RootDir => { rooted = true; }
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.last().map(|s| s != "..").unwrap_or(false) {
                    parts.pop();
                } else if !rooted {
                    parts.push(OsString::from(".."));
                }
            }
            Component::Normal(s) => parts.push(s.to_os_string()),
        }
    }
    let mut out = PathBuf::new();
    if let Some(pr) = prefix { out.push(pr); }
    if rooted { out.push("\\"); }
    for part in parts { out.push(part); }
    out
}

fn normal_count(p: &Path) -> usize {
    p.components().filter(|c| matches!(c, Component::Normal(_))).count()
}

fn is_subpath(child: &Path, parent: &Path) -> bool {
    let c = norm_components(child);
    let p = norm_components(parent);
    c.len() >= p.len() && c[..p.len()] == p[..]
}

pub fn drive_root_of(path: &Path) -> Option<PathBuf> {
    let mut iter = path.components();
    if let Component::Prefix(pr) = iter.next()? {
        let rest = path.components().filter(|c| matches!(c, Component::RootDir));
        let mut root = PathBuf::from(pr.as_os_str());
        if rest.count() > 0 { root.push("\\"); }
        return Some(root);
    }
    None
}

pub fn same_drive(a: &Path, b: &Path) -> bool {
    drive_root_of(a).map(|x| x.to_string_lossy().to_lowercase())
        == drive_root_of(b).map(|x| x.to_string_lossy().to_lowercase())
}

pub fn is_fixed_local_drive(path: &Path) -> Result<(), String> {
    if path.to_string_lossy().starts_with("\\\\") {
        return Err("不支持 UNC 网络共享路径作为个人文件夹目标".to_string());
    }
    let root = drive_root_of(path).ok_or_else(|| format!("无法识别盘符：{}", path.display()))?;
    let w = wide_null(&root.to_string_lossy());
    let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
    if kind != DRIVE_FIXED_KIND {
        return Err(format!("目标必须位于本地固定磁盘（{} 不是固定磁盘，防止拔出后路径失效）", root.display()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveAction {
    SkipSame,
    MoveFolder,
    MergeFolder,
    RedirectOnly,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub action: MoveAction,
}

pub fn make_plan(src: &Path, dst: &Path, move_files: bool) -> Result<Plan, String> {
    let src = lexical_clean(src);
    let dst = lexical_clean(dst);
    if normal_count(&dst) < 1 || drive_root_of(&dst).map(|r| lexical_clean(&r) == dst).unwrap_or(true) {
        return Err(format!("目标路径不能是磁盘根目录：{}", dst.display()));
    }
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    if is_subpath(&dst, Path::new(&sys_root)) {
        return Err("目标路径不能位于 Windows 系统目录内".to_string());
    }
    if is_subpath(&src, &dst) && norm_components(&src) == norm_components(&dst) {
        return Ok(Plan { src, dst, action: if move_files { MoveAction::SkipSame } else { MoveAction::RedirectOnly } });
    }
    if is_subpath(&dst, &src) || is_subpath(&src, &dst) {
        return Err(format!("目标与源目录不能互相嵌套：\n源：{}\n目标：{}", src.display(), dst.display()));
    }
    let action = if !move_files {
        MoveAction::RedirectOnly
    } else if !dst.exists() {
        MoveAction::MoveFolder
    } else {
        MoveAction::MergeFolder
    };
    Ok(Plan { src, dst, action })
}

pub fn dir_size_no_links(root: &Path) -> Result<u64, String> {
    let mut total = 0u64;
    if !root.exists() { return Ok(0); }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir).map_err(|e| format!("读取目录 {} 失败：{}", dir.display(), e))?;
        for entry in rd {
            let entry = entry.map_err(|e| e.to_string())?;
            let md = entry.metadata().map_err(|e| e.to_string())?;
            if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                stack.push(entry.path());
            } else if md.is_file() {
                total = total.saturating_add(md.len());
            }
        }
    }
    Ok(total)
}

/// 界面体积展示专用（宽松版）：跳过无权限或正被占用打不开的条目，保证一定能算出数字返回，不会中途整体失败。
pub fn dir_size_lenient(root: &Path) -> u64 {
    let mut total = 0u64;
    if !root.exists() { return 0; }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match fs::read_dir(&dir) { Ok(r) => r, Err(_) => continue };
        for entry in rd {
            let Ok(entry) = entry else { continue };
            let Ok(md) = entry.metadata() else { continue };
            if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                stack.push(entry.path());
            } else if md.is_file() {
                total = total.saturating_add(md.len());
            }
        }
    }
    total
}

pub fn free_bytes(path: &Path) -> Result<u64, String> {
    let target_path: PathBuf = if path.exists() {
        path.to_path_buf()
    } else {
        drive_root_of(path).ok_or("找不到目标盘符")?
    };
    let w = wide_null(&target_path.to_string_lossy());
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free_avail, &mut total, &mut total_free) };
    if ok == 0 { return Err(format!("读取磁盘剩余空间失败：{}", target_path.display())); }
    Ok(free_avail)
}

pub fn format_bytes(n: u64) -> String {
    const G: u64 = 1024 * 1024 * 1024;
    const M: u64 = 1024 * 1024;
    if n >= G { format!("{:.2} GB", n as f64 / G as f64) }
    else { format!("{:.1} MB", n as f64 / M as f64) }
}

pub const TEN_GB_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// 界面大小显示：最小单位 MB（极小显示 <0.01 MB），达到 1 GB 才用 GB。
pub fn format_size_mb_gb(n: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if (n as f64) >= GB {
        format!("{:.2} GB", n as f64 / GB)
    } else {
        let mb = n as f64 / MB;
        if mb < 0.01 { "<0.01 MB".to_string() } else { format!("{:.2} MB", mb) }
    }
}

/// 严格大于 10 GB 时标红提示。
pub fn size_over_10gb(n: u64) -> bool {
    n > TEN_GB_BYTES
}

/// 首次运行原始路径备份文件：固定在软件同目录 `pftool.ini`（仿 DOS之家，但格式更清晰）。
pub fn initial_backup_file(exe_path: &Path) -> Option<PathBuf> {
    exe_path.parent().map(|p| p.join("pftool.ini"))
}

pub fn parse_initial_backup(text: &str) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let known: Vec<String> = specs().iter().map(|s| s.key.to_string()).collect();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || (line.starts_with('[') && line.ends_with(']')) { continue; }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if known.iter().any(|key| key == k) && !v.is_empty() {
                out.insert(k.to_string(), PathBuf::from(v));
            }
        }
    }
    out
}

pub fn serialize_initial_backup(map: &BTreeMap<String, PathBuf>, ordered_keys: &[&str]) -> String {
    let mut lines = vec![
        "; Generated by pftool (个人文件夹转移工具) - 本文件由本软件自动生成".to_string(),
        "; Author: iceshell  |  GitHub: https://github.com/xxlittlebee/pftool".to_string(),
        "; 用途：记录软件首次运行时的原始个人文件夹路径，供「恢复 Windows 默认」优先读取，请勿删除。".to_string(),
        "[pftool]".to_string(),
        "app=个人文件夹转移工具 (pftool)".to_string(),
        "author=iceshell".to_string(),
        "author_github=https://github.com/xxlittlebee".to_string(),
        format!("version={}", env!("CARGO_PKG_VERSION")),
        "github=https://github.com/xxlittlebee/pftool".to_string(),
        String::new(),
        "[initial_paths]".to_string(),
    ];
    for k in ordered_keys {
        if let Some(v) = map.get(*k) { lines.push(format!("{}={}", k, v.to_string_lossy())); }
    }
    format!("{}\n", lines.join("\n"))
}

/// 读取软件旁的首次路径备份；若不存在或缺项，则用当前读到的路径补齐并写回（已有完整路径绝不覆盖）。
/// 若已有完整路径但文件是旧版无标识头格式，会只补齐标识信息头、保留原路径不变。
/// 返回 (映射, 本次是否新建或补齐了路径项)。
pub fn load_or_init_initial_backup(exe_path: &Path, current: &[Option<String>]) -> Result<(BTreeMap<String, PathBuf>, bool), String> {
    let ini = initial_backup_file(exe_path).ok_or("无法定位软件所在目录")?;
    let sp = specs();
    let raw_existing = if ini.exists() { fs::read(&ini).ok().map(|b| decode_text_bytes(&b)) } else { None };
    let mut map = raw_existing.as_deref().map(parse_initial_backup).unwrap_or_default();
    let is_complete = |m: &BTreeMap<String, PathBuf>| sp.iter().all(|s| m.get(s.key).map(|p| !p.as_os_str().is_empty()).unwrap_or(false));
    if ini.exists() && is_complete(&map) {
        if let Some(raw) = raw_existing.as_deref() {
            if !raw.contains("Generated by pftool") || !raw.contains("author=iceshell") {
                let keys: Vec<&str> = sp.iter().map(|s| s.key).collect();
                let text = serialize_initial_backup(&map, &keys);
                write_bytes_atomic(&ini, text.as_bytes()).map_err(|e| format!("更新 {} 信息头失败：{}", ini.display(), e))?;
            }
        }
        return Ok((map, false));
    }
    let mut changed = !ini.exists() || !is_complete(&map);
    for (i, s) in sp.iter().enumerate() {
        let missing = map.get(s.key).map(|p| p.as_os_str().is_empty()).unwrap_or(true);
        if missing {
            if let Some(Some(cur)) = current.get(i) {
                if !cur.trim().is_empty() {
                    map.insert(s.key.to_string(), PathBuf::from(cur.trim()));
                    changed = true;
                }
            }
        }
    }
    if changed && !map.is_empty() {
        let keys: Vec<&str> = sp.iter().map(|s| s.key).collect();
        write_bytes_atomic(&ini, serialize_initial_backup(&map, &keys).as_bytes()).map_err(|e| format!("写入 {} 失败：{}", ini.display(), e))?;
    }
    Ok((map, changed))
}

/// 按备份表解析恢复目标路径（缺项回退到 Windows 默认 %USERPROFILE%\<英文名>），返回 (六项路径, 回退默认的数量)。
pub fn resolve_restore_paths(map: &BTreeMap<String, PathBuf>) -> (Vec<PathBuf>, usize) {
    let mut out = Vec::new();
    let mut fallback = 0usize;
    for s in specs() {
        let from_map = map.get(s.key).filter(|p| p.parent().map(|pp| !pp.as_os_str().is_empty()).unwrap_or(false)).cloned();
        match from_map {
            Some(p) => out.push(p),
            None => {
                fallback += 1;
                out.push(default_windows_path(&s).unwrap_or_else(|_| PathBuf::from("C:\\Users\\Default").join(s.folder_name)));
            }
        }
    }
    (out, fallback)
}

/// 若六项路径正好都是同一父目录下的 `<标准英文名>`，返回该共同父目录（可直接填进目标根目录框精确复现）。
pub fn shared_parent_root(paths: &[PathBuf], folder_names: &[&str]) -> Option<PathBuf> {
    if paths.is_empty() || paths.len() != folder_names.len() { return None; }
    let first_parent = paths[0].parent()?;
    for (p, fname) in paths.iter().zip(folder_names.iter()) {
        if p.parent()? != first_parent { return None; }
        let ok = p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(fname)).unwrap_or(false);
        if !ok { return None; }
    }
    Some(first_parent.to_path_buf())
}

fn drive_prefix_upper(p: &str) -> Option<String> {
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' { Some(p[..2].to_uppercase()) } else { None }
}

/// 六项当前路径全部非空且盘符都不等于系统盘（如 C:）时返回 true。
pub fn all_paths_on_non_system_drive(current: &[Option<String>], system_drive: &str) -> bool {
    let sys = system_drive.trim().trim_end_matches(':').to_uppercase();
    if sys.is_empty() || current.is_empty() { return false; }
    let sys_prefix = format!("{}:", sys);
    current.iter().all(|item| match item {
        Some(s) => drive_prefix_upper(s.trim()).map(|d| d != sys_prefix).unwrap_or(false),
        None => false,
    })
}

/// 判断 exe 是否放在用户桌面（或桌面子目录）内运行。
pub fn is_exe_on_desktop(exe_path: &Path, desktop_dir: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let d = norm(desktop_dir);
    if d.is_empty() { return false; }
    match exe_path.parent() {
        Some(parent) => { let p = norm(parent); p == d || p.starts_with(&(d + "\\")) }
        None => false,
    }
}

/// 预检：在任何搬动发生前调用，可一次性检查所有勾选项。
/// 根目录/目标目录的跨源嵌套检查：base_root 落在任一源目录内部，或某项 dst 落在另一项源目录内部时整批拦下。
pub fn cross_nesting_error(base_root: Option<&Path>, pairs: &[(PathBuf, PathBuf)]) -> Option<String> {
    if let Some(root) = base_root {
        let r = lexical_clean(root);
        for (src, _) in pairs {
            let s = lexical_clean(src);
            if is_subpath(&r, &s) {
                return Some(format!("目标根目录 {} 位于源文件夹 {} 内部", r.display(), s.display()));
            }
        }
    }
    for (i, (_, dst_i)) in pairs.iter().enumerate() {
        let di = lexical_clean(dst_i);
        for (j, (src_j, _)) in pairs.iter().enumerate() {
            if i != j {
                let sj = lexical_clean(src_j);
                if is_subpath(&di, &sj) {
                    return Some(format!("项目标 {} 会落在另一个源文件夹 {} 内部（会把数据搬进其它源目录）", di.display(), sj.display()));
                }
            }
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct TargetMergeInfo {
    pub label: String,
    pub dst: PathBuf,
    pub dst_exists: bool,
    pub dst_files_total: u64,
    pub same_name_total: u64,
    pub overwrite_candidates: u64,
    pub same_size_time: u64,
}

fn count_plain_files(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if let Ok(md) = e.metadata() {
                if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() { continue; }
                if md.is_dir() { stack.push(e.path()); } else if md.is_file() { total += 1; }
            }
        }
    }
    total
}

fn file_time_eq(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    match (a.modified().ok(), b.modified().ok()) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// 合并覆盖预扫描（只读元数据、不读文件内容哈希）：统计目标文件总数、同名数、大小或时间不同会被写入的数、同名同大小同时间的数。
pub fn inspect_target_merge(label: &str, src: &Path, dst: &Path) -> TargetMergeInfo {
    let dst_exists = dst.is_dir();
    let dst_files_total = if dst_exists { count_plain_files(dst) } else { 0 };
    let mut info = TargetMergeInfo {
        label: label.to_string(), dst: dst.to_path_buf(), dst_exists, dst_files_total,
        same_name_total: 0, overwrite_candidates: 0, same_size_time: 0,
    };
    if !src.is_dir() || !dst_exists { return info; }
    let mut stack = vec![src.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if let Ok(md) = e.metadata() {
                if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() { continue; }
                if md.is_dir() {
                    stack.push(e.path());
                } else if md.is_file() {
                    let rel = e.path().strip_prefix(src).unwrap_or(&e.path()).to_path_buf();
                    if let Ok(tm) = fs::metadata(dst.join(&rel)) {
                        if tm.is_file() {
                            info.same_name_total += 1;
                            if tm.len() != md.len() || !file_time_eq(&tm, &md) {
                                info.overwrite_candidates += 1;
                            } else {
                                info.same_size_time += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    info
}

pub fn same_folder_path(a: &Path, b: &Path) -> bool {
    norm_components(&lexical_clean(a)) == norm_components(&lexical_clean(b))
}

pub fn merge_scan_key(move_files: bool, selected: &[bool; 6], targets: &[String]) -> String {
    let sel: String = selected.iter().map(|&b| if b { '1' } else { '0' }).collect();
    format!("{}\n{}\n{}", move_files, sel, targets.join("\n"))
}

pub fn parse_previous_paths(text: &str) -> std::collections::BTreeMap<String, PathBuf> {
    let mut map = std::collections::BTreeMap::new();
    let sp = specs();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('\t') {
            if sp.iter().any(|s| s.key == k) && !v.trim().is_empty() {
                map.insert(k.to_string(), PathBuf::from(v.trim()));
            }
        }
    }
    map
}

pub fn read_previous_paths() -> std::collections::BTreeMap<String, PathBuf> {
    let Ok(dir) = app_data_dir() else { return std::collections::BTreeMap::new(); };
    let f = dir.join("previous_paths.tsv");
    fs::read(&f).ok().map(|b| parse_previous_paths(&decode_text_bytes(&b))).unwrap_or_default()
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LocalSysTime {
    w_year: u16, w_month: u16, w_day_of_week: u16, w_day: u16,
    w_hour: u16, w_minute: u16, w_second: u16, w_milliseconds: u16,
}
#[link(name = "kernel32")]
extern "system" { fn GetLocalTime(lp_system_time: *mut LocalSysTime); }

pub fn local_time_hms() -> String {
    unsafe {
        let mut t = LocalSysTime::default();
        GetLocalTime(&mut t);
        format!("{:02}:{:02}:{:02}", t.w_hour, t.w_minute, t.w_second)
    }
}

pub fn local_time_compact() -> String {
    unsafe {
        let mut t = LocalSysTime::default();
        GetLocalTime(&mut t);
        format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.w_year, t.w_month, t.w_day, t.w_hour, t.w_minute, t.w_second)
    }
}

pub fn logs_dir() -> Result<PathBuf, String> {
    let dir = match std::env::var_os("PFT_LOG_DIR") {
        Some(custom) => PathBuf::from(custom),
        None => app_data_dir()?.join("logs"),
    };
    fs::create_dir_all(&dir).map_err(|e| format!("创建日志目录 {} 失败：{}", dir.display(), e))?;
    Ok(dir)
}

pub fn append_log_line(path: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", line)
}

/// 挑出除最新 `keep` 份外待清理的会话日志路径（pftool-session-*.txt 普通文件）。
/// 目录不可读返回空列表；不纳入目录、诊断导出或其他文件。
fn stale_session_log_paths(dir: &Path, keep: usize) -> Vec<PathBuf> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    let mut logs: Vec<(String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let is_file = entry.file_type().map(|ft| ft.is_file()).unwrap_or(false);
        if !is_file {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("pftool-session-") || !name.ends_with(".txt") {
            continue;
        }
        // 文件名内嵌 YYYYmmdd-HHMMSS 时间戳，按名字典升序即时间先后顺序，不依赖可被改动的 mtime
        logs.push((name, entry.path()));
    }
    logs.sort_by(|a, b| a.0.cmp(&b.0));
    let drop_count = logs.len().saturating_sub(keep);
    logs.into_iter().take(drop_count).map(|(_, p)| p).collect()
}

/// 仅保留目录下最新 `keep` 份本工具会话日志，返回删除成功的份数。
/// 尽力删除、不阻塞启动：单个文件删除失败或被杀软拦截时静默忽略。
pub fn prune_old_session_logs(dir: &Path, keep: usize) -> usize {
    stale_session_log_paths(dir, keep).into_iter()
        .filter(|p| fs::remove_file(p).is_ok())
        .count()
}

#[link(name = "kernel32")]
extern "system" {
    fn GetVolumeInformationW(
        lp_root_path_name: *const u16, lp_volume_name_buffer: *mut u16, n_volume_name_size: u32,
        lp_volume_serial_number: *mut u32, lp_maximum_component_length: *mut u32,
        lp_file_system_flags: *mut u32, lp_file_system_name_buffer: *mut u16, n_file_system_name_size: u32,
    ) -> i32;
}

/// 读取目标所在卷的文件系统名（NTFS / exFAT / FAT32 等），查不到返回 None。
pub fn volume_fs_name(path: &Path) -> Option<String> {
    let q = drive_root_of(path).unwrap_or_else(|| path.to_path_buf());
    let wq = wide_null(&q.to_string_lossy());
    let mut fsbuf = [0u16; 64];
    unsafe {
        let ok = GetVolumeInformationW(
            wq.as_ptr(), ptr::null_mut(), 0, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(),
            fsbuf.as_mut_ptr(), fsbuf.len() as u32,
        );
        if ok == 0 { return None; }
    }
    let len = fsbuf.iter().position(|&c| c == 0).unwrap_or(fsbuf.len());
    Some(String::from_utf16_lossy(&fsbuf[..len]).to_uppercase())
}

pub fn is_onedrive_path(s: &str) -> bool {
    let low = s.replace('/', "\\").to_lowercase();
    if low.split('\\').any(|seg| seg.starts_with("onedrive")) { return true; }
    for k in ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"] {
        if let Ok(v) = std::env::var(k) {
            if !v.trim().is_empty() && is_subpath(Path::new(s), Path::new(&v)) { return true; }
        }
    }
    false
}

pub fn preflight(spec: &FolderSpec, dst: &Path, move_files: bool) -> Result<Plan, String> {
    is_fixed_local_drive(dst)?;
    let src = current_path(spec)?;
    let plan = make_plan(&src, dst, move_files)?;
    if !matches!(plan.action, MoveAction::RedirectOnly | MoveAction::SkipSame) && !same_drive(&plan.src, &plan.dst) {
        // 用宽松体积统计跳过个别无权限子目录，避免仅因体积估算报错就把迁移整批卡死（目标盘剩余空间门槛照常严格执行）
        let need = dir_size_lenient(&plan.src);
        let free = free_bytes(&plan.dst)?;
        if free < need.saturating_add(need / 20) {
            return Err(format!("{} 目标磁盘剩余空间不足（需要约 {}，可用 {}）", spec.label, format_bytes(need), format_bytes(free)));
        }
    }
    Ok(plan)
}

/// 仅在“新指向已被系统读回确认”之后调用：删除原目录普通文件并移除空目录。
/// 遇到重解析点/联接点/删除失败项一律保留，绝不强删。
/// 温和清理已确认切换后的源目录内容（删不掉的文件/非空目录不强删，交接点绝不进入也不删除）。
fn clean_source_after_verified_switch(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if let Ok(md) = fs::symlink_metadata(&path) {
                if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() {
                    continue;
                }
                if md.is_dir() {
                    clean_source_after_verified_switch(&path);
                    let _ = fs::remove_dir(&path);
                } else if md.is_file() {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

/// 清理后盘点原目录里实际还剩多少项内容（不含原目录自身空壳）：
/// - 普通文件/交接点/链接：每项计 1（交接点不跟进遍历，避免死循环）；
/// - 仍存在的非空子目录：只累加其内部剩余项，不重复把子目录本身再算一遍；
/// - 清空的残留空子目录、打不开或读不了的子目录：各计 1 项；
/// - 源目录自身已不存在：返回 0。
fn remaining_items_in(dir: &Path) -> usize {
    if fs::symlink_metadata(dir).map(|m| !m.is_dir()).unwrap_or(true) {
        return 0;
    }
    let Ok(rd) = fs::read_dir(dir) else { return 1; };
    let mut n = 0usize;
    for entry in rd {
        let Ok(e) = entry else { n += 1; continue; };
        let p = e.path();
        let sub_plain_dir = match fs::symlink_metadata(&p) {
            Ok(m) => m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 && !m.file_type().is_symlink(),
            Err(_) => false,
        };
        if sub_plain_dir {
            let sub_n = remaining_items_in(&p);
            n += if sub_n == 0 { 1 } else { sub_n };
        } else {
            n += 1;
        }
    }
    n
}

fn robocopy_copy_without_deleting_source(src: &Path, dst: &Path) -> Result<i32, String> {
    // 绝不加 /MOV 或 /MOVE，源文件在系统指向确认生效前保持原封不动；/XJ 排除交接点。
    // 注意：实测即使加 /IS，robocopy 对“同名同大小同修改时间”的目标已存在文件仍可能跳过，
    // 因此由 collision_same_size_hashes + verify_all_source_files_copied 对该类冲突做内容哈希核对兜底。
    let output = Command::new("robocopy")
        .arg(src)
        .arg(dst)
        .args(["/E", "/COPY:DAT", "/DCOPY:DAT", "/R:2", "/W:2", "/XJ", "/NFL", "/NDL", "/NP", "/NJH"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("启动 robocopy 失败：{}", e))?;
    let code = output.status.code().unwrap_or(16);
    // 退出码位含义：1=有文件已复制、2=目标存在多余项，二者组合 0..=3 均为正常；4=存在不匹配项、>=8 为错误，一律视为未通过。
    if code >= 4 {
        let text = decode_text_bytes(&output.stdout);
        let mut err_lines: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| l.to_ascii_uppercase().contains("ERROR")).collect();
        if err_lines.is_empty() {
            err_lines = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.chars().all(|c| c == '-' || c.is_whitespace())).collect();
        }
        let tail: Vec<&str> = err_lines.iter().rev().take(3).rev().copied().collect();
        let mut detail = tail.join(" | ");
        if detail.chars().count() > 420 { detail = detail.chars().take(420).collect(); }
        return Err(format!("robocopy 复制返回未通过码 {}（存在不匹配或复制失败项；源文件未动、系统指向未改）。明细：{}", code, detail));
    }
    Ok(code)
}

fn hash_file_fnv1a(path: &Path) -> std::io::Result<u64> {
    use std::io::Read;
    let mut f = fs::File::open(path)?;
    let mut h: u64 = 0xcbf29ce484222325;
    let mut buf = vec![0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        for &b in &buf[..n] {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    Ok(h)
}

/// robocopy 运行前，找出“源与目标同名且已存在、字节大小相同”的冲突文件并记录源内容哈希。
/// 只对这些冲突文件算哈希：全新目标目录时列表为空，不会给大目录正常迁移增加额外读盘。
fn collision_same_size_hashes(src: &Path, dst: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    if !src.exists() { return out; }
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if let Ok(md) = entry.metadata() {
                if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() { continue; }
                if md.is_dir() {
                    stack.push(entry.path());
                } else if md.is_file() {
                    let rel = entry.path().strip_prefix(src).unwrap_or(&entry.path()).to_path_buf();
                    let t = dst.join(&rel);
                    if let Ok(tm) = fs::metadata(&t) {
                        if tm.is_file() && tm.len() == md.len() {
                            if let Ok(h) = hash_file_fnv1a(&entry.path()) { out.push((rel, h)); }
                        }
                    }
                }
            }
        }
    }
    out
}

/// 核对每个源普通文件在目标存在且大小一致；对复制前登记的同名同大小冲突文件额外核对内容哈希，防止 robocopy 跳过造成内容不同步。
pub fn verify_all_source_files_copied(src: &Path, dst: &Path, collision_hashes: &[(PathBuf, u64)]) -> Result<usize, String> {
    if !src.exists() { return Ok(0); }
    let mut stack = vec![src.to_path_buf()];
    let mut checked = 0usize;
    let mut bad = Vec::new();
    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir).map_err(|e| format!("核对时读取目录 {} 失败（已中止，未改指向未删源）：{}", dir.display(), e))?;
        for entry in rd {
            let entry = entry.map_err(|e| format!("读取目录项失败：{}", e))?;
            let md = entry.metadata().map_err(|e| format!("读取文件信息失败：{}", e))?;
            if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() { continue; }
            if md.is_dir() {
                stack.push(entry.path());
            } else if md.is_file() {
                checked += 1;
                let rel = entry.path().strip_prefix(src).unwrap_or(&entry.path()).to_path_buf();
                let target = dst.join(&rel);
                let mut ok = match fs::metadata(&target) {
                    Ok(tm) => tm.is_file() && tm.len() == md.len(),
                    Err(_) => false,
                };
                if ok {
                    if let Some((_, want_hash)) = collision_hashes.iter().find(|(p, _)| p == &rel) {
                        ok = hash_file_fnv1a(&target).map(|got| got == *want_hash).unwrap_or(false);
                    }
                }
                if !ok && bad.len() < 5 {
                    bad.push(rel.to_string_lossy().to_string());
                }
            }
        }
    }
    if !bad.is_empty() {
        return Err(format!("完整性核对未通过：有源文件未在目标就位、大小或内容与源不一致（示例：{}）。已中止：未修改系统指向、未删除任何源文件", bad.join("、")));
    }
    Ok(checked)
}

/// 事务式搬移核心：文件准备 -> set_and_verify(写指向并读回验证) -> 确认成功后才清理源。
/// 任何指向失败都保证源数据完整（原子改名路径会立即回滚改名）。
pub fn execute_transfer_flow(
    plan: &Plan,
    log: &dyn Fn(&str),
    set_and_verify: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<String, String> {
    match plan.action {
        MoveAction::SkipSame => {
            fs::create_dir_all(&plan.dst).map_err(|e| format!("创建目录失败：{}", e))?;
            return Ok("当前位置已经是目标位置，无需重复搬动".to_string());
        }
        MoveAction::RedirectOnly => {
            fs::create_dir_all(&plan.dst).map_err(|e| format!("创建目标目录失败：{}", e))?;
            set_and_verify(&plan.dst)?;
            return Ok("已仅修改系统指向（原位置文件按要求保留）".to_string());
        }
        MoveAction::MoveFolder | MoveAction::MergeFolder => {}
    }

    if !plan.src.exists() {
        fs::create_dir_all(&plan.dst).map_err(|e| format!("创建目标目录失败：{}", e))?;
        set_and_verify(&plan.dst)?;
        return Ok("原目录尚不存在，已创建目标并设置指向".to_string());
    }
    fs::create_dir_all(plan.dst.parent().unwrap_or(&plan.dst)).map_err(|e| format!("创建目标父目录失败：{}", e))?;

    // 路径 A：目标原本不存在时尝试同盘原子改名；若改指向失败，立刻把目录改回原名
    if plan.action == MoveAction::MoveFolder && !plan.dst.exists() {
        if fs::rename(&plan.src, &plan.dst).is_ok() {
            return match set_and_verify(&plan.dst) {
                Ok(()) => Ok("整目录移动并已验证新指向（同盘瞬时完成）".to_string()),
                Err(e) => {
                    if fs::rename(&plan.dst, &plan.src).is_ok() {
                        Err(format!("修改系统指向失败，已自动回滚：原目录已完整移回原位置（数据零丢失）。原因：{}", e))
                    } else {
                        Err(format!("严重：修改指向失败且自动回滚受阻，请手工把 {} 移回 {}。原因：{}", plan.dst.display(), plan.src.display(), e))
                    }
                }
            };
        }
        log("整目录改名不可用，改用“先复制后切换”安全模式…");
    }

    // 路径 B：先登记目标已有同名同大小冲突文件的内容哈希 → 完整复制（源不删）→ 逐个核对（冲突项核内容哈希）→ 改指向并读回核对 → 确认后清源
    let collisions = collision_same_size_hashes(&plan.src, &plan.dst);
    if !collisions.is_empty() {
        log(&format!("检测到目标已有 {} 个同名同大小文件，将对这些文件额外核对内容一致性以防 robocopy 跳过…", collisions.len()));
    }
    let code = robocopy_copy_without_deleting_source(&plan.src, &plan.dst)?;
    let verified_n = verify_all_source_files_copied(&plan.src, &plan.dst, &collisions)?;
    log(&format!("源文件完整性核对通过（{} 个普通文件在目标全部就位），开始修改系统指向…", verified_n));
    match set_and_verify(&plan.dst) {
        Ok(()) => {
            clean_source_after_verified_switch(&plan.src);
            let left = remaining_items_in(&plan.src);
            if left > 0 {
                Ok(format!("已复制并确认新指向生效后完成转移（robocopy 代码 {}）；原目录还有 {} 项未能自动清理（含被占用文件、交接点或受保护子目录），系统已指向新位置，确认无误后可手动删除", code, left))
            } else {
                Ok(format!("已复制并确认新指向生效后完成转移（robocopy 代码 {}）", code))
            }
        }
        Err(e) => Err(format!(
            "文件已复制到目标位置，但修改系统指向未成功：原目录文件已完整保留、系统仍使用原目录（数据零丢失）。原因：{}",
            e
        )),
    }
}

fn app_data_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("找不到 LOCALAPPDATA 环境变量")?;
    let dir = PathBuf::from(base).join("pftool");
    fs::create_dir_all(&dir).map_err(|e| format!("创建应用数据目录失败：{}", e))?;
    Ok(dir)
}

pub fn record_backup(key: &str, old_path: &Path) -> Result<PathBuf, String> {
    let dir = app_data_dir()?;
    let file = dir.join("previous_paths.tsv");
    let mut map = BTreeMap::new();
    if let Ok(text) = fs::read_to_string(&file) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('\t') { map.insert(k.to_string(), v.to_string()); }
        }
    }
    map.insert(key.to_string(), old_path.to_string_lossy().replace('\t', " "));
    let body: String = map.into_iter().map(|(k, v)| format!("{}\t{}\n", k, v)).collect();
    write_bytes_atomic(&file, body.as_bytes()).map_err(|e| format!("保存上一次路径记录失败：{}", e))?;
    Ok(file)
}

pub fn execute_redirect(spec: &FolderSpec, dst: &Path, move_files: bool, log: &dyn Fn(&str)) -> Result<String, String> {
    let src_now = current_path(spec)?;
    let plan = make_plan(&src_now, dst, move_files)?;
    let setter = |target: &Path| -> Result<(), String> {
        set_known_path(spec, target)?;
        let back = current_path(spec)?;
        if norm_components(&back) != norm_components(target) {
            Err(format!("系统读回路径为 {}，与目标 {} 不一致（可能被第三方桌面管理软件还原）", back.display(), target.display()))
        } else {
            // 仅在改指向成功且读回一致后才留档旧路径，避免失败尝试覆盖有效备份记录
            let _ = record_backup(spec.key, &src_now);
            Ok(())
        }
    };
    let msg = execute_transfer_flow(&plan, log, &setter)?;
    Ok(format!("{}：完成（{}）", spec.label, msg))
}

pub fn default_base_root(current_docs: &Path) -> PathBuf {
    // 统一默认放可用空间最大的非系统固定盘根下 <盘符>:\UserData
    let mut best: Option<(u64, PathBuf)> = None;
    for letter in b'D'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if is_fixed_local_drive(&root).is_ok() {
            if let Ok(free) = free_bytes(&root) {
                if best.as_ref().map(|(b, _)| free > *b).unwrap_or(true) {
                    best = Some((free, root.join("UserData")));
                }
            }
        }
    }
    if let Some((_, p)) = best { return p; }
    current_docs.parent().unwrap_or_else(|| Path::new("C:\\")).to_path_buf()
}

pub fn target_path_for(base: &Path, spec: &FolderSpec) -> PathBuf {
    base.join(spec.folder_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("pft-tests")
            .join(format!("pft_test_{}_{}_{}", tag, std::process::id(), nanos))
    }

    #[test]
    fn prune_old_session_logs_keeps_newest_and_ignores_other_files() {
        let base = temp_root("log_prune");
        fs::create_dir_all(&base).unwrap();
        for i in 1..=35u32 {
            let p = base.join(format!("pftool-session-20260101-0000{:02}.txt", i));
            fs::write(&p, format!("line {}", i)).unwrap();
        }
        fs::write(base.join("other.log"), b"keep").unwrap();
        fs::write(base.join("pftool-diag-export.txt"), b"keep").unwrap();
        fs::create_dir_all(base.join("pftool-session-dir.txt")).unwrap();

        let stale = stale_session_log_paths(&base, 30);
        assert_eq!(stale.len(), 5, "应恰好挑出最旧的 5 份会话日志");
        for i in 1..=5u32 {
            assert_eq!(stale[(i - 1) as usize], base.join(format!("pftool-session-20260101-0000{:02}.txt", i)));
        }
        assert!(stale_session_log_paths(&base.join("missing-dir"), 30).is_empty());

        assert_eq!(prune_old_session_logs(&base, 30), 5);
        // 最新 30 份与所有非会话日志、同名前缀目录必须原样保留
        // （最旧 5 份不硬断言文件已消失：本机杀软可能对 remove_file 做拦截/延迟删除）
        for i in 6..=35u32 {
            assert!(base.join(format!("pftool-session-20260101-0000{:02}.txt", i)).exists(), "第 {} 份最新日志被误删", i);
        }
        assert!(base.join("other.log").exists() && base.join("pftool-diag-export.txt").exists());
        assert!(base.join("pftool-session-dir.txt").is_dir());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn six_specs_have_unique_guids_and_expected_keys() {
        let list = specs();
        assert_eq!(list.len(), 6);
        assert_eq!(list[0].folder_name, "Desktop");
        assert_eq!(list[1].key, "Documents");
        assert_eq!(list[2].folder_name, "Downloads");
        for i in 0..list.len() {
            for j in (i + 1)..list.len() {
                let ga = (list[i].guid.data1, list[i].guid.data2, list[i].guid.data3, list[i].guid.data4);
                let gb = (list[j].guid.data1, list[j].guid.data2, list[j].guid.data3, list[j].guid.data4);
                assert_ne!(ga, gb, "六个 Known Folder GUID 必须两两唯一");
            }
        }
    }

    #[test]
    fn rejects_root_and_nested_paths_and_skips_same() {
        assert!(make_plan(Path::new("C:\\Users\\me\\Desktop"), Path::new("D:\\"), true).is_err());
        assert!(make_plan(Path::new("C:\\Users\\me\\Desktop"), Path::new("C:\\Users\\me\\Desktop\\sub"), true).is_err());
        assert!(make_plan(Path::new("C:\\Users\\me\\Documents"), Path::new("C:\\Users\\me"), true).is_err());
        assert!(make_plan(Path::new("D:\\Personal\\Documents"), Path::new("d:\\personal\\documents\\"), true)
            .map(|p| p.action == MoveAction::SkipSame).unwrap_or(false));
    }

    #[test]
    fn rename_rolls_back_and_restores_source_when_setter_fails() {
        let base = temp_root("rollback");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"precious").unwrap();
        let plan = make_plan(&src, &dst, true).unwrap();
        assert_eq!(plan.action, MoveAction::MoveFolder);
        let r = execute_transfer_flow(&plan, &|_| {}, &|_| Err("模拟写指向失败".to_string()));
        assert!(r.is_err());
        assert_eq!(fs::read_to_string(src.join("a.txt")).unwrap(), "precious");
        assert!(!dst.exists(), "回滚后临时目标目录应已消失");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn merge_copy_keeps_source_intact_when_setter_fails() {
        let base = temp_root("merge_fail");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("new.txt"), b"new data").unwrap();
        fs::write(dst.join("keep.txt"), b"existing").unwrap();
        let plan = make_plan(&src, &dst, true).unwrap();
        assert_eq!(plan.action, MoveAction::MergeFolder);
        let r = execute_transfer_flow(&plan, &|_| {}, &|_| Err("模拟第三方还原路径".to_string()));
        assert!(r.is_err());
        assert_eq!(fs::read_to_string(src.join("new.txt")).unwrap(), "new data", "源文件必须原样保留");
        assert_eq!(fs::read_to_string(dst.join("keep.txt")).unwrap(), "existing");
        assert_eq!(fs::read_to_string(dst.join("new.txt")).unwrap(), "new data");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn merge_cleans_source_only_after_setter_verified_ok() {
        let base = temp_root("merge_ok");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("new.txt"), b"new data").unwrap();
        fs::write(dst.join("keep.txt"), b"existing").unwrap();
        let plan = make_plan(&src, &dst, true).unwrap();
        let r = execute_transfer_flow(&plan, &|_| {}, &|_| Ok(())).unwrap();
        assert!(r.contains("确认") || r.contains("新指向"), "成功结果说明应含确认新指向：{}", r);
        assert_eq!(fs::read_to_string(dst.join("new.txt")).unwrap(), "new data");
        assert_eq!(fs::read_to_string(dst.join("keep.txt")).unwrap(), "existing");
        // 正常环境下源文件已被清理；若宿主安全软件拦截删除，源文件必须完整未损坏且结果提示残留
        if src.join("new.txt").exists() {
            assert_eq!(fs::read_to_string(src.join("new.txt")).unwrap(), "new data");
            assert!(r.contains("未能自动清理"), "有源残留时消息需如实提示：{}", r);
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn initial_backup_roundtrip_and_never_overwrites_existing() {
        let base = temp_root("ini_backup");
        fs::create_dir_all(&base).unwrap();
        let exe = base.join("pftool-1.3.0.exe");
        let cur: Vec<Option<String>> = specs().iter().map(|s| Some(format!("D:\\Personal\\{}", s.folder_name))).collect();
        let (map1, created1) = load_or_init_initial_backup(&exe, &cur).unwrap();
        assert!(created1);
        assert_eq!(map1.get("Documents").unwrap(), Path::new("D:\\Personal\\Documents"));
        // 第二次模拟已迁移后的位置：已有完整 ini 时不覆盖首次记录
        let moved: Vec<Option<String>> = specs().iter().map(|s| Some(format!("E:\\NewRoot\\{}", s.folder_name))).collect();
        let (map2, created2) = load_or_init_initial_backup(&exe, &moved).unwrap();
        assert!(!created2);
        assert_eq!(map2.get("Documents").unwrap(), Path::new("D:\\Personal\\Documents"));
        let written = fs::read_to_string(base.join("pftool.ini")).unwrap();
        assert!(written.contains("Generated by pftool") && written.contains("author=iceshell") && written.contains("[initial_paths]"));
        assert!(!map2.contains_key("version"), "元信息 version 不应混进路径映射");
        assert!(!map2.contains_key("author"), "元信息 author 不应混进路径映射");
        let (restored, fb) = resolve_restore_paths(&map2);
        assert_eq!(fb, 0);
        let names: Vec<&str> = specs().iter().map(|s| s.folder_name).collect();
        assert_eq!(shared_parent_root(&restored, &names), Some(PathBuf::from("D:\\Personal")));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_key_fingerprint_and_same_folder_match() {
        let base = vec!["D:\\Root\\A".to_string(), "D:\\Root\\B".to_string()];
        let sel = [true, true, false, false, false, false];
        let k1 = merge_scan_key(true, &sel, &base);
        assert_eq!(k1, merge_scan_key(true, &sel, &base));
        assert_ne!(k1, merge_scan_key(false, &sel, &base), "move_files 改变指纹必须变");
        let mut sel2 = sel; sel2[1] = false;
        assert_ne!(k1, merge_scan_key(true, &sel2, &base), "勾选变化指纹必须变");
        let mut t2 = base.clone(); t2[0] = "D:\\Other\\A".to_string();
        assert_ne!(k1, merge_scan_key(true, &sel, &t2), "目标路径变化指纹必须变");

        assert!(same_folder_path(Path::new("D:\\UserData\\Desktop\\"), Path::new("d:\\userdata\\DESKTOP")));
        assert!(!same_folder_path(Path::new("D:\\UserData\\Desktop"), Path::new("D:\\UserData\\Documents")));
    }

    #[test]
    fn cross_nesting_and_merge_inspect_work() {
        let p1 = (PathBuf::from("D:\\SrcA\\Desktop"), PathBuf::from("D:\\CleanRoot\\Desktop"));
        let p2 = (PathBuf::from("D:\\SrcB\\Documents"), PathBuf::from("D:\\CleanRoot\\Documents"));
        assert!(cross_nesting_error(Some(Path::new("D:\\CleanRoot")), &[p1.clone(), p2.clone()]).is_none());
        assert!(cross_nesting_error(Some(Path::new("D:\\SrcA\\Desktop\\Sub")), &[p1.clone(), p2.clone()]).is_some(), "根目录在源A内部必须拦截");
        let cross = (PathBuf::from("D:\\SrcA\\Desktop"), PathBuf::from("D:\\SrcB\\Documents\\In"), p2.0.clone());
        let cross_pair = (cross.0, cross.1);
        assert!(cross_nesting_error(Some(Path::new("D:\\CleanRoot")), &[cross_pair, p2]).is_some(), "目标A落进源B内部必须拦截");

        let base = temp_root("merge_scan");
        let src = base.join("src"); let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap(); fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("same.txt"), b"abcd").unwrap();
        fs::write(src.join("diff.txt"), b"12345").unwrap();
        fs::write(dst.join("same.txt"), b"abcd").unwrap();
        fs::write(dst.join("diff.txt"), b"XY").unwrap();
        fs::write(dst.join("extra.txt"), b"extra").unwrap();
        // 把 same.txt 目标修改时间设成与源完全一致（模拟已复制过的同内容文件）
        if let (Ok(sf), Ok(df)) = (fs::File::open(src.join("same.txt")), fs::OpenOptions::new().write(true).open(dst.join("same.txt"))) {
            let t = sf.metadata().and_then(|m| m.modified());
            if let Ok(t) = t { let _ = df.set_times(fs::FileTimes::new().set_modified(t)); }
        }
        let info = inspect_target_merge("文档", &src, &dst);
        assert!(info.dst_exists);
        assert_eq!(info.dst_files_total, 3);
        assert_eq!(info.same_name_total, 2);
        assert_eq!(info.overwrite_candidates, 1, "大小不同的同名文件应计为将被写入");
        assert_eq!(info.same_size_time, 1, "同大小同时间的同名文件应单独归类供执行期哈希核对");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn prev_paths_parse_and_onedrive_and_log_append() {
        let m = parse_previous_paths("Desktop\tC:\\Users\\a\\Desktop\nTemp\tC:\\Temp\\junk\nDocuments\tD:\\旧资料\\Docs\r\nbadline\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m.get("Desktop").unwrap(), Path::new("C:\\Users\\a\\Desktop"));
        assert_eq!(m.get("Documents").unwrap(), Path::new("D:\\旧资料\\Docs"));
        assert!(is_onedrive_path("C:\\Users\\me\\OneDrive\\Desktop"));
        assert!(is_onedrive_path("D:\\OneDrive - Company\\Documents"));
        assert!(!is_onedrive_path("D:\\Personal\\Desktop"));

        let base = temp_root("log_append");
        std::env::set_var("PFT_LOG_DIR", &base);
        let lf = logs_dir().unwrap().join("session.txt");
        append_log_line(&lf, "[10:00:00] first").unwrap();
        append_log_line(&lf, "[10:00:01] second").unwrap();
        let txt = fs::read_to_string(&lf).unwrap();
        assert!(txt.contains("first") && txt.contains("second"));
        std::env::remove_var("PFT_LOG_DIR");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn unified_root_and_remaining_items_accounting() {
        let mk = |base: &str| -> Vec<Option<String>> {
            specs().iter().map(|s| Some(format!("{}\\{}", base, s.folder_name))).collect()
        };
        let r = unified_personal_root(&mk("D:\\NewRoot")).unwrap();
        assert_eq!(r, PathBuf::from("D:\\NewRoot"));
        let mut partial = mk("D:\\NewRoot");
        partial[0] = Some("D:\\NewRoot\\Desktop".into());
        partial[1] = Some("D:\\旧资料\\Documents".into());
        assert!(unified_personal_root(&partial).is_err(), "只迁部分项目时不得返回父目录给自动加图标");
        if let Ok(up) = std::env::var("USERPROFILE") {
            let prof_items: Vec<Option<String>> = specs().iter().map(|s| Some(format!("{}\\{}", up, s.folder_name))).collect();
            assert!(unified_personal_root(&prof_items).is_err());
        }

        let base = temp_root("remain_cnt");
        fs::create_dir_all(base.join("sub")).unwrap();
        fs::create_dir_all(base.join("sub2").join("deep")).unwrap();
        fs::create_dir_all(base.join("empty_left")).unwrap();
        fs::write(base.join("a.txt"), b"1").unwrap();
        fs::write(base.join("sub").join("b.txt"), b"2").unwrap();
        fs::write(base.join("sub2").join("deep").join("c.txt"), b"3").unwrap();
        // a.txt(1) + sub里的b.txt(1) + sub2里deep里的c.txt(1) + 残留空目录empty_left(1) = 4
        assert_eq!(remaining_items_in(&base), 4);
        assert_eq!(remaining_items_in(&base.join("not_exist")), 0);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn decode_gbk_utf16_and_atomic_write_and_utf16_ini_preserves_record() {
        assert_eq!(decode_text_bytes(&[0xD6, 0xD0, 0xCE, 0xC4]), "中文");
        let s16 = "Desktop=D:\\最初桌面";
        let mut u16b = vec![0xFF, 0xFE];
        for u in s16.encode_utf16() { u16b.extend_from_slice(&u.to_le_bytes()); }
        assert_eq!(decode_text_bytes(&u16b), s16);

        let base = temp_root("atom_dec");
        fs::create_dir_all(&base).unwrap();
        let f = base.join("sample.ini");
        write_bytes_atomic(&f, b"old").unwrap();
        write_bytes_atomic(&f, b"new-content").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new-content");
        assert!(!base.join("sample.ini.pftmp").exists(), "临时文件应已被原子替换清理");

        // 模拟用户用记事本把 pftool.ini 另存成 UTF-16LE：原有首次记录不能被当前路径覆盖
        let keys: Vec<&str> = specs().iter().map(|s| s.key).collect();
        let mut orig_map = std::collections::BTreeMap::new();
        for k in &keys { orig_map.insert(k.to_string(), PathBuf::from(format!("C:\\Users\\orig\\{}", k))); }
        let txt = serialize_initial_backup(&orig_map, &keys);
        let mut raw = vec![0xFF, 0xFE];
        for u in txt.encode_utf16() { raw.extend_from_slice(&u.to_le_bytes()); }
        let exe = base.join("pftool.exe");
        fs::write(base.join("pftool.ini"), &raw).unwrap();
        let cur: Vec<Option<String>> = specs().iter().map(|s| Some(format!("D:\\Now\\{}", s.folder_name))).collect();
        let (got, created) = load_or_init_initial_backup(&exe, &cur).unwrap();
        assert!(!created);
        assert_eq!(got.get("Desktop").unwrap(), Path::new("C:\\Users\\orig\\Desktop"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn personal_root_guard_and_pre_switch_verify_safety() {
        if let Ok(up) = std::env::var("USERPROFILE") {
            assert!(personal_root_guard_error(Path::new(&up)).is_some());
        }
        assert!(personal_root_guard_error(Path::new("D:\\")).is_some());
        assert!(personal_root_guard_error(Path::new("D:\\SomePersonalRoot")).is_none());

        let base = temp_root("verify_pre");
        let src = base.join("src"); let dst = base.join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dst.join("sub")).unwrap();
        fs::write(src.join("a.bin"), [1u8; 10]).unwrap();
        fs::write(src.join("sub").join("b.bin"), [2u8; 5]).unwrap();
        fs::write(dst.join("a.bin"), [1u8; 10]).unwrap();
        fs::write(dst.join("sub").join("b.bin"), [9u8; 3]).unwrap(); // 大小不符
        assert!(verify_all_source_files_copied(&src, &dst, &[]).is_err());
        assert!(src.join("sub").join("b.bin").exists(), "核对不过时源文件必须原样保留");
        // 模拟审查指出的 M2 场景：源与目标大小完全相同（5字节）但内容不同，robocopy 跳过同名文件
        fs::write(dst.join("sub").join("b.bin"), [9u8; 5]).unwrap();
        let collisions = collision_same_size_hashes(&src, &dst);
        assert_eq!(collisions.len(), 2, "两个同尺寸冲突文件都应被登记内容哈希");
        assert!(verify_all_source_files_copied(&src, &dst, &collisions).is_err(), "同大小不同内容必须被内容哈希核对拦截");
        fs::write(dst.join("sub").join("b.bin"), [2u8; 5]).unwrap();
        assert_eq!(verify_all_source_files_copied(&src, &dst, &collisions).unwrap(), 2);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn lenient_size_matches_strict_on_normal_tree() {        let base = temp_root("lenient_sz");
        let sub = base.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(base.join("a.bin"), vec![1u8; 1000]).unwrap();
        fs::write(sub.join("b.bin"), vec![2u8; 2500]).unwrap();
        assert_eq!(dir_size_lenient(&base), 3500);
        assert_eq!(dir_size_lenient(&base), dir_size_no_links(&base).unwrap());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn size_unit_mb_gb_and_red_threshold_rules() {        assert_eq!(format_size_mb_gb(196 * 1024), "0.19 MB");
        assert_eq!(format_size_mb_gb(1024), "<0.01 MB");
        assert_eq!(format_size_mb_gb(1024 * 1024), "1.00 MB");
        assert_eq!(format_size_mb_gb(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(format_size_mb_gb(512 * 1024 * 1024), "512.00 MB");
        assert_eq!(format_size_mb_gb(TEN_GB_BYTES), "10.00 GB");
        assert!(!size_over_10gb(TEN_GB_BYTES));
        assert!(size_over_10gb(TEN_GB_BYTES + 1));
    }

    #[test]
    fn non_system_drive_and_desktop_checks() {        let all_d: Vec<Option<String>> = specs().iter().map(|s| Some(format!("D:\\Personal\\{}", s.folder_name))).collect();
        assert!(all_paths_on_non_system_drive(&all_d, "C:"));
        assert!(!all_paths_on_non_system_drive(&all_d, "d:"));
        let mut mixed = all_d.clone();
        mixed[2] = Some("C:\\Users\\me\\Downloads".into());
        assert!(!all_paths_on_non_system_drive(&mixed, "C:"));
        assert!(is_exe_on_desktop(Path::new("C:\\Users\\me\\Desktop\\pftool.exe"), Path::new("c:\\users\\me\\desktop")));
        assert!(is_exe_on_desktop(Path::new("D:\\Personal\\pftool-1.3.0.exe"), Path::new("D:\\Personal\\Desktop")) == false);
    }
}

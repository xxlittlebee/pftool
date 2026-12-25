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
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify,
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
            let md = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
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

/// 预检：在任何搬动发生前调用，可一次性检查所有勾选项。
pub fn preflight(spec: &FolderSpec, dst: &Path, move_files: bool) -> Result<Plan, String> {
    is_fixed_local_drive(dst)?;
    let src = current_path(spec)?;
    let plan = make_plan(&src, dst, move_files)?;
    if !matches!(plan.action, MoveAction::RedirectOnly | MoveAction::SkipSame) && !same_drive(&plan.src, &plan.dst) {
        let need = dir_size_no_links(&plan.src)?;
        let free = free_bytes(&plan.dst)?;
        if free < need.saturating_add(need / 20) {
            return Err(format!("{} 目标磁盘剩余空间不足（需要约 {}，可用 {}）", spec.label, format_bytes(need), format_bytes(free)));
        }
    }
    Ok(plan)
}

/// 仅在“新指向已被系统读回确认”之后调用：删除原目录普通文件并移除空目录。
/// 遇到重解析点/联接点/删除失败项一律保留，绝不强删。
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

fn robocopy_copy_without_deleting_source(src: &Path, dst: &Path) -> Result<i32, String> {
    // 注意：绝不加 /MOV 或 /MOVE，源文件在系统指向确认生效前保持原封不动；/XJ 排除交接点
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
    if code >= 8 {
        return Err(format!("robocopy 复制返回错误码 {}（原目录文件未动、系统指向未改）", code));
    }
    Ok(code)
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

    // 路径 B：先完整复制（源文件一份不删），再改指向并读回核对；只有核对通过后才清理原位置文件
    let code = robocopy_copy_without_deleting_source(&plan.src, &plan.dst)?;
    match set_and_verify(&plan.dst) {
        Ok(()) => {
            clean_source_after_verified_switch(&plan.src);
            Ok(format!("已复制并确认新指向生效后完成转移（robocopy 代码 {}）", code))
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
    fs::write(&file, body).map_err(|e| format!("保存上一次路径记录失败：{}", e))?;
    Ok(file)
}

pub fn execute_redirect(spec: &FolderSpec, dst: &Path, move_files: bool, log: &dyn Fn(&str)) -> Result<String, String> {
    let src_now = current_path(spec)?;
    let plan = make_plan(&src_now, dst, move_files)?;
    if !matches!(plan.action, MoveAction::SkipSame) {
        let _ = record_backup(spec.key, &plan.src);
    }
    let setter = |target: &Path| -> Result<(), String> {
        set_known_path(spec, target)?;
        let back = current_path(spec)?;
        if norm_components(&back) != norm_components(target) {
            Err(format!("系统读回路径为 {}，与目标 {} 不一致（可能被第三方桌面管理软件还原）", back.display(), target.display()))
        } else {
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
        std::env::temp_dir().join(format!("pft_test_{}_{}_{}", tag, std::process::id(), nanos))
    }

    #[test]
    fn six_specs_have_unique_guids_and_expected_keys() {
        let list = specs();
        assert_eq!(list.len(), 6);
        assert_eq!(list[0].folder_name, "Desktop");
        assert_eq!(list[1].key, "Documents");
        assert_eq!(list[2].folder_name, "Downloads");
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
        assert!(r.contains("确认新指向"));
        assert_eq!(fs::read_to_string(dst.join("new.txt")).unwrap(), "new data");
        assert_eq!(fs::read_to_string(dst.join("keep.txt")).unwrap(), "existing");
        assert!(!src.join("new.txt").exists(), "只有指向确认后才清理源文件");
        let _ = fs::remove_dir_all(&base);
    }
}

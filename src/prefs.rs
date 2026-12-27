use std::fs;
use std::path::{Path, PathBuf};

use crate::core;

/// 界面偏好配置路径：<LOCALAPPDATA>\pftool\settings.ini（不放 EXE 旁，也不改 pftool.ini 首次记录文件）。
pub fn settings_path_from_local(local: &Path) -> PathBuf {
    local.join("pftool").join("settings.ini")
}

pub fn settings_path() -> Result<PathBuf, String> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or("找不到 LOCALAPPDATA 环境变量")?;
    Ok(settings_path_from_local(&PathBuf::from(local)))
}

pub fn parse_last_base_root(text: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') { continue; }
        if let Some((k, v)) = l.split_once('=') {
            if k.trim() == "last_base_root" {
                let val = v.trim();
                if !val.is_empty() { found = Some(val.to_string()); }
            }
        }
    }
    found
}

pub fn serialize_settings(base_root: &str) -> String {
    let clean: String = base_root.trim().chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect();
    format!("; pftool 界面偏好设置（自动生成，可随时删除；不影响 pftool.ini 首次路径记录）\nlast_base_root={}\n", clean)
}

fn save_to(path: &Path, base_root: &str) -> Result<(), String> {
    let base = base_root.trim();
    if base.is_empty() { return Ok(()); }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("创建偏好目录 {} 失败：{}", dir.display(), e))?;
    }
    // 偏好文件极小且可丢弃：直接覆盖写即可；若意外中断留下半截文本，解析失败会自动回退默认目录。
    fs::write(path, serialize_settings(base).as_bytes()).map_err(|e| format!("写入偏好配置 {} 失败：{}", path.display(), e))
}

fn load_from(path: &Path) -> Option<String> {
    let raw = fs::read(path).ok()?;
    let text = core::decode_text_bytes(&raw);
    let candidate = parse_last_base_root(&text)?;
    if core::is_fixed_local_drive(Path::new(&candidate)).is_ok() {
        Some(candidate)
    } else {
        None
    }
}

pub fn load_last_base_root() -> Option<String> {
    settings_path().ok().and_then(|p| load_from(&p))
}

pub fn save_last_base_root(base_root: &str) -> Result<(), String> {
    let p = settings_path()?;
    save_to(&p, base_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("pft-tests")
            .join(format!("pft_test_{}_{}_{}", tag, std::process::id(), nanos))
    }

    #[test]
    fn settings_parse_and_sanitize_and_roundtrip_overwrite() {
        assert_eq!(parse_last_base_root("; comment\n[other]\nlast_base_root = D:\\Foo \n").as_deref(), Some("D:\\Foo"));
        assert_eq!(parse_last_base_root("last_base_root=\n"), None);
        let ser = serialize_settings("E:\\Data\r\n[evil]=1");
        assert_eq!(ser.matches("last_base_root=").count(), 1);
        assert!(!ser.lines().any(|l| l.trim_start().starts_with("[evil]")));
        assert_eq!(parse_last_base_root(&ser).as_deref(), Some("E:\\Data  [evil]=1"));

        let dir = temp_root("prefs");
        let p = settings_path_from_local(&dir);
        assert!(p.starts_with(&dir));
        assert!(load_from(&p).is_none());
        // 用固定本地盘根（系统盘一定存在）测覆盖写，避免测试文件留在真实 LOCALAPPDATA
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let first = format!("{}\\Temp\\pft_pref_first", sys);
        let second = format!("{}\\Temp\\pft_pref_second", sys);
        save_to(&p, &first).unwrap();
        assert_eq!(load_from(&p).as_deref(), Some(first.as_str()));
        // 偏好配置必须允许覆盖更新（与 pftool.ini 首次记录绝不覆盖相反）
        save_to(&p, &second).unwrap();
        assert_eq!(load_from(&p).as_deref(), Some(second.as_str()));
        assert_eq!(fs::read_dir(&p).map(|_| 0).is_ok(), false, "settings path is a file, not a directory");

        // 模拟记事本另存为 UTF-16LE BOM：同样能解析
        let mut u16le = vec![0xFF, 0xFE];
        for u in format!("last_base_root={}", first).encode_utf16() { u16le.extend_from_slice(&u.to_le_bytes()); }
        fs::write(&p, u16le).unwrap();
        assert_eq!(load_from(&p).as_deref(), Some(first.as_str()));
    }
}

use std::path::{Path, PathBuf};

use crate::core;

/// 诊断报告纯文本拼装的输入快照（不依赖 egui，便于单元测试）。
pub struct DiagnosticInput<'a> {
    pub version: &'a str,
    pub timestamp: &'a str,
    pub subtitle: &'a str,
    pub exe_path: &'a Path,
    pub base_root: &'a str,
    pub move_files: bool,
    pub session_log_path: &'a str,
    pub specs: &'a [core::FolderSpec],
    pub current: &'a [Option<String>],
    pub derived: &'a [String],
    pub selected: &'a [bool; 6],
    pub ini_text: &'a str,
    pub prev_text: &'a str,
    pub session_log_lines: &'a [String],
}

pub fn build_report(inp: &DiagnosticInput<'_>) -> String {
    let mut paths_txt = String::new();
    for (i, s) in inp.specs.iter().enumerate() {
        let cur = inp.current.get(i).and_then(|c| c.clone()).unwrap_or_else(|| "读取失败".into());
        let dst = inp.derived.get(i).cloned().unwrap_or_default();
        paths_txt.push_str(&format!(
            "- {}（{}）：当前系统路径 = {} | 界面预填目标 = {} | 本次勾选 = {}\n",
            s.label,
            s.key,
            cur,
            dst,
            if inp.selected.get(i).copied().unwrap_or(false) { "是" } else { "否" }
        ));
    }
    let ini_short: String = inp.ini_text.chars().take(20000).collect();
    format!(
        "pftool 诊断报告 v{}\n生成时间戳：{}\n系统信息：{}\n程序路径：{}\n目标根目录框：{}\n「转移现有文件」勾选：{}\n自动会话日志文件：{}\n\n【六个当前系统路径与界面目标】\n{}\n【previous_paths.tsv 上次迁移前记录】\n{}\n\n【pftool.ini 内容】\n{}\n【本次会话完整日志】\n{}\n",
        inp.version,
        inp.timestamp,
        inp.subtitle,
        inp.exe_path.display(),
        inp.base_root,
        if inp.move_files { "是" } else { "否" },
        inp.session_log_path,
        paths_txt,
        inp.prev_text,
        ini_short,
        inp.session_log_lines.join("\n")
    )
}

pub fn default_exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pftool.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_report_contains_all_sections_and_escapes_none() {
        let specs = core::specs();
        let current: Vec<Option<String>> = specs.iter().map(|s| Some(format!("D:\\Cur\\{}", s.folder_name))).collect();
        let derived: Vec<String> = specs.iter().map(|s| format!("E:\\Dst\\{}", s.folder_name)).collect();
        let selected = [true, false, true, false, true, false];
        let logs = vec!["[10:00:00] 第一行".to_string(), "[10:00:01] 第二行".to_string()];
        let inp = DiagnosticInput {
            version: "1.4.0",
            timestamp: "20261227-170000",
            subtitle: "Windows 11 专业版",
            exe_path: Path::new(r"D:\Tools\pftool.exe"),
            base_root: r"E:\Dst",
            move_files: false,
            session_log_path: r"C:\Logs\s.txt",
            specs: &specs,
            current: &current,
            derived: &derived,
            selected: &selected,
            ini_text: "[initial_paths]\nDesktop=D:\\Old\\Desktop\n",
            prev_text: "Desktop\tD:\\Old\\Desktop",
            session_log_lines: &logs,
        };
        let r = build_report(&inp);
        assert!(r.starts_with("pftool 诊断报告 v1.4.0\n"));
        assert!(r.contains("「转移现有文件」勾选：否\n"));
        assert!(r.contains("本次勾选 = 否"));
        assert!(r.contains("本次勾选 = 是"));
        for s in &specs {
            assert!(r.contains(s.label));
            assert!(r.contains(&format!("E:\\Dst\\{}", s.folder_name)));
        }
        assert!(r.contains("Desktop\tD:\\Old\\Desktop"));
        assert!(r.contains("[initial_paths]"));
        assert!(r.ends_with("[10:00:00] 第一行\n[10:00:01] 第二行\n"));
    }
}

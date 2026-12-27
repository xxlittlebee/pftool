use std::path::Path;

use crate::core;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Green,
    Amber,
    Red,
    Muted,
    Accent,
}

#[derive(Clone, Debug)]
pub struct DryRunOutput {
    /// 预检是否全部通过（false 表示存在整批拦截或至少一项会被预检跳过；同名覆盖提示单独展示）。
    pub clean: bool,
    pub lines: Vec<(Tone, String)>,
}

/// 单项评估输入（来自只读预检与只读扫描结果，供纯函数格式化，便于脱离真实目录单测）。
pub struct AssessmentInput {
    pub action: core::MoveAction,
    pub same_path: bool,
    pub need_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub merge: Option<core::TargetMergeInfo>,
}

#[derive(Default, Clone, Copy)]
pub struct ItemTally {
    pub preflight_ok: bool,
    pub has_overwrite_warn: bool,
}

pub fn append_item_assessment(
    lines: &mut Vec<(Tone, String)>,
    label: &str,
    target: &str,
    result: Result<AssessmentInput, String>,
) -> ItemTally {
    let Some(inp) = (match result { Ok(v) => Some(v), Err(e) => {
        lines.push((Tone::Amber, format!("⊘ {}：预检未通过，正式执行时会跳过此项", label)));
        lines.push((Tone::Muted, format!("　目标：{}　原因：{}", target, e)));
        None
    } }) else { return ItemTally::default(); };

    let mode_txt = match (&inp.action, inp.same_path) {
        (core::MoveAction::RedirectOnly, true) => "目标与当前位置一致，系统指向无需变化（仅改指向模式）".to_string(),
        (core::MoveAction::RedirectOnly, false) => "仅改系统指向，不搬动文件、不写入目标".to_string(),
        (core::MoveAction::SkipSame, _) => "目标与当前位置一致，正式执行时会自动跳过".to_string(),
        (core::MoveAction::MoveFolder, _) => "目标目录尚不存在：先复制验证并核对完整性，改系统指向确认后再清源".to_string(),
        (core::MoveAction::MergeFolder, _) => "目标目录已存在：按合并方式复制验证，再改指向、核对后清源".to_string(),
    };
    lines.push((Tone::Green, format!("✔ {}：预检通过 → {}", label, mode_txt)));
    lines.push((Tone::Muted, format!("　目标：{}", target)));

    if matches!(inp.action, core::MoveAction::MoveFolder | core::MoveAction::MergeFolder) {
        if let (Some(need), Some(free)) = (inp.need_bytes, inp.free_bytes) {
            let threshold = need.saturating_add(need / 20);
            let col = if free >= threshold { Tone::Muted } else { Tone::Red };
            lines.push((col, format!("　空间参考：源约 {}，目标盘可用 {}，安全门槛约 {}（需 ≤ 可用空间）",
                core::format_size_mb_gb(need), core::format_bytes(free), core::format_bytes(threshold))));
        }
    }

    let mut has_overwrite_warn = false;
    if let Some(m) = &inp.merge {
        if !m.dst_exists {
            lines.push((Tone::Muted, "　合并提示：目标目录尚不存在，正式执行将新建后写入，无同名文件覆盖。".to_string()));
        } else if m.overwrite_candidates > 0 {
            has_overwrite_warn = true;
            lines.push((Tone::Amber, format!("　合并预警：目标已有 {} 个文件；同名 {} 个（{} 个将被源写入，{} 个同大小待内容哈希核对）。正式执行需在弹窗勾选覆盖确认。",
                m.dst_files_total, m.same_name_total, m.overwrite_candidates, m.same_size_time)));
        } else if m.same_name_total > 0 {
            lines.push((Tone::Muted, format!("　合并提示：同名 {} 个均为同大小同时间（执行时会做哈希核对，内容不同则拦下该项），目标共 {} 个文件。",
                m.same_name_total, m.dst_files_total)));
        } else {
            lines.push((Tone::Muted, format!("　合并提示：目标已存在（内含 {} 个文件），没有同名文件，将直接并入。", m.dst_files_total)));
        }
    }
    ItemTally { preflight_ok: true, has_overwrite_warn }
}

pub fn append_footer(lines: &mut Vec<(Tone, String)>, tallies: &[ItemTally], move_files: bool) -> bool {
    let pass_n = tallies.iter().filter(|t| t.preflight_ok).count();
    let skip_n = tallies.len().saturating_sub(pass_n);
    let warn_n = tallies.iter().filter(|t| t.has_overwrite_warn).count();
    let clean = skip_n == 0 && !tallies.is_empty();
    let tail = if !move_files {
        "当前未开启「转移现有文件」，正式执行只改系统指向，不搬文件、无覆盖。"
    } else if warn_n > 0 {
        "带覆盖提示的项目正式执行前会再次扫描并要求勾选确认；本次检查未写入任何目标文件、未修改系统配置。"
    } else {
        "本次检查未写入任何目标文件、未修改系统指向。"
    };
    lines.push((
        if clean { Tone::Green } else { Tone::Amber },
        format!("汇总：{} 项通过预检、{} 项会被预检跳过{}。{}", pass_n, skip_n,
            if warn_n > 0 { format!("；另有 {} 项存在同名覆盖提示", warn_n) } else { String::new() },
            tail),
    ));
    clean
}

/// 只读试运行：组合 cross_nesting_error、preflight、inspect_target_merge，绝不写指向、不搬文件、不写路径备份。
/// cached_sizes 为界面已统计好的源体积快照（未算完的项会现场宽松估算一次）。
pub fn run_dry_run(
    specs: &[core::FolderSpec],
    derived: &[String],
    base_root: &str,
    has_overrides: bool,
    root_for_check: Option<&Path>,
    move_files: bool,
    selected: &[bool; 6],
    cached_sizes: &[Option<u64>],
) -> DryRunOutput {
    let mut lines: Vec<(Tone, String)> = vec![
        (Tone::Accent, "试运行检查（只读）：不修改系统设置、不复制/移动/删除任何文件、不写路径备份、不重启资源管理器。".to_string()),
        (Tone::Muted, format!("模式：{}　目标根目录：{}", if move_files { "搬移文件并改指向" } else { "仅改指向（不搬文件）" }, if base_root.trim().is_empty() { "（空）" } else { base_root.trim() })),
    ];
    let fail_early = |lines: &mut Vec<(Tone, String)>, msg: String| -> DryRunOutput {
        lines.push((Tone::Red, msg));
        DryRunOutput { clean: false, lines: std::mem::take(lines) }
    };

    if base_root.trim().is_empty() && !has_overrides {
        return fail_early(&mut lines, "✘ 目标根目录为空且没有逐项目标预填，无法生成目标路径。".into());
    }
    let chosen: Vec<usize> = (0..6).filter(|&i| selected.get(i).copied().unwrap_or(false)).collect();
    if chosen.is_empty() {
        return fail_early(&mut lines, "✘ 未勾选任何文件夹，没有需要检查的项目。".into());
    }
    if chosen.iter().any(|&i| derived.get(i).map(|s| s.trim().is_empty()).unwrap_or(true)) {
        return fail_early(&mut lines, "✘ 勾选项中存在空的目标路径，请先补全目标根目录或检查逐项目标。".into());
    }

    let mut pairs: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    for &i in &chosen {
        if let Ok(src) = core::current_path(&specs[i]) {
            pairs.push((src, std::path::PathBuf::from(&derived[i])));
        }
    }
    if let Some(msg) = core::cross_nesting_error(root_for_check, &pairs) {
        lines.push((Tone::Red, format!("✘ 整批拦截：{}", msg)));
        lines.push((Tone::Amber, "正式执行也会整批拦截、不改动任何文件；请换一个独立目标目录后重试。".into()));
        return DryRunOutput { clean: false, lines };
    }

    let mut tallies: Vec<ItemTally> = Vec::new();
    for &i in &chosen {
        let s = &specs[i];
        let dst = std::path::PathBuf::from(&derived[i]);
        let outcome = match core::preflight(s, &dst, move_files) {
            Ok(plan) => {
                let same_path = core::same_folder_path(&plan.src, &plan.dst);
                let need_bytes = if matches!(plan.action, core::MoveAction::MoveFolder | core::MoveAction::MergeFolder) {
                    cached_sizes.get(i).copied().flatten().or_else(|| Some(core::dir_size_lenient(&plan.src)))
                } else { None };
                let free = if need_bytes.is_some() { core::free_bytes(&plan.dst).ok() } else { None };
                let merge = if move_files && !same_path && dst.is_dir() {
                    Some(core::inspect_target_merge(s.label, &plan.src, &plan.dst))
                } else { None };
                Ok(AssessmentInput { action: plan.action, same_path, need_bytes, free_bytes: free, merge })
            }
            Err(e) => Err(e),
        };
        tallies.push(append_item_assessment(&mut lines, s.label, &derived[i], outcome));
    }
    let clean = append_footer(&mut lines, &tallies, move_files);
    DryRunOutput { clean, lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn merge_info(same: u64, over: u64, same_sz: u64, total: u64) -> core::TargetMergeInfo {
        core::TargetMergeInfo {
            label: "文档".into(), dst: PathBuf::from(r"E:\UserData\Documents"), dst_exists: true,
            dst_files_total: total, same_name_total: same, overwrite_candidates: over, same_size_time: same_sz,
        }
    }

    #[test]
    fn redirect_only_never_mentions_overwrite() {
        let mut lines = Vec::new();
        let t = append_item_assessment(&mut lines, "文档", r"E:\UserData\Documents", Ok(AssessmentInput {
            action: core::MoveAction::RedirectOnly, same_path: false, need_bytes: None, free_bytes: None, merge: None,
        }));
        let joined = lines.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("仅改系统指向，不搬动文件"));
        assert!(!joined.contains("合并预警"));
        assert!(!t.has_overwrite_warn);
        assert!(t.preflight_ok);
    }

    #[test]
    fn merge_overwrite_counts_and_space_threshold_rendered() {
        let mut lines = Vec::new();
        let g = 1024 * 1024 * 1024u64;
        let t = append_item_assessment(&mut lines, "桌面", r"E:\UserData\Desktop", Ok(AssessmentInput {
            action: core::MoveAction::MergeFolder, same_path: false,
            need_bytes: Some(10 * g), free_bytes: Some(20 * g),
            merge: Some(merge_info(5, 2, 3, 40)),
        }));
        assert!(t.has_overwrite_warn);
        let joined = lines.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("10.00 GB"), "size text was: {joined}");
        assert!(joined.contains("2 个将被源写入"));
        assert!(joined.contains("5 个同名") || joined.contains("同名 5 个"));
        let clean = append_footer(&mut lines, &[t], true);
        assert!(clean, "overwrite warning alone should not mark preflight as skipped");
        assert!(lines.iter().any(|(_, s)| s.contains("另有 1 项存在同名覆盖提示")));
    }

    #[test]
    fn nonexistent_target_merge_info_says_will_create_not_exists() {
        let mut lines = Vec::new();
        let mut m = merge_info(0, 0, 0, 0);
        m.dst_exists = false;
        append_item_assessment(&mut lines, "桌面", r"E:\UserData\Desktop", Ok(AssessmentInput {
            action: core::MoveAction::MoveFolder, same_path: false, need_bytes: Some(1024), free_bytes: Some(1024 * 1024), merge: Some(m),
        }));
        let joined = lines.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("目标目录尚不存在，正式执行将新建后写入"));
        assert!(!joined.contains("合并提示：目标已存在"));
    }

    #[test]
    fn preflight_skip_marks_not_clean_and_footer_reports_counts() {
        let mut lines = Vec::new();
        let bad = append_item_assessment(&mut lines, "下载", "C:\\", Err("目标路径不能是磁盘根目录".into()));
        let ok = append_item_assessment(&mut lines, "图片", r"E:\Pic\Pictures", Ok(AssessmentInput {
            action: core::MoveAction::SkipSame, same_path: true, need_bytes: None, free_bytes: None, merge: None,
        }));
        assert!(!bad.preflight_ok && ok.preflight_ok);
        let clean = append_footer(&mut lines, &[bad, ok], true);
        assert!(!clean);
        assert!(lines.iter().any(|(_, s)| s.contains("1 项通过预检、1 项会被预检跳过")));
    }
}

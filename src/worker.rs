use std::path::PathBuf;

use crate::{core, folder_icon};

/// 后台工作线程与 UI 解耦的日志级别（main.rs 映射为 egui 颜色）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Text,
    Muted,
    Accent,
    Green,
    Red,
    Amber,
}

pub enum WorkerEvent {
    Log(LogLevel, String),
    Progress(f32),
    PathsRefreshed(Vec<Option<String>>),
}

pub struct TransferJob {
    pub specs: Vec<core::FolderSpec>,
    pub targets: Vec<PathBuf>,
    pub root_for_check: Option<PathBuf>,
    pub move_files: bool,
    pub icon_job: Option<String>,
}

pub fn all_skipped_summary(errs: &[String]) -> String {
    format!("所有勾选项均未通过预检，本次未做任何修改：\n\n{}", errs.join("\n"))
}

pub fn blocked_summary(msg: &str) -> String {
    format!(
        "已整批拦截，未改动任何文件或系统指向：\n\n{}\n\n目标根目录与源目录交叉嵌套属于配置错误，请换一个独立目录后重试。",
        msg
    )
}

pub fn batch_head(fail: usize) -> &'static str {
    if fail == 0 { "处理完成" } else { "处理结束（部分项目未成功，详情见日志）" }
}

fn clone_spec(s: &core::FolderSpec) -> core::FolderSpec {
    core::FolderSpec { key: s.key, label: s.label, folder_name: s.folder_name, guid: s.guid }
}

fn snapshot_current() -> Vec<Option<String>> {
    core::specs().iter().map(|s| core::current_path(s).ok().map(|p| p.to_string_lossy().to_string())).collect()
}

/// 原 start_worker 后台线程主体（行为与事件顺序保持不变），通过回调 emit 推送进度与日志。
/// 返回 (ok, fail, summary_body_for_Done)；main.rs 收到返回值后统一发送 BgEvent::Done。
pub fn run_transfer_job(job: &TransferJob, emit: &dyn Fn(WorkerEvent)) -> (usize, usize, String) {
    core::init_com();
    // 拓扑级防错：目标根目录落在任一源目录内部、或某项目标落进其它源目录内部时整批拦截（零改动）
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (idx, s) in job.specs.iter().enumerate() {
        if let Ok(src) = core::current_path(s) { pairs.push((src, job.targets[idx].clone())); }
    }
    if let Some(msg) = core::cross_nesting_error(job.root_for_check.as_deref(), &pairs) {
        emit(WorkerEvent::Log(LogLevel::Red, format!("[整批拦截] {}", msg)));
        emit(WorkerEvent::PathsRefreshed(snapshot_current()));
        return (0, job.specs.len(), blocked_summary(&msg));
    }

    let mut passed: Vec<(core::FolderSpec, PathBuf)> = Vec::new();
    let mut preflight_errs = Vec::new();
    for (s, t) in job.specs.iter().zip(job.targets.iter()) {
        match core::preflight(s, t, job.move_files) {
            Ok(_) => passed.push((clone_spec(s), t.clone())),
            Err(e) => {
                emit(WorkerEvent::Log(LogLevel::Amber, format!("[预检跳过] {}：{}（只跳过这一项，其余通过项继续）", s.label, e)));
                preflight_errs.push(format!("⊘ {}：预检未通过已跳过（{}）", s.label, e));
            }
        }
    }
    if passed.is_empty() {
        return (0, preflight_errs.len(), all_skipped_summary(&preflight_errs));
    }
    let skipped_count = preflight_errs.len();
    if skipped_count > 0 {
        emit(WorkerEvent::Log(LogLevel::Amber, format!("{} 项未通过预检已跳过，其余 {} 项继续安全转移…", skipped_count, passed.len())));
    }

    let total = passed.len();
    let mut ok = 0usize;
    let mut fail = 0usize;
    let mut lines = preflight_errs;
    for (idx, (s, t)) in passed.iter().enumerate() {
        let dst = t.clone();
        let label = s.label;
        let res = core::execute_redirect(s, &dst, job.move_files, &|m| {
            emit(WorkerEvent::Log(LogLevel::Text, format!("[{}] {}", label, m)));
        });
        match res {
            Ok(m) => {
                ok += 1;
                lines.push(format!("✔ {}：{}", s.label, m));
                emit(WorkerEvent::Log(LogLevel::Green, format!("[完成] {}：{}", s.label, m)));
            }
            Err(e) => {
                fail += 1;
                lines.push(format!("✘ {}：{}", s.label, e));
                emit(WorkerEvent::Log(LogLevel::Red, format!("[失败] {}：{}", s.label, e)));
            }
        }
        emit(WorkerEvent::Progress((idx + 1) as f32 / total as f32));
    }
    core::notify_shell_changed();
    // 预检跳过的项也计入未成功数，保证结果汇总数字准确且图标应用保持保守策略
    let fail = fail + skipped_count;
    let all_now = snapshot_current();
    core::notify_paths_changed(&all_now);
    if let Some(src) = &job.icon_job {
        if fail == 0 && ok > 0 {
            match core::unified_personal_root(&all_now) {
                Ok(new_root) => match folder_icon::set_folder_icon(&new_root, src) {
                    Ok(()) => {
                        emit(WorkerEvent::Log(LogLevel::Green, format!("[图标] 迁移完成，已给新个人根目录 {} 应用 {}（随转移一并执行）", new_root.display(), folder_icon::short_icon_label(src))));
                    }
                    Err(e) => {
                        emit(WorkerEvent::Log(LogLevel::Red, format!("[图标] 给新个人根目录设置图标失败：{}", e)));
                    }
                },
                Err(reason) => {
                    emit(WorkerEvent::Log(LogLevel::Amber, format!("[图标] 已跳过自动应用图标：{}（仅部分迁移时不会加到旧目录；可全部整理好后手动点「应用」补上）。", reason)));
                }
            }
        } else {
            emit(WorkerEvent::Log(LogLevel::Amber, "本次转移未全部成功，已跳过自动应用自定义图标（可稍后勾上图标手动点「应用」）。".to_string()));
        }
    }
    emit(WorkerEvent::PathsRefreshed(all_now));
    let head = batch_head(fail);
    (ok, fail, format!("{}\n\n{}", head, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_summary_helpers_match_previous_wording() {
        assert_eq!(batch_head(0), "处理完成");
        assert!(batch_head(1).contains("部分项目未成功"));
        let s = all_skipped_summary(&["⊘ 桌面：x".into()]);
        assert!(s.starts_with("所有勾选项均未通过预检，本次未做任何修改："));
        assert!(s.contains("⊘ 桌面：x"));
        let b = blocked_summary("root nested");
        assert!(b.contains("已整批拦截，未改动任何文件或系统指向"));
        assert!(b.contains("root nested"));
    }
}

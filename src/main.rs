#![windows_subsystem = "windows"]
#![allow(float_literal_f32_fallback)]

use eframe::egui::{self, Color32, RichText, Stroke};
use pftool::core;
use pftool::folder_icon;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;

const ACCENT: Color32 = Color32::from_rgb(0x25, 0x63, 0xEB);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0x1D, 0x4E, 0xD8);
const BG: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);
const TEXT_DARK: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);
const BORDER: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);
const GREEN: Color32 = Color32::from_rgb(0x16, 0xA3, 0x4A);
const RED: Color32 = Color32::from_rgb(0xDC, 0x26, 0x26);
const AMBER: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);

const BADGES: [(Color32, Color32); 6] = [
    (Color32::from_rgb(0xDB, 0xEA, 0xFE), Color32::from_rgb(0x25, 0x63, 0xEB)),
    (Color32::from_rgb(0xFE, 0xF3, 0xC7), Color32::from_rgb(0xD9, 0x77, 0x06)),
    (Color32::from_rgb(0xDC, 0xFC, 0xE7), Color32::from_rgb(0x16, 0xA3, 0x4A)),
    (Color32::from_rgb(0xED, 0xE9, 0xFE), Color32::from_rgb(0x7C, 0x3A, 0xED)),
    (Color32::from_rgb(0xFC, 0xE7, 0xF3), Color32::from_rgb(0xDB, 0x27, 0x77)),
    (Color32::from_rgb(0xCC, 0xFB, 0xF1), Color32::from_rgb(0x0D, 0x94, 0x88)),
];

enum BgEvent {
    Log(String, Color32),
    Progress(f32),
    Done { ok: usize, fail: usize, summary: String },
    PathsRefreshed(Vec<Option<String>>),
}

#[derive(Clone, Copy, PartialEq)]
enum ConfirmKind {
    Transfer,
}

struct LogItem {
    text: String,
    color: Color32,
}

const APP_RELEASE_DATE: &str = "2026-12-25";

struct PftApp {
    specs: Vec<core::FolderSpec>,
    current: Vec<Option<String>>,
    selected: [bool; 6],
    base_root: String,
    root_touched: bool,
    move_files: bool,
    logs: Vec<LogItem>,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
    ctx_handle: egui::Context,
    running: bool,
    progress: f32,
    status_text: String,
    subtitle: String,
    confirm: Option<ConfirmKind>,
    result_popup: Option<(bool, String)>,
    show_about: bool,
    custom_root_icon: bool,
    icon_source: String,
    display_name_input: String,
    show_icon_picker: bool,
    icon_tex_cache: HashMap<String, egui::TextureHandle>,
    dwm_init: bool,
    icon_tex: egui::TextureHandle,
}

impl PftApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_font(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);

        let specs = core::specs();
        let current: Vec<Option<String>> = specs
            .iter()
            .map(|s| core::current_path(s).ok().map(|p| p.to_string_lossy().to_string()))
            .collect();
        let base = current
            .get(1)
            .and_then(|c| c.as_ref())
            .map(|d| core::default_base_root(std::path::Path::new(d)))
            .unwrap_or_else(|| PathBuf::from("D:\\UserData"));
        let base_root = base.to_string_lossy().to_string();

        let (tx, rx) = channel();
        let raw_icon = pftool::icon::render_rgba(128);
        let icon_tex = cc.egui_ctx.load_texture(
            "pft_app_icon",
            egui::ColorImage::from_rgba_unmultiplied([128, 128], &raw_icon),
            egui::TextureOptions::LINEAR,
        );
        let mut app = Self {
            specs,
            current,
            selected: [true; 6],
            base_root,
            root_touched: false,
            move_files: true,
            logs: Vec::new(),
            tx,
            rx,
            ctx_handle: cc.egui_ctx.clone(),
            running: false,
            progress: 0.0,
            status_text: "就绪".to_string(),
            subtitle: os_subtitle(),
            confirm: None,
            result_popup: None,
            show_about: false,
            custom_root_icon: false,
            icon_source: folder_icon::recommended_icon_ref(),
            display_name_input: "个人".to_string(),
            show_icon_picker: false,
            icon_tex_cache: HashMap::new(),
            dwm_init: false,
            icon_tex,
        };
        if let Some(existing) = app
            .current_personal_root()
            .and_then(|p| folder_icon::get_folder_icon(&p))
        {
            app.icon_source = existing;
        }
        app.push_log("已加载六个常用文件夹，默认全部勾选（基于系统 Known Folder 接口）。", ACCENT);
        app
    }

    fn push_log(&mut self, text: impl Into<String>, color: Color32) {
        self.logs.push(LogItem { text: text.into(), color });
        if self.logs.len() > 500 {
            self.logs.drain(0..self.logs.len() - 500);
        }
    }

    fn sync_root_icon_state(&mut self) {
        let dir = self.base_root.trim();
        if dir.is_empty() {
            self.custom_root_icon = false;
            return;
        }
        if let Some(src) = folder_icon::get_folder_icon(std::path::Path::new(dir)) {
            self.icon_source = src;
            self.custom_root_icon = true;
        } else {
            self.custom_root_icon = false;
        }
    }

    fn icon_texture_for(&mut self, ctx: &egui::Context, source: &str) -> Option<egui::TextureHandle> {
        if let Some(t) = self.icon_tex_cache.get(source) {
            return Some(t.clone());
        }
        let rgba = folder_icon::extract_icon_rgba(source, 64)?;
        let tex = ctx.load_texture(
            format!("folder_icon_{}", source),
            egui::ColorImage::from_rgba_premultiplied([64, 64], &rgba),
            egui::TextureOptions::LINEAR,
        );
        self.icon_tex_cache.insert(source.to_string(), tex.clone());
        Some(tex)
    }

    /// 当前电脑实际设置的个人文件夹根目录：取当前文档路径（或桌面路径）的父目录（如 D:\Personal）。
    fn current_personal_root(&self) -> Option<PathBuf> {
        for idx in [1usize, 0usize] {
            if let Some(Some(p)) = self.current.get(idx) {
                if let Some(parent) = std::path::Path::new(p).parent() {
                    return Some(parent.to_path_buf());
                }
            }
        }
        None
    }

    /// 图标/显示名的作用目录：固定为当前电脑设置的个人文件夹根目录（绝不改上方未迁移的地址，也不改下方六个子文件夹本身）。
    fn icon_target_dirs(&self) -> Vec<PathBuf> {
        self.current_personal_root().into_iter().collect()
    }

    fn apply_selected_icon(&mut self) {
        let targets = self.icon_target_dirs();
        if targets.is_empty() {
            self.push_log("未能读取当前个人文件夹根目录，请先点「刷新路径」后重试。", AMBER);
            return;
        }
        let mode = "当前电脑设置的个人文件夹根目录";
        let mut ok = 0usize;
        let mut fail = 0usize;
        for dir in &targets {
            match folder_icon::set_folder_icon(dir, &self.icon_source) {
                Ok(()) => {
                    ok += 1;
                    self.push_log(format!("已给 {} 设置图标 {}", dir.display(), folder_icon::short_icon_label(&self.icon_source)), GREEN);
                }
                Err(e) => {
                    fail += 1;
                    self.push_log(format!("设置 {} 图标失败：{e}", dir.display()), RED);
                }
            }
        }
        self.push_log(
            format!("图标应用完成（目标类型：{mode}，成功 {ok} 个，失败 {fail} 个），全程未移动任何文件夹位置。"),
            if fail == 0 { ACCENT } else { AMBER },
        );
    }

    fn clear_selected_icon(&mut self) {
        let targets = self.icon_target_dirs();
        if targets.is_empty() {
            self.push_log("没有可恢复默认图标的目标文件夹。", AMBER);
            return;
        }
        for dir in &targets {
            match folder_icon::clear_folder_icon(dir) {
                Ok(()) => self.push_log(format!("已恢复 {} 的默认系统文件夹图标。", dir.display()), TEXT_MUTED),
                Err(e) => self.push_log(format!("恢复 {} 默认图标失败：{e}", dir.display()), RED),
            }
        }
    }

    fn apply_display_name(&mut self) {
        let name = self.display_name_input.trim().to_string();
        if name.is_empty() {
            self.push_log("请先输入想显示的文件夹名称（只改显示名，不改真实目录名）。", AMBER);
            return;
        }
        let targets = self.icon_target_dirs();
        for dir in &targets {
            match folder_icon::set_folder_display_name(dir, &name) {
                Ok(()) => self.push_log(format!("已把 {} 的显示名称改为「{}」（磁盘真实目录名与路径均未改变）。", dir.display(), name), GREEN),
                Err(e) => self.push_log(format!("设置 {} 显示名称失败：{e}", dir.display()), RED),
            }
        }
    }

    fn clear_display_name(&mut self) {
        let targets = self.icon_target_dirs();
        for dir in &targets {
            match folder_icon::clear_folder_display_name(dir) {
                Ok(()) => self.push_log(format!("已恢复 {} 的默认显示名称（未改动真实目录）。", dir.display()), TEXT_MUTED),
                Err(e) => self.push_log(format!("恢复 {} 显示名称失败：{e}", dir.display()), RED),
            }
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        let mut refreshed = None;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::Log(t, c) => self.push_log(t, c),
                BgEvent::Progress(p) => self.progress = p,
                BgEvent::PathsRefreshed(p) => refreshed = Some(p),
                BgEvent::Done { ok, fail, summary } => {
                    self.running = false;
                    self.progress = 1.0;
                    self.status_text = if fail == 0 { "全部完成".into() } else { format!("完成，但有 {} 项未成功", fail) };
                    self.push_log(format!("任务结束：成功 {} 项，失败 {} 项。", ok, fail), if fail == 0 { GREEN } else { AMBER });
                    self.result_popup = Some((fail == 0, summary));
                }
            }
        }
        if let Some(p) = refreshed {
            self.current = p;
        }
        if self.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn refresh_paths(&mut self) {
        self.current = self
            .specs
            .iter()
            .map(|s| core::current_path(s).ok().map(|p| p.to_string_lossy().to_string()))
            .collect();
        self.push_log("已刷新当前系统路径。", TEXT_MUTED);
    }

    fn derived_targets(&self) -> Vec<String> {
        let root = self.base_root.trim();
        if root.is_empty() {
            return self.specs.iter().map(|_| String::new()).collect();
        }
        let base = PathBuf::from(root);
        self.specs
            .iter()
            .map(|s| core::target_path_for(&base, s).to_string_lossy().to_string())
            .collect()
    }

    fn restart_explorer_silent(&mut self) {
        self.push_log("正在静默重启资源管理器…", AMBER);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/f", "/im", "explorer.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        thread::sleep(std::time::Duration::from_millis(500));
        let _ = Command::new("explorer.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.push_log("资源管理器已重新启动（未弹出命令行窗口）。", GREEN);
    }

    fn start_worker(&mut self) {
        if self.running {
            return;
        }
        if self.base_root.trim().is_empty() {
            self.push_log("目标根目录为空，请先填写或点击「浏览…」选择目标根目录。", AMBER);
            return;
        }
        let chosen: Vec<usize> = (0..6).filter(|&i| self.selected[i]).collect();
        if chosen.is_empty() {
            self.push_log("未勾选任何文件夹，操作已取消。", AMBER);
            return;
        }
        self.running = true;
        self.progress = 0.0;
        self.status_text = "正在安全转移…".into();
        self.push_log("────────────────────────────────────────", TEXT_MUTED);
        self.push_log(self.status_text.clone(), ACCENT);

        let specs: Vec<core::FolderSpec> = chosen.iter().map(|&i| self.specs[i].clone_spec()).collect();
        let derived = self.derived_targets();
        let targets: Vec<PathBuf> = chosen.iter().map(|&i| PathBuf::from(&derived[i])).collect();
        let move_files = self.move_files;
        let icon_job: Option<(PathBuf, String)> = if self.custom_root_icon {
            Some((PathBuf::from(self.base_root.trim()), self.icon_source.clone()))
        } else {
            None
        };
        let tx = self.tx.clone();
        let ctx = self.ctx_handle.clone();

        thread::spawn(move || {
            core::init_com();
            let mut preflight_errs = Vec::new();
            for (s, t) in specs.iter().zip(targets.iter()) {
                if let Err(e) = core::preflight(s, t, move_files) {
                    let msg = format!("[预检拦截] {}：{}", s.label, e);
                    let _ = tx.send(BgEvent::Log(msg.clone(), RED));
                    preflight_errs.push(msg);
                }
            }
            if !preflight_errs.is_empty() {
                let _ = tx.send(BgEvent::Done {
                    ok: 0,
                    fail: preflight_errs.len(),
                    summary: format!("预检未通过，未做任何修改：\n\n{}", preflight_errs.join("\n")),
                });
                ctx.request_repaint();
                return;
            }

            let total = specs.len();
            let mut ok = 0usize;
            let mut fail = 0usize;
            let mut lines = Vec::new();
            for (idx, (s, t)) in specs.iter().zip(targets.iter()).enumerate() {
                let dst = t.clone();
                let tx_log = tx.clone();
                let ctx_log = ctx.clone();
                let label = s.label;
                let res = core::execute_redirect(s, &dst, move_files, &|m| {
                    let _ = tx_log.send(BgEvent::Log(format!("[{}] {}", label, m), TEXT_DARK));
                    ctx_log.request_repaint();
                });
                match res {
                    Ok(m) => {
                        ok += 1;
                        lines.push(format!("✔ {}：{}", s.label, m));
                        let _ = tx.send(BgEvent::Log(format!("[完成] {}：{}", s.label, m), GREEN));
                    }
                    Err(e) => {
                        fail += 1;
                        lines.push(format!("✘ {}：{}", s.label, e));
                        let _ = tx.send(BgEvent::Log(format!("[失败] {}：{}", s.label, e), RED));
                    }
                }
                let _ = tx.send(BgEvent::Progress((idx + 1) as f32 / total as f32));
                ctx.request_repaint();
            }
            core::notify_shell_changed();
            let all_now: Vec<Option<String>> = core::specs().iter().map(|s| core::current_path(s).ok().map(|p| p.to_string_lossy().to_string())).collect();
            if let Some((fallback_root, src)) = icon_job {
                if fail == 0 && ok > 0 {
                    let new_root = all_now.get(1).and_then(|o| o.as_ref()).and_then(|p| PathBuf::from(p).parent().map(|x| x.to_path_buf()))
                        .or_else(|| all_now.get(0).and_then(|o| o.as_ref()).and_then(|p| PathBuf::from(p).parent().map(|x| x.to_path_buf())))
                        .unwrap_or(fallback_root);
                    match folder_icon::set_folder_icon(&new_root, &src) {
                        Ok(()) => {
                            let _ = tx.send(BgEvent::Log(format!("[图标] 迁移完成，已给新个人根目录 {} 应用 {}（随转移一并执行）", new_root.display(), folder_icon::short_icon_label(&src)), GREEN));
                        }
                        Err(e) => {
                            let _ = tx.send(BgEvent::Log(format!("[图标] 给新个人根目录设置图标失败：{}", e), RED));
                        }
                    }
                } else {
                    let _ = tx.send(BgEvent::Log("本次转移未全部成功，已跳过自动应用自定义图标（可稍后勾上图标手动点「应用」）。".to_string(), AMBER));
                }
            }
            let _ = tx.send(BgEvent::PathsRefreshed(all_now));
            let head = if fail == 0 { "处理完成" } else { "处理结束（部分项目未成功，详情见日志）" };
            let _ = tx.send(BgEvent::Done { ok, fail, summary: format!("{}\n\n{}", head, lines.join("\n")) });
            ctx.request_repaint();
        });
    }
}

// 给 core::FolderSpec 一个轻量克隆辅助（字段都是 'static 或 Copy）
trait CloneSpec {
    fn clone_spec(&self) -> core::FolderSpec;
}
impl CloneSpec for core::FolderSpec {
    fn clone_spec(&self) -> core::FolderSpec {
        core::FolderSpec {
            key: self.key,
            label: self.label,
            folder_name: self.folder_name,
            guid: self.guid,
        }
    }
}

fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for p in [r"C:\Windows\Fonts\msyh.ttc", r"C:\Windows\Fonts\msyhbd.ttc"] {
        if let Ok(bytes) = std::fs::read(p) {
            fonts.font_data.insert("msyh".to_string(), egui::FontData::from_owned(bytes));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "msyh".to_string());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("msyh".to_string());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BG;
    visuals.window_fill = Color32::WHITE;
    visuals.override_text_color = Some(TEXT_DARK);
    visuals.extreme_bg_color = Color32::from_rgb(0xF8, 0xFA, 0xFC);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0xF8, 0xFA, 0xFC);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.rounding = egui::Rounding::same(7.0);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0xEF, 0xF6, 0xFF);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.rounding = egui::Rounding::same(7.0);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.rounding = egui::Rounding::same(7.0);
    visuals.widgets.open.rounding = egui::Rounding::same(7.0);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(7.0);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    ctx.set_style(style);
}

fn draw_folder_icon(painter: &egui::Painter, r: egui::Rect, color: Color32) {
    let tab = egui::Rect::from_min_max(
        egui::pos2(r.left() + r.width() * 0.18, r.top() + r.height() * 0.22),
        egui::pos2(r.left() + r.width() * 0.55, r.top() + r.height() * 0.45),
    );
    let body = egui::Rect::from_min_max(
        egui::pos2(r.left() + r.width() * 0.14, r.top() + r.height() * 0.34),
        egui::pos2(r.left() + r.width() * 0.86, r.top() + r.height() * 0.80),
    );
    painter.rect_filled(tab, 2.5, color);
    painter.rect_filled(body, 3.5, color);
}

// 绘制应用图标：图标蓝底本体占 64 画布中的 52px，外扩绘制框使蓝底尺寸恰好等于目标 rect
fn draw_app_icon(painter: &egui::Painter, rect: egui::Rect, tex: &egui::TextureHandle) {
    let draw_r = egui::Rect::from_center_size(rect.center(), rect.size() * (64.0 / 52.0));
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(tex.id(), draw_r, uv, Color32::WHITE);
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, BORDER))
        .rounding(egui::Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
}

impl eframe::App for PftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if !self.dwm_init {
            self.dwm_init = true;
            apply_rounded_corners();
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin { left: 14.0, right: 14.0, top: 4.0, bottom: 12.0 }))
            .show(ctx, |ui| {
                // 一体化超紧凑自定义标题栏（顶部贴边、单行图标 + 名称 + 小版本号）
                let (band, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::hover());
                let cy = band.center().y;
                // 统一以 cy 为垂直中心线排布：状态胶囊、关于、最小化、关闭（无最大化）
                let close_r = egui::Rect::from_center_size(egui::pos2(band.right() - 18.0, cy), egui::vec2(36.0, 32.0));
                let min_r = egui::Rect::from_center_size(egui::pos2(close_r.left() - 20.0, cy), egui::vec2(36.0, 32.0));
                let info_r = egui::Rect::from_center_size(egui::pos2(min_r.left() - 24.0, cy), egui::vec2(32.0, 32.0));

                let st_font = egui::FontId::proportional(12.0);
                let st_w = ui.painter().layout_no_wrap(self.status_text.clone(), st_font.clone(), TEXT_DARK).size().x;
                let pw = st_w + 36.0;
                let pill_r = egui::Rect::from_center_size(egui::pos2(info_r.left() - 10.0 - pw / 2.0, cy), egui::vec2(pw, 24.0));

                // 左侧可拖动区域（到状态胶囊之前为止，避免误点按钮）
                let drag_r = egui::Rect::from_min_max(band.left_top(), egui::pos2(pill_r.left() - 8.0, band.bottom()));
                let drag_resp = ui.interact(drag_r, egui::Id::new("seamless_titlebar_drag"), egui::Sense::drag());
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                // 图标（居中于标题栏带）
                let icon_rect = egui::Rect::from_center_size(egui::pos2(band.left() + 20.0, band.center().y), egui::vec2(34.0, 34.0));
                draw_app_icon(ui.painter(), icon_rect, &self.icon_tex);

                // 标题 + 紧跟其后的灰色小版本号
                let title_str = "个人文件夹转移工具";
                let title_font = egui::FontId::proportional(17.0);
                let title_w = ui.painter().layout_no_wrap(title_str.to_string(), title_font.clone(), TEXT_DARK).size().x;
                ui.painter().text(
                    egui::pos2(band.left() + 42.0, band.top() + 13.0),
                    egui::Align2::LEFT_CENTER,
                    title_str,
                    title_font,
                    TEXT_DARK,
                );
                ui.painter().text(
                    egui::pos2(band.left() + 42.0 + title_w + 8.0, band.top() + 13.5),
                    egui::Align2::LEFT_CENTER,
                    format!("v{}", env!("CARGO_PKG_VERSION")),
                    egui::FontId::proportional(11.5),
                    TEXT_MUTED,
                );
                ui.painter().text(
                    egui::pos2(band.left() + 42.0, band.top() + 33.5),
                    egui::Align2::LEFT_CENTER,
                    &self.subtitle,
                    egui::FontId::proportional(10.5),
                    TEXT_MUTED,
                );

                // 状态胶囊：纯绘制方式严格居中于 cy（与右侧按钮中心线完全一致）
                ui.painter().rect_filled(pill_r, 12.0, Color32::WHITE);
                ui.painter().rect_stroke(pill_r, 12.0, Stroke::new(1.0, BORDER));
                ui.painter().circle_filled(egui::pos2(pill_r.left() + 13.0, cy), 4.2, if self.running { AMBER } else { GREEN });
                ui.painter().text(
                    egui::pos2(pill_r.left() + 24.0, cy),
                    egui::Align2::LEFT_CENTER,
                    &self.status_text,
                    st_font,
                    TEXT_DARK,
                );

                // 关于按钮（ⓘ，矢量绘制圆环+i，悬停浅灰圆角背景）
                let info_resp = ui.interact(info_r, egui::Id::new("tb_about"), egui::Sense::click()).on_hover_text("关于本软件");
                if info_resp.hovered() || self.show_about {
                    ui.painter().rect_filled(info_r, 8.0, Color32::from_rgb(0xE2, 0xE8, 0xF0));
                }
                let ic = info_r.center();
                let ink = if info_resp.hovered() { ACCENT } else { TEXT_MUTED };
                ui.painter().circle_stroke(ic, 8.0, Stroke::new(1.35, ink));
                ui.painter().circle_filled(egui::pos2(ic.x, ic.y - 3.8), 1.2, ink);
                ui.painter().line_segment([egui::pos2(ic.x, ic.y - 1.0), egui::pos2(ic.x, ic.y + 4.2)], Stroke::new(1.5, ink));
                if info_resp.clicked() {
                    self.show_about = true;
                }

                // 最小化 / 关闭 自绘按钮（不含最大化，图标中心与状态胶囊同为 cy）
                let min_resp = ui.interact(min_r, egui::Id::new("tb_min"), egui::Sense::click());
                let close_resp = ui.interact(close_r, egui::Id::new("tb_close"), egui::Sense::click());
                for (r, resp, kind) in [(min_r, &min_resp, 0u8), (close_r, &close_resp, 1u8)] {
                    if resp.hovered() {
                        let bg = if kind == 1 { Color32::from_rgb(0xE8, 0x11, 0x23) } else { Color32::from_rgb(0xE2, 0xE8, 0xF0) };
                        ui.painter().rect_filled(r, 7.0, bg);
                    }
                    let ink = if kind == 1 && resp.hovered() { Color32::WHITE } else { TEXT_DARK };
                    let c = r.center();
                    let st = Stroke::new(1.35, ink);
                    match kind {
                        0 => { ui.painter().line_segment([egui::pos2(c.x - 6.0, c.y), egui::pos2(c.x + 6.0, c.y)], st); }
                        _ => {
                            ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y - 5.0), egui::pos2(c.x + 5.0, c.y + 5.0)], st);
                            ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y + 5.0), egui::pos2(c.x + 5.0, c.y - 5.0)], st);
                        }
                    };
                }
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                ui.add_space(6.0);

                // 统一目标根目录卡片（唯一可编辑地址框）
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("目标根目录").size(14.0).strong());
                        ui.label(RichText::new("将生成 Desktop 等 6 个英文子目录；选定路径后下方勾选行显示目标位置").size(12.0).color(TEXT_MUTED));
                    });
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        let btn_w = 92.0;
                        let edit_w = (ui.available_width() - btn_w - 16.0).max(200.0);
                        ui.add_enabled_ui(!self.running, |ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut self.base_root).desired_width(edit_w).font(egui::FontId::proportional(13.5)).min_size(egui::vec2(edit_w, 32.0)).vertical_align(egui::Align::Center));
                            if r.changed() {
                                self.root_touched = true;
                            }
                            if r.lost_focus() {
                                self.sync_root_icon_state();
                            }
                            ui.add_space(4.0);
                            if ui.add_sized([btn_w, 32.0], egui::Button::new("浏览…").fill(Color32::from_rgb(0xF1, 0xF5, 0xF9))).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.base_root = dir.to_string_lossy().to_string();
                                    self.root_touched = true;
                                    self.sync_root_icon_state();
                                }
                            }
                        });
                    });
                    if self.base_root.trim().is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new("请先填写上方目标根目录，或点击「浏览…」选择文件夹").size(12.0).color(AMBER));
                    }
                    ui.add_space(4.0);
                    // 与下方卡片一致的紧凑行：固定相对坐标，复选框与图标严格同一中线
                    {
                        let (rr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::hover());
                        let cy = rr.center().y;
                        // 复选框：与下方卡片相同的 20x20 定位方式
                        let cb_r = egui::Rect::from_center_size(egui::pos2(rr.left() + 10.0, cy), egui::vec2(20.0, 20.0));
                        ui.allocate_ui_at_rect(cb_r, |ui| {
                            ui.add_enabled_ui(!self.running, |ui| {
                                ui.checkbox(&mut self.custom_root_icon, "")
                                    .on_hover_text("作用于当前个人根目录：勾选时点「应用」连同图标一起改（开始转移全部成功后也自动给新根目录加图标）；不勾选时只改名称框里的显示名");
                            });
                        });
                        // 图标小块：中心相对位置与下方卡片彩色图标块一致
                        let br = egui::Rect::from_center_size(egui::pos2(rr.left() + 38.0, cy), egui::vec2(32.0, 32.0));
                        ui.painter().rect_filled(br, 8.0, Color32::from_rgb(0xE6, 0xF7, 0xF4));
                        let src = self.icon_source.clone();
                        if let Some(tex) = self.icon_texture_for(ui.ctx(), &src) {
                            let draw_r = egui::Rect::from_center_size(br.center(), egui::vec2(22.0, 22.0));
                            ui.painter().image(tex.id(), draw_r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        }
                        let icon_resp = ui.interact(br, ui.id().with("custom_row_icon_tile"), egui::Sense::click());
                        if icon_resp.on_hover_text("当前图标样式；点击可换其他图标或恢复默认图标/名称（会自动勾上图标复选框）").clicked() {
                            self.custom_root_icon = true;
                            self.show_icon_picker = true;
                        }
                        // 名称输入框：与中线对齐
                        let name_rect = egui::Rect::from_center_size(egui::pos2(rr.left() + 64.0 + 105.0, cy), egui::vec2(210.0, 30.0));
                        ui.allocate_ui_at_rect(name_rect, |ui| {
                            ui.add_enabled_ui(!self.running, |ui| {
                                ui.set_width(210.0);
                                ui.add(egui::TextEdit::singleline(&mut self.display_name_input).desired_width(210.0).min_size(egui::vec2(210.0, 30.0)).vertical_align(egui::Align::Center))
                                    .on_hover_text("框内是文件夹显示名称（只改显示的字，不改真实路径）；点右侧「应用」生效");
                            });
                        });
                        // 应用按钮：浅蓝底、文字在按钮正中绘制
                        let btn_rect = egui::Rect::from_center_size(egui::pos2(rr.left() + 64.0 + 210.0 + 46.0 + 10.0, cy), egui::vec2(76.0, 30.0));
                        let sense = if self.running { egui::Sense::hover() } else { egui::Sense::click() };
                        let btn_resp = ui.interact(btn_rect, ui.id().with("custom_row_apply_btn"), sense);
                        let hovered = btn_resp.hovered() && !self.running;
                        let bg = if hovered { Color32::from_rgb(0xDB, 0xEA, 0xFE) } else { Color32::from_rgb(0xEF, 0xF6, 0xFF) };
                        ui.painter().rect_filled(btn_rect, 7.0, bg);
                        ui.painter().rect_stroke(btn_rect, 7.0, Stroke::new(1.0, Color32::from_rgb(0xBF, 0xDB, 0xFE)));
                        ui.painter().text(btn_rect.center(), egui::Align2::CENTER_CENTER, "应用", egui::FontId::proportional(12.5), Color32::from_rgb(0x1D, 0x4E, 0xD8));
                        if btn_resp.on_hover_text("把勾选的图标和框内名称应用到目标文件夹").clicked() {
                            let has_icon = self.custom_root_icon;
                            let has_name = !self.display_name_input.trim().is_empty();
                            if has_icon { self.apply_selected_icon(); }
                            if has_name { self.apply_display_name(); }
                            if !has_icon && !has_name {
                                self.push_log("未勾选图标且名称框为空，没有需要应用的内容（可先勾选图标，或在名称框填入显示名字）。", AMBER);
                            }
                        }
                        // 灰色小字备注（与中线对齐）
                        let tip_rect = egui::Rect::from_min_size(egui::pos2(btn_rect.right() + 12.0, cy - 9.0), egui::vec2(540.0, 18.0));
                        ui.allocate_ui_at_rect(tip_rect, |ui| {
                            ui.label(RichText::new("作用于当前个人根目录：勾图标连图标一起改，不勾只改显示名").size(11.5).color(TEXT_MUTED))
                                .on_hover_text("始终作用于当前电脑已生效的个人文件夹根目录（如 D:\\Personal），不动上方待迁移地址、也不动下方六个子文件夹；点图标块可换样式或单独恢复默认。");
                        });
                    }
                });

                ui.add_space(6.0);

                // 双列（2 列 × 3 行）紧凑文件夹卡片：每格仅显示读出的当前系统路径
                let derived = self.derived_targets();
                for row in 0..3 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let card_w = ((ui.available_width() - 10.0) / 2.0).max(240.0);
                        let inner_w = card_w - 20.0;
                        for col in 0..2 {
                            let i = row * 2 + col;
                            egui::Frame::none()
                                .fill(if self.selected[i] { Color32::WHITE } else { Color32::from_rgb(0xF8, 0xFA, 0xFC) })
                                .stroke(Stroke::new(1.0, if self.selected[i] { Color32::from_rgb(0xBF, 0xDB, 0xFE) } else { BORDER }))
                                .rounding(egui::Rounding::same(10.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 4.0))
                                .show(ui, |ui| {
                                    ui.set_width(inner_w);
                                    let (rr, _) = ui.allocate_exact_size(egui::vec2(inner_w, 48.0), egui::Sense::hover());
                                    let cy = rr.center().y;

                                    // 勾选框
                                    let cb_r = egui::Rect::from_center_size(egui::pos2(rr.left() + 10.0, cy), egui::vec2(20.0, 20.0));
                                    ui.allocate_ui_at_rect(cb_r, |ui| {
                                        ui.add_enabled_ui(!self.running, |ui| { ui.checkbox(&mut self.selected[i], ""); });
                                    });

                                    // 系统原生彩色文件夹图标（imageres.dll 按资源 ID 提取，不再叠底色方块）
                                    let native_src = folder_icon::native_imageres_ref(folder_icon::CARD_ICON_RESOURCE_IDS[i]);
                                    if let Some(tex) = self.icon_texture_for(ui.ctx(), &native_src) {
                                        let d = egui::Rect::from_center_size(egui::pos2(rr.left() + 40.0, cy), egui::vec2(38.0, 38.0));
                                        ui.painter().image(tex.id(), d, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                                    } else {
                                        let br = egui::Rect::from_center_size(egui::pos2(rr.left() + 38.0, cy), egui::vec2(32.0, 32.0));
                                        ui.painter().rect_filled(br, 8.0, BADGES[i].0);
                                        draw_folder_icon(ui.painter(), br.shrink(5.0), BADGES[i].1);
                                    }

                                    // 文件夹名称（中文 + 英文），与左侧原生图标留出 9px 间距
                                    let name_x = rr.left() + 68.0;
                                    ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(name_x, cy - 18.0), egui::vec2(66.0, 20.0)), |ui| {
                                        ui.label(RichText::new(self.specs[i].label).size(14.0).strong());
                                    });
                                    ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(name_x, cy + 2.0), egui::vec2(66.0, 16.0)), |ui| {
                                        ui.label(RichText::new(self.specs[i].folder_name).size(10.0).color(TEXT_MUTED));
                                    });

                                    // 路径框：未选目标前显示当前系统位置；上方选定路径后，已勾选行实时显示目标位置
                                    let box_x = rr.left() + 138.0;
                                    let box_w = (rr.right() - 6.0 - box_x).max(150.0);
                                    let cur_box = egui::Rect::from_center_size(egui::pos2(box_x + box_w / 2.0, cy), egui::vec2(box_w, 30.0));
                                    ui.painter().rect_filled(cur_box, 7.0, Color32::from_rgb(0xF8, 0xFA, 0xFC));
                                    ui.painter().rect_stroke(cur_box, 7.0, Stroke::new(1.0, BORDER));
                                    let show_target = self.root_touched && self.selected[i] && !derived[i].is_empty();
                                    let cur_full = self.current[i].clone().unwrap_or_else(|| "读取失败（可点刷新重试）".to_string());
                                    let (txt, col) = if show_target {
                                        (derived[i].clone(), ACCENT)
                                    } else {
                                        (cur_full.clone(), if self.selected[i] { TEXT_DARK } else { TEXT_MUTED })
                                    };
                                    let clip_painter = ui.painter().with_clip_rect(cur_box.shrink2(egui::vec2(8.0, 0.0)));
                                    clip_painter.text(
                                        egui::pos2(cur_box.left() + 9.0, cur_box.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        txt,
                                        egui::FontId::monospace(12.0),
                                        col,
                                    );

                                    // 悬停路径框可查看完整当前位置与目标位置
                                    let tgt_tip = if derived[i].is_empty() {
                                        "（请先在上方填写目标根目录）".to_string()
                                    } else {
                                        derived[i].clone()
                                    };
                                    ui.interact(cur_box, egui::Id::new(("cur_path_box", i)), egui::Sense::hover())
                                        .on_hover_text(format!("当前系统位置：{}\n迁移后目标：{}", cur_full, tgt_tip));
                                });
                        }
                    });
                    ui.add_space(6.0);
                }

                ui.add_space(2.0);
                // 操作栏（两行排布，适配紧凑窗口宽度）
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.move_files, RichText::new("转移现有文件（先复制验证，确认改指向成功后再清源）").size(12.5));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!self.running, egui::Button::new("刷新路径").small()).clicked() {
                                self.refresh_paths();
                            }
                            if ui.add_enabled(!self.running, egui::Button::new("清空").small()).clicked() {
                                self.selected = [false; 6];
                            }
                            if ui.add_enabled(!self.running, egui::Button::new("全选").small()).clicked() {
                                self.selected = [true; 6];
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("开始转移后会在确认弹窗中逐项列出目标路径").size(11.5).color(TEXT_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let count = self.selected.iter().filter(|&&b| b).count();
                            let main_btn = egui::Button::new(RichText::new(format!("开始转移所选 ({})", count)).size(14.0).strong().color(Color32::WHITE))
                                .fill(if self.running { TEXT_MUTED } else { ACCENT })
                                .rounding(9.0)
                                .min_size(egui::vec2(160.0, 36.0));
                            if ui.add_enabled(!self.running && !self.base_root.trim().is_empty(), main_btn).on_hover_text("执行完整预检，预检有任何问题都不会动文件").clicked() {
                                self.confirm = Some(ConfirmKind::Transfer);
                            }
                            if ui.add_enabled(!self.running, egui::Button::new(RichText::new("恢复 Windows 默认").size(12.5).color(TEXT_DARK)).min_size(egui::vec2(132.0, 36.0)).rounding(9.0)).on_hover_text("只把下方勾选行的地址框改为 Windows 默认位置，暂不执行；确认后点右侧「开始转移所选」统一改回").clicked() {
                                if let Ok(d0) = core::default_windows_path(&self.specs[0]) {
                                    if let Some(parent) = d0.parent() {
                                        self.base_root = parent.to_string_lossy().to_string();
                                        self.root_touched = true;
                                        self.push_log(format!("已把默认位置填入下方地址框（目标根目录 {}），尚未做任何修改；确认后点击「开始转移所选」执行改回。", self.base_root), ACCENT);
                                    }
                                }
                            }
                            if ui.add_enabled(!self.running, egui::Button::new(RichText::new("重启资源管理器").size(12.0).color(AMBER)).min_size(egui::vec2(110.0, 36.0)).rounding(9.0)).clicked() {
                                self.restart_explorer_silent();
                            }
                        });
                    });
                    if self.running || self.progress > 0.0 {
                        ui.add_space(6.0);
                        ui.add(egui::ProgressBar::new(self.progress).desired_height(6.0).show_percentage());
                    }
                });

                ui.add_space(8.0);
                // 深色运行日志面板（自适应剩余高度）
                let log_h = ui.available_height().max(70.0);
                let list_h = (log_h - 56.0).max(30.0);
                egui::Frame::none()
                    .fill(Color32::from_rgb(0x0F, 0x17, 0x2A))
                    .rounding(egui::Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("运行日志").size(12.5).strong().color(Color32::from_rgb(0xE2, 0xE8, 0xF0)));
                            ui.label(RichText::new("全程记录预检、复制、改指向与清理结果").size(11.0).color(Color32::from_rgb(0x94, 0xA3, 0xB8)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new("清空").size(11.0).color(Color32::from_rgb(0xCB, 0xD5, 0xE1))).fill(Color32::from_rgb(0x1E, 0x29, 0x3B)).rounding(6.0)).clicked() {
                                    self.logs.clear();
                                }
                            });
                        });
                        ui.add_space(2.0);
                        egui::ScrollArea::vertical()
                            .max_height(list_h)
                            .min_scrolled_height(list_h)
                            .auto_shrink([false, false])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for item in &self.logs {
                                    let c = match item.color {
                                        c if c == TEXT_DARK || c == TEXT_MUTED => Color32::from_rgb(0xCB, 0xD5, 0xE1),
                                        c if c == ACCENT => Color32::from_rgb(0x93, 0xC5, 0xFD),
                                        c if c == GREEN => Color32::from_rgb(0x4A, 0xDE, 0x80),
                                        c if c == RED => Color32::from_rgb(0xF8, 0x71, 0x71),
                                        c if c == AMBER => Color32::from_rgb(0xFB, 0xBF, 0x24),
                                        other => other,
                                    };
                                    ui.label(RichText::new(&item.text).size(12.0).color(c).family(egui::FontFamily::Monospace));
                                }
                            });
                    });
            });

        self.show_modals(ctx);
    }
}

impl PftApp {
    fn show_modals(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() || self.result_popup.is_some() || self.show_about || self.show_icon_picker {
            // 半透明遮罩
            let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("pft_dim"));
            let screen = ctx.screen_rect();
            ctx.layer_painter(layer).rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(15, 23, 42, 90));
        }

        if self.show_icon_picker {
            let mut open = self.show_icon_picker;
            egui::Window::new(RichText::new("选择文件夹图标与显示名称").size(16.0).strong().color(TEXT_DARK))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(620.0)
                .frame(egui::Frame::none().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).rounding(14.0).inner_margin(egui::Margin::symmetric(20.0, 18.0)))
                .show(ctx, |ui| {
                    ui.label(RichText::new("点击格子选择图标（不立即修改文件），再点下方「立即应用图标」只改图标；点图标块也可快速换样式。").size(12.0).color(TEXT_MUTED));
                    let scope_text = {
                        let r = self.current_personal_root().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "读取失败".into());
                        format!("目标文件夹（当前电脑设置的个人文件夹根目录）：{}", r)
                    };
                    ui.label(RichText::new(scope_text).size(12.0).color(TEXT_DARK));
                    ui.add_space(10.0);
                    const GALLERY: [i32; 24] = [83, 74, 9, 54, 3, 4, 5, 6, 13, 16, 17, 18, 49, 50, 60, 61, 68, 72, 73, 76, 77, 81, 88, 91];
                    for row in 0..3 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for col in 0..8 {
                                let idx = GALLERY[row * 8 + col];
                                let src = folder_icon::system_imageres_ref(idx);
                                let selected = self.icon_source == src;
                                let resp = ui.allocate_ui(egui::vec2(56.0, 56.0), |ui| {
                                    let (r, resp) = ui.allocate_exact_size(egui::vec2(54.0, 54.0), egui::Sense::click());
                                    ui.painter().rect_filled(r, 9.0, if selected { Color32::from_rgb(0xEF, 0xF6, 0xFF) } else { Color32::from_rgb(0xF8, 0xFA, 0xFC) });
                                    ui.painter().rect_stroke(r, 9.0, Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { ACCENT } else { BORDER }));
                                    if let Some(tex) = self.icon_texture_for(ui.ctx(), &src) {
                                        let d = egui::Rect::from_center_size(egui::pos2(r.center().x, r.top() + 21.0), egui::vec2(30.0, 30.0));
                                        ui.painter().image(tex.id(), d, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                                    }
                                    ui.painter().text(egui::pos2(r.center().x, r.bottom() - 10.0), egui::Align2::CENTER_CENTER, format!("#{idx}"), egui::FontId::proportional(10.5), if selected { ACCENT } else { TEXT_MUTED });
                                    resp
                                }).inner;
                                if resp.clicked() {
                                    self.icon_source = src;
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("用推荐图标 (#09)").size(12.0)).min_size(egui::vec2(132.0, 32.0)).rounding(8.0)).clicked() {
                            self.icon_source = folder_icon::recommended_icon_ref();
                        }
                        if ui.add(egui::Button::new(RichText::new("浏览 .ico 图标文件…").size(12.0)).min_size(egui::vec2(140.0, 32.0)).rounding(8.0)).clicked() {
                            if let Some(p) = rfd::FileDialog::new().add_filter("Windows 图标", &["ico"]).pick_file() {
                                self.icon_source = format!("{},0", p.to_string_lossy());
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("立即应用图标").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(124.0, 34.0)))
                            .on_hover_text("只给目标文件夹设置当前选中的图标，不移动任何文件夹")
                            .clicked()
                        {
                            self.apply_selected_icon();
                        }
                        if ui.add(egui::Button::new(RichText::new("恢复默认图标").size(12.5)).min_size(egui::vec2(112.0, 34.0)).rounding(8.0))
                            .on_hover_text("清除目标文件夹的自定义图标、恢复系统默认图标，只改图标不动位置")
                            .clicked()
                        {
                            self.clear_selected_icon();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("关闭").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(88.0, 32.0))).clicked() {
                                self.show_icon_picker = false;
                            }
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new("自定义显示名称（只改资源管理器里显示的字，如 Desktop 显示成「桌面」，真实目录名与路径不变）：").size(12.0).color(TEXT_MUTED));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.display_name_input).desired_width(260.0).hint_text("输入显示名称，例如 iceshell"));
                        if ui.add(egui::Button::new(RichText::new("应用名称").size(12.0)).min_size(egui::vec2(96.0, 30.0)).rounding(8.0)).clicked() {
                            self.apply_display_name();
                        }
                        if ui.add(egui::Button::new(RichText::new("恢复默认名称").size(12.0)).min_size(egui::vec2(112.0, 30.0)).rounding(8.0)).clicked() {
                            self.clear_display_name();
                        }
                    });
                });
            if !open {
                self.show_icon_picker = false;
            }
        }

        if self.show_about {
            let mut open = self.show_about;
            egui::Window::new(RichText::new("关于").size(14.0).strong().color(TEXT_DARK))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(430.0)
                .frame(egui::Frame::none().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).rounding(14.0).inner_margin(egui::Margin::symmetric(24.0, 20.0)))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
                        draw_app_icon(ui.painter(), rect, &self.icon_tex);
                        ui.vertical(|ui| {
                            ui.add_space(2.0);
                            ui.label(RichText::new("个人文件夹转移工具").size(17.0).strong().color(TEXT_DARK));
                            ui.label(RichText::new(format!("Personal Folder Transfer Tool · v{}", env!("CARGO_PKG_VERSION"))).size(11.5).color(TEXT_MUTED));
                        });
                    });
                    ui.add_space(14.0);
                    egui::Frame::none()
                        .fill(Color32::from_rgb(0xF8, 0xFA, 0xFC))
                        .stroke(Stroke::new(1.0, BORDER))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new("专注桌面、文档、下载、图片、音乐、视频六个常用目录的安全迁移。").size(12.5).color(TEXT_DARK));
                            ui.add_space(5.0);
                            ui.label(RichText::new("先复制验证并确认新指向生效，再清理源目录；失败保留源文件。").size(12.5).color(GREEN));
                        });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("作者：iceshell").size(12.5).color(TEXT_MUTED));
                        ui.label(RichText::new("·").size(12.5).color(TEXT_MUTED));
                        ui.label(RichText::new("开源协议：MIT License").size(12.5).color(TEXT_MUTED));
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("项目主页：").size(12.5).color(TEXT_MUTED));
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.hyperlink_to(
                            RichText::new("github.com/xxlittlebee/pftool").size(12.5).color(ACCENT),
                            "https://github.com/xxlittlebee/pftool",
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("发布日期：{}", APP_RELEASE_DATE)).size(12.5).color(TEXT_MUTED));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        let gap = (ui.available_width() - 96.0).max(0.0);
                        ui.add_space(gap);
                        if ui.add(egui::Button::new(RichText::new("知道了").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(96.0, 34.0))).clicked() {
                            self.show_about = false;
                        }
                    });
                });
            if !open {
                self.show_about = false;
            }
        }

        if let Some(kind) = self.confirm {
            let title = match kind {
                ConfirmKind::Transfer => "确认开始安全转移？",
            };
            let mut action: Option<bool> = None; // Some(true)=确认 Some(false)=取消
            let derived_targets = self.derived_targets();
            egui::Window::new(RichText::new(title).size(16.0).strong())
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(egui::Frame::none().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).rounding(14.0).inner_margin(egui::Margin::same(22.0)))
                .show(ctx, |ui| {
                    ui.set_max_width(520.0);
                    match kind {
                        ConfirmKind::Transfer => {
                            ui.label(RichText::new("执行顺序：整批预检 → 复制/准备文件 → 写系统指向并读回核对 → 成功后清源。").size(12.5).color(TEXT_MUTED));
                            ui.label(RichText::new("任何一项预检失败都会整批拦截；单项目改指向失败不会删除源文件。").size(12.5).color(GREEN));
                            if self.custom_root_icon {
                                ui.label(RichText::new(format!("已勾选自定义图标：所选项目全部转移成功后，自动给新个人根目录应用 {}。", folder_icon::short_icon_label(&self.icon_source))).size(12.0).color(ACCENT));
                            }
                            ui.add_space(6.0);
                            for i in 0..6 {
                                if self.selected[i] {
                                    ui.label(RichText::new(format!("• {}  →  {}", self.specs[i].label, derived_targets[i])).size(12.5));
                                }
                            }
                        }
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        let ok_btn = egui::Button::new(RichText::new("确认执行").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(110.0, 34.0));
                        if ui.add(ok_btn).clicked() {
                            action = Some(true);
                        }
                        if ui.add(egui::Button::new("取消").min_size(egui::vec2(88.0, 34.0)).rounding(8.0)).clicked() {
                            action = Some(false);
                        }
                    });
                });
            if let Some(yes) = action {
                self.confirm = None;
                if yes {
                    match kind {
                        ConfirmKind::Transfer => self.start_worker(),
                    }
                }
            }
        }

        if self.result_popup.is_some() {
            let mut close = false;
            if let Some((ok, summary)) = &self.result_popup {
                let title = if *ok { "处理完成" } else { "处理结果（请留意未成功项）" };
                egui::Window::new(RichText::new(title).size(16.0).strong().color(if *ok { GREEN } else { AMBER }))
                    .collapsible(false)
                    .resizable(true)
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .default_width(480.0)
                    .frame(egui::Frame::none().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).rounding(14.0).inner_margin(egui::Margin::same(22.0)))
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for line in summary.lines() {
                                ui.label(RichText::new(line).size(13.0).color(TEXT_DARK));
                                ui.add_space(2.0);
                            }
                        });
                        ui.add_space(12.0);
                        if ui.add(egui::Button::new(RichText::new("知道了").color(Color32::WHITE).strong()).fill(ACCENT_HOVER).rounding(8.0).min_size(egui::vec2(100.0, 34.0))).clicked() {
                            close = true;
                        }
                    });
            }
            if close {
                self.result_popup = None;
            }
        }
    }
}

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

fn os_subtitle() -> String {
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

fn make_icon() -> Arc<egui::IconData> {
    let size = 64u32;
    let rgba = pftool::icon::render_rgba(size as usize);
    Arc::new(egui::IconData { rgba, width: size, height: size })
}

fn apply_rounded_corners() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible};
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

fn initial_center_logical() -> (f32, f32) {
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

fn main() -> eframe::Result<()> {
    let (init_x, init_y) = initial_center_logical();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 628.0])
            .with_min_inner_size([860.0, 560.0])
            .with_position(egui::pos2(init_x, init_y))
            .with_decorations(false)
            .with_title("个人文件夹转移工具")
            .with_icon(make_icon()),
        ..Default::default()
    };
    eframe::run_native("个人文件夹转移工具", options, Box::new(|cc| Ok(Box::new(PftApp::new(cc)))))
}

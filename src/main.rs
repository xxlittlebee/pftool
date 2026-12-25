#![windows_subsystem = "windows"]
#![allow(float_literal_f32_fallback)]

use eframe::egui::{self, Color32, RichText, Stroke};
use pft_win11::core;
use std::path::PathBuf;
use std::process::Command;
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
    Restore,
    RestartExplorer,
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
    targets: Vec<String>,
    base_root: String,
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
    maximized: bool,
    dwm_init: bool,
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
        let targets = specs
            .iter()
            .map(|s| core::target_path_for(&base, s).to_string_lossy().to_string())
            .collect();

        let (tx, rx) = channel();
        let mut app = Self {
            specs,
            current,
            selected: [true; 6],
            targets,
            base_root,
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
            maximized: false,
            dwm_init: false,
        };
        app.push_log("已加载六个常用文件夹，默认全部勾选（基于系统 Known Folder 接口）。", ACCENT);
        app
    }

    fn push_log(&mut self, text: impl Into<String>, color: Color32) {
        self.logs.push(LogItem { text: text.into(), color });
        if self.logs.len() > 500 {
            self.logs.drain(0..self.logs.len() - 500);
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

    fn apply_base_to_rows(&mut self) {
        let base = PathBuf::from(self.base_root.trim());
        if self.base_root.trim().is_empty() {
            return;
        }
        for (i, s) in self.specs.iter().enumerate() {
            self.targets[i] = core::target_path_for(&base, s).to_string_lossy().to_string();
        }
        self.push_log(format!("已把统一根目录 {} 应用到六行。", base.display()), ACCENT);
    }

    fn start_worker(&mut self, is_restore: bool) {
        if self.running {
            return;
        }
        let chosen: Vec<usize> = (0..6).filter(|&i| self.selected[i]).collect();
        if chosen.is_empty() {
            self.push_log("未勾选任何文件夹，操作已取消。", AMBER);
            return;
        }
        self.running = true;
        self.progress = 0.0;
        self.status_text = if is_restore { "正在恢复默认位置…".into() } else { "正在安全转移…".into() };
        self.push_log("────────────────────────────────────────", TEXT_MUTED);
        self.push_log(self.status_text.clone(), ACCENT);

        let specs: Vec<core::FolderSpec> = chosen.iter().map(|&i| self.specs[i].clone_spec()).collect();
        let targets: Vec<PathBuf> = chosen.iter().map(|&i| PathBuf::from(&self.targets[i])).collect();
        let move_files = self.move_files;
        let tx = self.tx.clone();
        let ctx = self.ctx_handle.clone();

        thread::spawn(move || {
            core::init_com();
            if !is_restore {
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
            }

            let total = specs.len();
            let mut ok = 0usize;
            let mut fail = 0usize;
            let mut lines = Vec::new();
            for (idx, (s, t)) in specs.iter().zip(targets.iter()).enumerate() {
                let dst = if is_restore {
                    match core::default_windows_path(s) {
                        Ok(d) => d,
                        Err(e) => {
                            fail += 1;
                            lines.push(format!("{}：读取系统默认位置失败（{}）", s.label, e));
                            let _ = tx.send(BgEvent::Log(lines.last().unwrap().clone(), RED));
                            continue;
                        }
                    }
                } else {
                    t.clone()
                };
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

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, BORDER))
        .rounding(egui::Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(16.0, 14.0))
}

impl eframe::App for PftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if !self.dwm_init {
            self.dwm_init = true;
            apply_rounded_corners();
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::same(18.0)))
            .show(ctx, |ui| {
                // 一体化自定义标题栏（与界面背景同色，融合为一体）
                let (band, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::hover());
                let btn_y = band.top() + 6.0;
                let close_r = egui::Rect::from_min_size(egui::pos2(band.right() - 42.0, btn_y), egui::vec2(40.0, 38.0));
                let max_r = egui::Rect::from_min_size(egui::pos2(band.right() - 84.0, btn_y), egui::vec2(40.0, 38.0));
                let min_r = egui::Rect::from_min_size(egui::pos2(band.right() - 126.0, btn_y), egui::vec2(40.0, 38.0));
                let info_r = egui::Rect::from_min_size(egui::pos2(min_r.left() - 40.0, btn_y), egui::vec2(34.0, 38.0));

                // 状态胶囊（放在最小化按钮左侧，不与标题文字重叠）
                let pw = (self.status_text.chars().count() as f32 * 13.0 + 36.0).clamp(86.0, 190.0);
                let pill_r = egui::Rect::from_min_size(egui::pos2(info_r.left() - pw - 10.0, btn_y + 4.0), egui::vec2(pw, 30.0));

                // 左侧可拖动区域（到右侧按钮组之前为止，避免点按钮误拖窗口）
                let drag_r = egui::Rect::from_min_max(band.left_top(), egui::pos2(pill_r.left() - 10.0, band.bottom()));
                let drag_resp = ui.interact(drag_r, egui::Id::new("seamless_titlebar_drag"), egui::Sense::drag());
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    self.maximized = !self.maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.maximized));
                }
                ui.allocate_ui_at_rect(drag_r, |ui| {
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.add_space(2.0);
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 10.0, ACCENT);
                        draw_folder_icon(ui.painter(), rect, Color32::WHITE);
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.add_space(1.0);
                            ui.label(RichText::new("个人文件夹转移工具").size(19.0).strong().color(TEXT_DARK));
                            ui.label(RichText::new(&self.subtitle).size(11.5).color(TEXT_MUTED));
                        });
                    });
                });

                ui.allocate_ui_at_rect(pill_r, |ui| {
                    egui::Frame::none()
                        .fill(Color32::WHITE)
                        .stroke(Stroke::new(1.0, BORDER))
                        .rounding(egui::Rounding::same(15.0))
                        .inner_margin(egui::Margin::symmetric(11.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.5, if self.running { AMBER } else { GREEN });
                                ui.label(RichText::new(&self.status_text).size(12.0).color(TEXT_DARK));
                            });
                        });
                });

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

                // 最小化 / 最大化 / 关闭 自绘按钮
                let min_resp = ui.interact(min_r, egui::Id::new("tb_min"), egui::Sense::click());
                let max_resp = ui.interact(max_r, egui::Id::new("tb_max"), egui::Sense::click());
                let close_resp = ui.interact(close_r, egui::Id::new("tb_close"), egui::Sense::click());
                for (r, resp, kind) in [(min_r, &min_resp, 0u8), (max_r, &max_resp, 1u8), (close_r, &close_resp, 2u8)] {
                    if resp.hovered() {
                        let bg = if kind == 2 { Color32::from_rgb(0xE8, 0x11, 0x23) } else { Color32::from_rgb(0xE2, 0xE8, 0xF0) };
                        ui.painter().rect_filled(r, 8.0, bg);
                    }
                    let ink = if kind == 2 && resp.hovered() { Color32::WHITE } else { TEXT_DARK };
                    let c = r.center();
                    let st = Stroke::new(1.35, ink);
                    match kind {
                        0 => { ui.painter().line_segment([egui::pos2(c.x - 6.0, c.y), egui::pos2(c.x + 6.0, c.y)], st); }
                        1 => {
                            if self.maximized {
                                ui.painter().rect_stroke(egui::Rect::from_center_size(egui::pos2(c.x - 2.0, c.y - 2.0), egui::vec2(9.0, 9.0)), 1.5, st);
                                ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y - 6.0), egui::pos2(c.x + 5.0, c.y - 6.0)], st);
                                ui.painter().line_segment([egui::pos2(c.x + 5.0, c.y - 6.0), egui::pos2(c.x + 5.0, c.y - 1.0)], st);
                            } else {
                                ui.painter().rect_stroke(egui::Rect::from_center_size(c, egui::vec2(11.0, 11.0)), 1.5, st);
                            }
                        }
                        _ => {
                            ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y - 5.0), egui::pos2(c.x + 5.0, c.y + 5.0)], st);
                            ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y + 5.0), egui::pos2(c.x + 5.0, c.y - 5.0)], st);
                        }
                    };
                }
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if max_resp.clicked() {
                    self.maximized = !self.maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.maximized));
                }
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                ui.add_space(10.0);

                // 统一目标根目录卡片
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("统一目标根目录").size(14.0).strong());
                        ui.label(RichText::new("填好后点右侧应用按钮，一键同步").size(12.0).color(TEXT_MUTED));
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let btn_w = 218.0;
                        let edit_w = (ui.available_width() - btn_w - 12.0).max(200.0);
                        ui.add_enabled_ui(!self.running, |ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.base_root).desired_width(edit_w).font(egui::FontId::proportional(13.5)));
                            ui.add_space(4.0);
                            if ui.add_sized([92.0, 32.0], egui::Button::new("浏览…").fill(Color32::from_rgb(0xF1, 0xF5, 0xF9))).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.base_root = dir.to_string_lossy().to_string();
                                }
                            }
                            if ui.add_sized([96.0, 32.0], egui::Button::new(RichText::new("应用").color(ACCENT)).fill(Color32::from_rgb(0xEF, 0xF6, 0xFF))).clicked() {
                                self.apply_base_to_rows();
                            }
                        });
                    });
                });

                ui.add_space(10.0);

                // 六行文件夹卡片
                for i in 0..6 {
                    egui::Frame::none()
                        .fill(if self.selected[i] { Color32::WHITE } else { Color32::from_rgb(0xF8, 0xFA, 0xFC) })
                        .stroke(Stroke::new(1.0, if self.selected[i] { Color32::from_rgb(0xBF, 0xDB, 0xFE) } else { BORDER }))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (rr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::hover());
                            let cy = rr.center().y;

                            // 勾选框
                            let cb_r = egui::Rect::from_center_size(egui::pos2(rr.left() + 10.0, cy), egui::vec2(20.0, 20.0));
                            ui.allocate_ui_at_rect(cb_r, |ui| {
                                ui.add_enabled_ui(!self.running, |ui| { ui.checkbox(&mut self.selected[i], ""); });
                            });

                            // 彩色文件夹图标
                            let br = egui::Rect::from_center_size(egui::pos2(rr.left() + 48.0, cy), egui::vec2(38.0, 38.0));
                            ui.painter().rect_filled(br, 9.0, BADGES[i].0);
                            draw_folder_icon(ui.painter(), br.shrink(6.0), BADGES[i].1);

                            // 文件夹名称（中文 + 英文）
                            let name_x = rr.left() + 76.0;
                            ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(name_x, cy - 20.0), egui::vec2(90.0, 20.0)), |ui| {
                                ui.label(RichText::new(self.specs[i].label).size(15.0).strong());
                            });
                            ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(name_x, cy + 2.0), egui::vec2(90.0, 16.0)), |ui| {
                                ui.label(RichText::new(self.specs[i].folder_name).size(11.0).color(TEXT_MUTED));
                            });

                            // 严格统一的垂直基准：标题顶 Y = rr.top()+5，框顶 Y = rr.top()+24，框高 28
                            let label_y = rr.top() + 5.0;
                            let box_top = rr.top() + 24.0;
                            let box_h = 28.0;
                            let cur_x = rr.left() + 174.0;
                            let cur_w = 340.0;
                            let cur_box = egui::Rect::from_min_size(egui::pos2(cur_x, box_top), egui::vec2(cur_w, box_h));

                            ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(cur_x, label_y), egui::vec2(cur_w, 16.0)), |ui| {
                                ui.label(RichText::new("当前系统位置").size(10.5).color(TEXT_MUTED));
                            });
                            ui.painter().rect_filled(cur_box, 7.0, Color32::from_rgb(0xF8, 0xFA, 0xFC));
                            ui.painter().rect_stroke(cur_box, 7.0, Stroke::new(1.0, BORDER));
                            let (txt, col) = match &self.current[i] {
                                Some(p) => (p.clone(), TEXT_DARK),
                                None => ("读取失败（可点下方刷新重试）".to_string(), RED),
                            };
                            let clip_painter = ui.painter().with_clip_rect(cur_box.shrink2(egui::vec2(8.0, 0.0)));
                            clip_painter.text(
                                egui::pos2(cur_box.left() + 9.0, cur_box.center().y),
                                egui::Align2::LEFT_CENTER,
                                txt,
                                egui::FontId::monospace(12.0),
                                col,
                            );

                            // 箭头（与两个框同一中心线）
                            let arrow_x = cur_box.right() + 20.0;
                            ui.painter().text(
                                egui::pos2(arrow_x, cy + 8.0),
                                egui::Align2::CENTER_CENTER,
                                "→",
                                egui::FontId::proportional(16.0),
                                TEXT_MUTED,
                            );

                            // 目标位置列：标签与框体与左侧完全同 Y、同高
                            let target_x = arrow_x + 26.0;
                            let target_w = (rr.right() - 104.0 - target_x).max(180.0);
                            let target_box = egui::Rect::from_min_size(egui::pos2(target_x, box_top), egui::vec2(target_w, box_h));
                            ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(target_x, label_y), egui::vec2(target_w, 16.0)), |ui| {
                                ui.label(RichText::new("目标位置（可单独修改）").size(10.5).color(TEXT_MUTED));
                            });
                            ui.painter().rect_filled(target_box, 7.0, Color32::from_rgb(0xF8, 0xFA, 0xFC));
                            ui.painter().rect_stroke(target_box, 7.0, Stroke::new(1.0, BORDER));
                            ui.allocate_ui_at_rect(egui::Rect::from_min_size(egui::pos2(target_x, box_top + 1.5), egui::vec2(target_w, box_h - 1.5)), |ui| {
                                ui.add_enabled_ui(!self.running && self.selected[i], |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.targets[i])
                                            .frame(false)
                                            .margin(egui::Margin::symmetric(8.0, 6.0))
                                            .font(egui::FontId::monospace(12.0)),
                                    );
                                });
                            });

                            // 右侧状态胶囊（固定位置）
                            let same = self.current[i].as_deref().map(|c| norm_str(c) == norm_str(&self.targets[i])).unwrap_or(false);
                            let (tag, bg_c, fg_c) = if !self.selected[i] {
                                ("未选择", Color32::from_rgb(0xF1, 0xF5, 0xF9), TEXT_MUTED)
                            } else if same {
                                ("位置相同", Color32::from_rgb(0xF1, 0xF5, 0xF9), TEXT_MUTED)
                            } else if self.move_files {
                                ("转移文件", Color32::from_rgb(0xDC, 0xFC, 0xE7), GREEN)
                            } else {
                                ("仅改指向", Color32::from_rgb(0xEF, 0xF6, 0xFF), ACCENT)
                            };
                            let tag_r = egui::Rect::from_center_size(egui::pos2(rr.right() - 46.0, cy), egui::vec2(76.0, 26.0));
                            ui.painter().rect_filled(tag_r, 12.0, bg_c);
                            ui.painter().text(tag_r.center(), egui::Align2::CENTER_CENTER, tag, egui::FontId::proportional(11.0), fg_c);
                        });
                    ui.add_space(6.0);
                }

                ui.add_space(2.0);
                // 操作栏
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.move_files, RichText::new("转移现有文件（先复制验证，确认改指向成功后再清源）").size(12.5));
                        ui.add_space(4.0);
                        ui.small_button("全选").clicked().then(|| self.selected = [true; 6]);
                        ui.small_button("清空").clicked().then(|| self.selected = [false; 6]);
                        if ui.small_button("刷新路径").clicked() && !self.running {
                            self.refresh_paths();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let count = self.selected.iter().filter(|&&b| b).count();
                            let main_btn = egui::Button::new(RichText::new(format!("开始转移所选 ({})", count)).size(14.5).strong().color(Color32::WHITE))
                                .fill(if self.running { TEXT_MUTED } else { ACCENT })
                                .rounding(9.0)
                                .min_size(egui::vec2(168.0, 40.0));
                            if ui.add_enabled(!self.running, main_btn).on_hover_text("执行完整预检，预检有任何问题都不会动文件").clicked() {
                                self.confirm = Some(ConfirmKind::Transfer);
                            }
                            if ui.add_enabled(!self.running, egui::Button::new(RichText::new("恢复 Windows 默认").size(13.0).color(TEXT_DARK)).min_size(egui::vec2(138.0, 40.0)).rounding(9.0)).clicked() {
                                self.confirm = Some(ConfirmKind::Restore);
                            }
                            if ui.add_enabled(!self.running, egui::Button::new(RichText::new("重启资源管理器").size(12.5).color(AMBER)).min_size(egui::vec2(112.0, 40.0)).rounding(9.0)).clicked() {
                                self.confirm = Some(ConfirmKind::RestartExplorer);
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
        if self.confirm.is_some() || self.result_popup.is_some() || self.show_about {
            // 半透明遮罩
            let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("pft_dim"));
            let screen = ctx.screen_rect();
            ctx.layer_painter(layer).rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(15, 23, 42, 90));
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
                        ui.painter().rect_filled(rect, 11.0, ACCENT);
                        draw_folder_icon(ui.painter(), rect, Color32::WHITE);
                        ui.vertical(|ui| {
                            ui.add_space(2.0);
                            ui.label(RichText::new("个人文件夹转移工具").size(17.0).strong().color(TEXT_DARK));
                            ui.label(RichText::new("Personal Folder Transfer Tool · v1.0.0").size(11.5).color(TEXT_MUTED));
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
                ConfirmKind::Restore => "确认恢复 Windows 默认位置？",
                ConfirmKind::RestartExplorer => "重启 Windows 资源管理器？",
            };
            let mut action: Option<bool> = None; // Some(true)=确认 Some(false)=取消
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
                            ui.add_space(6.0);
                            for i in 0..6 {
                                if self.selected[i] {
                                    ui.label(RichText::new(format!("• {}  →  {}", self.specs[i].label, self.targets[i])).size(12.5));
                                }
                            }
                        }
                        ConfirmKind::Restore => {
                            ui.label(RichText::new("将把勾选的文件夹恢复为 Windows 默认系统路径（如 C:\\Users\\<你>\\Desktop）。").size(12.5));
                            ui.add_space(6.0);
                            ui.checkbox(&mut self.move_files, "同时把现有文件搬回默认目录（取消勾选则仅修改指向）");
                        }
                        ConfirmKind::RestartExplorer => {
                            ui.label(RichText::new("会关闭并立即重新启动 explorer.exe，任务栏和桌面会闪一下重新加载，不会注销你的账号。").size(12.5));
                            ui.label(RichText::new("请确认资源管理器窗口里没有正在进行的文件复制。").size(12.0).color(AMBER));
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
                        ConfirmKind::Transfer => self.start_worker(false),
                        ConfirmKind::Restore => self.start_worker(true),
                        ConfirmKind::RestartExplorer => {
                            self.push_log("正在重启资源管理器…", AMBER);
                            let _ = Command::new("taskkill").args(["/f", "/im", "explorer.exe"]).status();
                            thread::sleep(std::time::Duration::from_millis(600));
                            let _ = Command::new("explorer.exe").spawn();
                            self.push_log("资源管理器已重新启动。", GREEN);
                        }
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

fn norm_str(s: &str) -> String {
    s.trim().trim_end_matches('\\').to_lowercase().replace('/', "\\")
}

fn make_icon() -> Arc<egui::IconData> {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            // 圆角蓝底
            let cx = x as i32 - 32;
            let cy = y as i32 - 32;
            let in_round = cx.abs() <= 28 && cy.abs() <= 28 || (cx.abs() <= 24 && cy.abs() <= 28) || (cx.abs() <= 28 && cy.abs() <= 24);
            if in_round {
                rgba[idx] = 0x25;
                rgba[idx + 1] = 0x63;
                rgba[idx + 2] = 0xEB;
                rgba[idx + 3] = 0xFF;
            }
            // 白色文件夹
            if (14..=24).contains(&x) && (21..=27).contains(&y) || (11..=52).contains(&x) && (25..=45).contains(&y) {
                rgba[idx] = 0xFF;
                rgba[idx + 1] = 0xFF;
                rgba[idx + 2] = 0xFF;
                rgba[idx + 3] = 0xFF;
            }
        }
    }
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
                    let phys_w = 1080.0 * scale;
                    let phys_h = 940.0 * scale;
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
            .with_inner_size([1080.0, 940.0])
            .with_min_inner_size([960.0, 880.0])
            .with_position(egui::pos2(init_x, init_y))
            .with_decorations(false)
            .with_title("个人文件夹转移工具")
            .with_icon(make_icon()),
        ..Default::default()
    };
    eframe::run_native("个人文件夹转移工具", options, Box::new(|cc| Ok(Box::new(PftApp::new(cc)))))
}

use super::*;
use pftool::precheck;

impl PftApp {
    pub(super) fn show_modals(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() {
            if !self.move_files {
                self.merge_scan = None;
                self.merge_scan_busy = false;
            } else {
                let cur_t = self.derived_targets();
                let cur_key = core::merge_scan_key(self.move_files, &self.selected, &cur_t);
                if cur_key != self.merge_scan_key {
                    self.start_merge_scan();
                }
            }
        }

        if self.confirm.is_some() || self.result_popup.is_some() || self.show_about || self.show_icon_picker || self.dry_run_popup.is_some() {
            // 半透明遮罩：占住全屏并吞掉鼠标点击/拖拽/悬停，背景像素配色不变，弹窗在 Foreground 层不受影响
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("pft_modal_shield"))
                .order(egui::Order::Middle)
                .fixed_pos(screen.min)
                .interactable(true)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                    ui.painter().rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(15, 23, 42, 90));
                });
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
                    ui.label(RichText::new("点击格子选择图标（不立即修改文件），再点下方「应用图标」只改图标；点图标块也可快速换样式。").size(12.0).color(TEXT_MUTED));
                    let scope_text = {
                        let r = match self.current_personal_root() {
                            Ok(p) => p.to_string_lossy().to_string(),
                            Err(_) => "受保护限制：当前无统一的独立个人根目录，应用时将跳过".into(),
                        };
                        format!("目标文件夹（当前电脑设置的个人文件夹根目录）：{}", r)
                    };
                    ui.label(RichText::new(scope_text).size(12.0).color(TEXT_DARK));
                    ui.add_space(10.0);
                    const GALLERY: [i32; 12] = [83, 74, 9, 54, 3, 4, 5, 13, 49, 60, 72, 91];
                    for row in 0..2 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.add_space(66.0);
                            for col in 0..6 {
                                let idx = GALLERY[row * 6 + col];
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
                        if ui.add_sized([132.0, 32.0], egui::Button::new(RichText::new("用推荐图标 (#09)").size(12.0)).rounding(8.0)).clicked() {
                            self.icon_source = folder_icon::recommended_icon_ref();
                        }
                        if ui.add_sized([140.0, 32.0], egui::Button::new(RichText::new("浏览 .ico 图标文件…").size(12.0)).rounding(8.0)).clicked() {
                            if let Some(p) = rfd::FileDialog::new().add_filter("Windows 图标", &["ico"]).pick_file() {
                                self.icon_source = format!("{},0", p.to_string_lossy());
                            }
                        }
                        if ui.add_sized([124.0, 32.0], egui::Button::new(RichText::new("应用图标").color(Color32::from_rgb(0x1D, 0x4E, 0xD8)).size(12.5)).rounding(8.0))
                            .on_hover_text("只给目标文件夹设置当前选中的图标，不移动任何文件夹")
                            .clicked()
                        {
                            self.apply_selected_icon();
                        }
                        if ui.add_sized([112.0, 32.0], egui::Button::new(RichText::new("恢复默认图标").size(12.0)).rounding(8.0))
                            .on_hover_text("清除目标文件夹的自定义图标、恢复系统默认图标，只改图标不动位置")
                            .clicked()
                        {
                            self.clear_selected_icon();
                        }
                    });
                    ui.add_space(12.0);
                    ui.label(RichText::new("自定义显示名称（只改资源管理器里显示的字，如 Desktop 显示成「桌面」，真实目录名与路径不变）：").size(12.0).color(TEXT_MUTED));
                    ui.horizontal(|ui| {
                        ui.allocate_ui(egui::vec2(280.0, 32.0), |ui| {
                            ui.add_sized([280.0, 32.0], egui::TextEdit::singleline(&mut self.display_name_input).vertical_align(egui::Align::Center).hint_text("输入显示名称，例如 iceshell"));
                        });
                        if ui.add_sized([124.0, 32.0], egui::Button::new(RichText::new("应用名称").color(Color32::from_rgb(0x1D, 0x4E, 0xD8)).size(12.5)).rounding(8.0)).clicked() {
                            self.apply_display_name();
                        }
                        if ui.add_sized([112.0, 32.0], egui::Button::new(RichText::new("恢复默认名称").size(12.0)).rounding(8.0)).clicked() {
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
                            ui.label(RichText::new("执行顺序：逐项预检 → 复制/准备文件 → 完整性核对 → 写系统指向并读回核对 → 确认后清源。").size(12.5).color(TEXT_MUTED));
                            ui.label(RichText::new("逐项预检：未通过项单独跳过并列出，其余继续；全部未过或目标跨源嵌套则不动任何文件。").size(12.5).color(GREEN));
                            if self.exe_on_desktop && self.selected[0] {
                                ui.label(RichText::new("注意：程序当前放在桌面运行，桌面转移可能不完整，建议退出后把软件移到 D 盘目录再运行。").size(12.0).color(AMBER));
                            }
                            let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
                            let chosen_cur: Vec<Option<String>> = (0..6).filter(|&i| self.selected[i]).map(|i| self.current[i].clone()).collect();
                            if core::all_paths_on_non_system_drive(&chosen_cur, &sys_drive) {
                                ui.label(RichText::new("当前勾选项均已位于非系统盘（存放位置安全）；目标与当前一致的项目会自动跳过。").size(12.0).color(GREEN));
                            }
                            if self.custom_root_icon {
                                ui.label(RichText::new(format!("已勾选自定义图标：所选项目全部转移成功后，自动给新个人根目录应用 {}。", folder_icon::short_icon_label(&self.icon_source))).size(12.0).color(ACCENT));
                            }
                            if !self.move_files {
                                ui.label(RichText::new("仅修改系统指向，不搬动文件、不写入目标，不会发生覆盖。").size(12.0).color(TEXT_MUTED));
                            } else if self.merge_scan_busy {
                                ui.label(RichText::new("正在后台扫描目标目录的合并/覆盖情况…（可随时点「取消」，结果出来前「确认执行」暂不可用）").size(12.0).color(ACCENT));
                            } else if let Some(infos) = &self.merge_scan {
                                let shown: Vec<&core::TargetMergeInfo> = infos.iter().filter(|m| m.dst_exists).collect();
                                if !shown.is_empty() {
                                    ui.add_space(4.0);
                                    for m in &shown {
                                        if m.same_name_total == 0 {
                                            ui.label(RichText::new(format!("• {}：目标已存在（内含 {} 个文件），没有同名文件，将直接并入。", m.label, m.dst_files_total)).size(12.0).color(TEXT_MUTED));
                                        } else {
                                            ui.label(RichText::new(format!("• {}：目标已有 {} 个文件；同名 {} 个（{} 个将被写入，{} 个同大小待内容核对）", m.label, m.dst_files_total, m.same_name_total, m.overwrite_candidates, m.same_size_time)).size(12.0).color(AMBER));
                                        }
                                    }
                                    ui.label(RichText::new("合并说明：同名且大小或时间不同的文件会被源写入；同名同大小同时间的文件执行时会做内容哈希核对，若内容不同会拦下该项、绝不删源；与当前位置一致的项目自动跳过、不参与统计。").size(11.5).color(TEXT_MUTED));
                                    if infos.iter().any(|m| m.overwrite_candidates > 0) {
                                        ui.checkbox(&mut self.confirm_overwrite_ok, RichText::new("我已了解会合并并覆盖同名文件，重要数据已备份").size(12.5).color(TEXT_DARK));
                                    }
                                }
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
                        let need_warn = self.move_files && self.merge_scan.as_ref().map(|v| v.iter().any(|m| m.overwrite_candidates > 0)).unwrap_or(false);
                        let scan_ready = !self.move_files || (self.merge_scan.is_some() && !self.merge_scan_busy);
                        let can_run = scan_ready && (!need_warn || self.confirm_overwrite_ok);
                        let ok_btn = egui::Button::new(RichText::new("确认执行").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(110.0, 34.0));
                        if ui.add_enabled(can_run, ok_btn).on_hover_text(if self.move_files && (self.merge_scan_busy || self.merge_scan.is_none()) { "正在统计目标覆盖情况" } else if need_warn && !self.confirm_overwrite_ok { "请先勾选上方覆盖风险确认项" } else { "确认后开始执行" }).clicked() {
                            action = Some(true);
                        }
                        if ui.add(egui::Button::new("取消").min_size(egui::vec2(88.0, 34.0)).rounding(8.0)).clicked() {
                            action = Some(false);
                        }
                    });
                });
            if let Some(yes) = action {
                self.confirm = None;
                self.merge_scan = None;
                self.merge_scan_busy = false;
                self.merge_scan_token = self.merge_scan_token.wrapping_add(1);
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
        if let Some((clean, lines)) = &self.dry_run_popup {
            let mut close = false;
            egui::Window::new(RichText::new("试运行检查报告（只读，未做任何改动）").size(15.5).strong().color(if *clean { GREEN } else { AMBER }))
                .collapsible(false)
                .resizable(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(680.0)
                .frame(egui::Frame::none().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).rounding(14.0).inner_margin(egui::Margin::same(20.0)))
                .show(ctx, |ui| {
                    ui.label(RichText::new("下方为点击那一刻的快照结果；同名覆盖统计仅供参考，真正开始转移前确认弹窗仍会按当时目标重新扫描核对。").size(11.5).color(TEXT_MUTED))
                        .on_hover_text("只读试运行全程未修改系统 Known Folder 路径、未复制/移动/删除文件、未写 previous_paths.tsv、未应用自定义图标。");
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (tone, text) in lines {
                            let c = match tone {
                                precheck::Tone::Green => GREEN,
                                precheck::Tone::Amber => AMBER,
                                precheck::Tone::Red => RED,
                                precheck::Tone::Accent => ACCENT,
                                precheck::Tone::Muted => TEXT_MUTED,
                            };
                            ui.label(RichText::new(text).size(12.0).color(c));
                            ui.add_space(3.0);
                        }
                    });
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(100.0, 34.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                            if ui.add(egui::Button::new(RichText::new("知道了").color(Color32::WHITE).strong()).fill(ACCENT).rounding(8.0).min_size(egui::vec2(100.0, 34.0))).clicked() {
                                close = true;
                            }
                        });
                    });
                });
            if close {
                self.dry_run_popup = None;
            }
        }
    }
}

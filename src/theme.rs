//! 界面主题：现代扁平风格的配色、圆角、间距，集中在这里改。

use egui::{Color32, Rounding, Stroke, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// 强调色（靛蓝），选中项、链接、主按钮都用它
pub const ACCENT: Color32 = Color32::from_rgb(99, 102, 241);

/// 按给定不透明度 `alpha`（`0.0..=1.0`）构造带透明度的着色，用于语义胶囊底色与描边。
pub(crate) fn tint(c: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}
/// 运行中
pub const OK: Color32 = Color32::from_rgb(34, 197, 94);
pub const ERR: Color32 = Color32::from_rgb(239, 68, 68);
/// 加载中
pub const WARN: Color32 = Color32::from_rgb(245, 158, 11);
/// 未运行
#[allow(dead_code)]
pub const IDLE: Color32 = Color32::from_rgb(156, 163, 175);

/// 浅色 / 深色配色（三层纵深：导航轨 bg_rail < 画布 bg < 卡片 surface < 控件 control）
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg_rail: Color32,
    pub bg: Color32,
    pub surface: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub terminal: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub text_muted: Color32,
    pub accent_soft: Color32,
}

impl Theme {
    pub fn from_ctx(ctx: &egui::Context) -> Self {
        let dark = ctx.style().visuals.dark_mode;
        if dark {
            Self {
                dark,
                bg_rail: Color32::from_rgb(13, 15, 20),       // #0D0F14 最深导航轨
                bg: Color32::from_rgb(19, 22, 28),            // #13161C 主画布底色
                surface: Color32::from_rgb(27, 31, 40),       // #1B1F28 卡片/浮层底色
                control: Color32::from_rgb(34, 38, 50),       // #222632 控件底色
                hover: Color32::from_rgb(43, 48, 64),         // #2B3040 悬停底色
                terminal: Color32::from_rgb(11, 13, 17),      // #0B0D11 日志/终端深底
                border: Color32::from_rgb(42, 48, 62),        // #2A303E 静默细边框
                border_strong: Color32::from_rgb(58, 65, 84), // #3A4154 悬停/弹层边框
                text: Color32::from_rgb(241, 245, 249),       // #F1F5F9 主文字
                text_weak: Color32::from_rgb(156, 170, 190),  // #9CAABE 次要文字
                text_muted: Color32::from_rgb(122, 137, 158), // #7A899E 占位/副标题（≥4.8:1）
                accent_soft: Color32::from_rgba_unmultiplied(99, 102, 241, 48),
            }
        } else {
            Self {
                dark,
                bg_rail: Color32::from_rgb(236, 239, 245),    // #ECEFF5 导航轨浅灰
                bg: Color32::from_rgb(244, 246, 250),         // #F4F6FA 主画布浅底
                surface: Color32::from_rgb(255, 255, 255),    // #FFFFFF 卡片白底
                control: Color32::from_rgb(247, 248, 251),    // #F7F8FB 控件底色
                hover: Color32::from_rgb(233, 237, 245),      // #E9EDF5 悬停底色
                terminal: Color32::from_rgb(248, 250, 252),   // #F8FAFC 日志/终端浅底
                border: Color32::from_rgb(226, 230, 238),     // #E2E6EE 细边框
                border_strong: Color32::from_rgb(203, 210, 223), // #CBD2DF 强调细边
                text: Color32::from_rgb(24, 29, 39),          // #181D27 主文字
                text_weak: Color32::from_rgb(75, 85, 99),     // #4B5563 次要文字
                text_muted: Color32::from_rgb(107, 114, 128), // #6B7280 副标题/占位符（≥4.5:1）
                accent_soft: Color32::from_rgb(233, 235, 255),
            }
        }
    }

    pub fn rounding(&self) -> Rounding {
        Rounding::same(12.0)
    }

    /// 卡片：浮于画布之上的圆角表面容器（附柔和阴影增强层次感）
    pub fn card(&self) -> egui::Frame {
        egui::Frame::none()
            .fill(self.surface)
            .stroke(Stroke::new(1.0_f32, self.border))
            .rounding(self.rounding())
            .inner_margin(egui::Margin::symmetric(16.0, 14.0))
            .shadow(egui::epaint::Shadow {
                offset: Vec2::new(0.0, 2.0),
                blur: 8.0,
                spread: 0.0,
                color: Color32::from_black_alpha(if self.dark { 28 } else { 10 }),
            })
    }
}

/// 把整套视觉风格装进 ctx
pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let t = Theme::from_ctx(ctx);
    let dark = t.dark;

    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    v.panel_fill = t.bg;
    v.window_fill = t.surface;
    v.extreme_bg_color = t.terminal;
    v.faint_bg_color = if dark {
        Color32::from_rgb(33, 38, 49)
    } else {
        Color32::from_rgb(240, 242, 246)
    };
    v.code_bg_color = v.extreme_bg_color;
    v.override_text_color = Some(t.text);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = t.accent_soft;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.warn_fg_color = readable_accent(WARN, dark);
    v.error_fg_color = readable_accent(ERR, dark);
    v.window_stroke = Stroke::new(1.0_f32, t.border);
    v.window_rounding = Rounding::same(12.0);
    v.menu_rounding = Rounding::same(10.0);
    v.button_frame = true;
    v.striped = false;
    v.window_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 6.0),
        blur: 18.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if dark { 80 } else { 24 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 8.0),
        blur: 24.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if dark { 110 } else { 32 }),
    };

    let r = Rounding::same(8.0);
    v.widgets.noninteractive.bg_fill = t.surface;
    v.widgets.noninteractive.weak_bg_fill = t.bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.noninteractive.rounding = r;

    v.widgets.inactive.bg_fill = t.control;
    v.widgets.inactive.weak_bg_fill = t.control;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, t.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.inactive.rounding = r;
    v.widgets.inactive.expansion = 0.0;

    v.widgets.hovered.bg_fill = t.hover;
    v.widgets.hovered.weak_bg_fill = t.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, t.text);
    v.widgets.hovered.rounding = r;
    v.widgets.hovered.expansion = 0.0;

    v.widgets.active.bg_fill = t.accent_soft;
    v.widgets.active.weak_bg_fill = t.accent_soft;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(1.5_f32, if dark { Color32::WHITE } else { t.text });
    v.widgets.active.rounding = r;
    v.widgets.active.expansion = 0.0;

    v.widgets.open.bg_fill = v.widgets.inactive.bg_fill;
    v.widgets.open.weak_bg_fill = v.widgets.inactive.weak_bg_fill;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.open.rounding = r;

    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(6.0);
    style.spacing.indent = 16.0;
    style.spacing.interact_size.y = 28.0;
    style.spacing.scroll.bar_width = 9.0;
    style.spacing.scroll.floating = false;
    style.animation_time = 0.12;
    ctx.set_style(style);
}

// ============================ 现代基础组件 ============================

/// 现代圆角卡片容器（带内边距与 1px 描边，自适应深浅主题）。
pub fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    Theme::from_ctx(ui.ctx()).card().show(ui, add_contents)
}

/// 自定义边框色的现代圆角卡片容器（用于高亮运行中、加载中或错误提示卡片）。
pub fn card_bordered<R>(
    ui: &mut egui::Ui,
    border_color: Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    Theme::from_ctx(ui.ctx())
        .card()
        .stroke(Stroke::new(1.0_f32, border_color))
        .show(ui, add_contents)
}

/// 日志终端容器样式（深/浅主题自适应终端口径底色 + 1px 边框 + 10px 圆角）。
pub fn terminal_frame(t: Theme) -> egui::Frame {
    egui::Frame::none()
        .fill(t.terminal)
        .stroke(Stroke::new(1.0_f32, t.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
}

/// 运行状态语义枚举（用于发光胶囊 Badge）。
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum StatusKind {
    Running,
    Loading,
    Stopped,
    Warning,
    Error,
}

impl StatusKind {
    fn color(self, dark: bool) -> Color32 {
        match self {
            StatusKind::Running => if dark { OK } else { Color32::from_rgb(21, 128, 61) },
            StatusKind::Loading | StatusKind::Warning => {
                if dark { WARN } else { Color32::from_rgb(180, 83, 9) }
            }
            StatusKind::Stopped => {
                if dark { Color32::from_rgb(148, 163, 184) } else { Color32::from_rgb(100, 116, 139) }
            }
            StatusKind::Error => if dark { ERR } else { Color32::from_rgb(185, 28, 28) },
        }
    }
}

/// 带发光指示灯的状态胶囊 Badge（支持 hover 提示与点击响应）。
pub fn status_badge(ui: &mut egui::Ui, kind: StatusKind, text: &str) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let base = kind.color(t.dark);
    let bg = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), if t.dark { 34 } else { 26 });
    let border = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), if t.dark { 88 } else { 78 });

    let font = egui::FontId::proportional(11.5);
    let full_galley = layout_no_wrap_cached(ui.painter(), text, &font, base);
    let avail = ui.available_width().max(64.0);
    let max_text_w = (avail - 34.0).max(24.0);
    let shown = truncate_to_width(ui.painter(), text, &full_galley, &font, base, max_text_w);
    let galley = if shown == text {
        full_galley
    } else {
        layout_no_wrap_cached(ui.painter(), &shown, &font, base)
    };
    let height = (galley.size().y + 8.0).max(24.0);
    let rounding = Rounding::same(height * 0.5);
    let size = Vec2::new((24.0 + galley.size().x + 10.0).min(avail), height);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter();
    let fill = if resp.hovered() {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), if t.dark { 52 } else { 40 })
    } else {
        bg
    };
    painter.rect_filled(rect, rounding, fill);
    painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, border));

    let dot_center = egui::pos2(rect.left() + 13.0, rect.center().y);
    if matches!(kind, StatusKind::Running | StatusKind::Loading) {
        let glow = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 68);
        painter.circle_filled(dot_center, 5.5, glow);
    }
    painter.circle_filled(dot_center, 3.0, base);

    let text_pos = egui::pos2(rect.left() + 23.0, rect.center().y - galley.size().y * 0.5);
    painter.with_clip_rect(rect.shrink2(Vec2::new(4.0, 1.0))).galley(text_pos, galley, base);

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if shown != text {
        resp.on_hover_text(text)
    } else {
        resp
    }
}

/// 专用于 Phosphor 图标的独立字体族，避免被正文/等宽字体 PUA 码位抢占（例如 Inter 的 `0xE150`/`0xE272`）。
pub fn icon_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(Arc::from("phosphor")))
}

/// 以独立 Phosphor 字体族绘制单个图标。
pub fn icon_label(ui: &mut egui::Ui, icon: &str, size: f32, color: Color32) -> egui::Response {
    ui.label(
        egui::RichText::new(icon)
            .font(icon_font(size))
            .color(color),
    )
}

fn icon_text_job(icon: &str, icon_size: f32, label: &str, label_size: f32, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        icon,
        0.0,
        egui::TextFormat {
            font_id: icon_font(icon_size),
            color,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    if !label.is_empty() {
        job.append(
            &format!("  {}", label),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(label_size),
                color,
                valign: egui::Align::Center,
                ..Default::default()
            },
        );
    }
    job
}

/// 组合 Phosphor 图标与比例正文的富文本 `LayoutJob`（用于折叠标题、顶部徽标等，避免 PUA 碰撞）。
pub fn icon_rich_job(
    icon: &str,
    icon_size: f32,
    text: &str,
    text_size: f32,
    color: Color32,
) -> egui::text::LayoutJob {
    icon_text_job(icon, icon_size, text, text_size, color)
}

fn dim_if_disabled_flag(enabled: bool, color: Color32) -> Color32 {
    if enabled {
        color
    } else {
        // egui::add_enabled(false, ...) 自身还会乘以 disabled_alpha，避免双重压暗导致浅色模式几乎看不见
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (color.a() as f32 * 0.80) as u8)
    }
}

#[allow(dead_code)]
fn dim_if_disabled(ui: &egui::Ui, color: Color32) -> Color32 {
    dim_if_disabled_flag(ui.is_enabled(), color)
}

fn soft_accent_palette(dark: bool) -> (Color32, Color32, Color32) {
    if dark {
        (
            Color32::from_rgb(165, 180, 252),
            Color32::from_rgba_unmultiplied(99, 102, 241, 34),
            Color32::from_rgba_unmultiplied(129, 140, 248, 88),
        )
    } else {
        (
            Color32::from_rgb(67, 56, 202),
            Color32::from_rgb(238, 242, 255),
            Color32::from_rgb(199, 210, 254),
        )
    }
}

/// 单控件版带 Phosphor 图标按钮（在 `horizontal_wrapped` 中按整颗按钮自动换行，不触发内部文本竖排塌缩）。
pub fn icon_button_sized_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: &str,
    label: &str,
    primary: bool,
    min_size: Vec2,
) -> egui::Response {
    let eff_enabled = enabled && ui.is_enabled();
    let t = Theme::from_ctx(ui.ctx());
    let fg = dim_if_disabled_flag(eff_enabled, if primary { Color32::WHITE } else { t.text });
    let job = icon_text_job(icon, 14.5, label, 13.0, fg);
    let mut btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .rounding(Rounding::same(8.0))
        .min_size(min_size);
    if primary {
        let fill = dim_if_disabled_flag(eff_enabled, ACCENT);
        let stroke_c = dim_if_disabled_flag(eff_enabled, Color32::from_rgb(129, 140, 248));
        btn = btn.fill(fill).stroke(Stroke::new(1.0_f32, stroke_c));
    }
    let resp = ui.add_enabled(enabled, btn);
    if eff_enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 带 Phosphor 图标与自定义最小尺寸的现代按钮（`primary = true` 使用强调色实心填充）。
pub fn icon_button_sized(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    primary: bool,
    min_size: Vec2,
) -> egui::Response {
    icon_button_sized_enabled(ui, ui.is_enabled(), icon, label, primary, min_size)
}

/// 带 Phosphor 图标的现代按钮（`primary = true` 使用强调色实心填充）。
#[allow(dead_code)]
pub fn icon_button(ui: &mut egui::Ui, icon: &str, label: &str, primary: bool) -> egui::Response {
    icon_button_sized(ui, icon, label, primary, Vec2::ZERO)
}

/// 单控件版柔和强调色次级按钮（在 `horizontal_wrapped` 中按整颗按钮换行）。
#[allow(dead_code)]
pub fn soft_accent_button_sized_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: &str,
    label: &str,
    min_size: Vec2,
) -> egui::Response {
    let eff_enabled = enabled && ui.is_enabled();
    let t = Theme::from_ctx(ui.ctx());
    let (fg, bg, stroke_c) = soft_accent_palette(t.dark);
    let job = icon_text_job(icon, 14.0, label, 12.5, dim_if_disabled_flag(eff_enabled, fg));
    let btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(dim_if_disabled_flag(eff_enabled, bg))
        .stroke(Stroke::new(1.0_f32, dim_if_disabled_flag(eff_enabled, stroke_c)))
        .rounding(Rounding::same(8.0))
        .min_size(min_size);
    let resp = ui.add_enabled(enabled, btn);
    if eff_enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 柔和强调色次级按钮（用于「自动调优」「快捷对话」「测速」等重要次级操作，与主 CTA 拉开层次）。
#[allow(dead_code)]
pub fn soft_accent_button_sized(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    min_size: Vec2,
) -> egui::Response {
    soft_accent_button_sized_enabled(ui, ui.is_enabled(), icon, label, min_size)
}

/// 单控件版紧凑柔和强调色按钮（在 `horizontal_wrapped` 中按整颗按钮换行）。
#[allow(dead_code)]
pub fn small_soft_accent_button_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: &str,
    label: &str,
) -> egui::Response {
    let eff_enabled = enabled && ui.is_enabled();
    let t = Theme::from_ctx(ui.ctx());
    let (fg, bg, stroke_c) = soft_accent_palette(t.dark);
    let job = icon_text_job(icon, 13.0, label, 12.0, dim_if_disabled_flag(eff_enabled, fg));
    let btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(dim_if_disabled_flag(eff_enabled, bg))
        .stroke(Stroke::new(1.0_f32, dim_if_disabled_flag(eff_enabled, stroke_c)))
        .rounding(Rounding::same(7.0));
    let resp = ui.add_enabled(enabled, btn);
    if eff_enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 紧凑版柔和强调色按钮（用于卡片、工具栏次级重点操作）。
#[allow(dead_code)]
pub fn small_soft_accent_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    small_soft_accent_button_enabled(ui, ui.is_enabled(), icon, label)
}

/// 单控件版紧凑 Phosphor 图标按钮（在 `horizontal_wrapped` 中按整颗按钮换行）。
pub fn small_icon_button_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: &str,
    label: &str,
    primary: bool,
) -> egui::Response {
    let eff_enabled = enabled && ui.is_enabled();
    let t = Theme::from_ctx(ui.ctx());
    let fg = dim_if_disabled_flag(eff_enabled, if primary { Color32::WHITE } else { t.text });
    let job = icon_text_job(icon, 13.0, label, 12.0, fg);
    let mut btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .rounding(Rounding::same(7.0));
    if primary {
        btn = btn
            .fill(dim_if_disabled_flag(eff_enabled, ACCENT))
            .stroke(Stroke::new(
                1.0_f32,
                dim_if_disabled_flag(eff_enabled, Color32::from_rgb(129, 140, 248)),
            ));
    }
    let resp = ui.add_enabled(enabled, btn);
    if eff_enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 紧凑版 Phosphor 图标按钮（用于工具栏、侧栏、卡片与日志操作栏）。
pub fn small_icon_button(ui: &mut egui::Ui, icon: &str, label: &str, primary: bool) -> egui::Response {
    small_icon_button_enabled(ui, ui.is_enabled(), icon, label, primary)
}

/// 轻量化无边框幽灵按钮（用于「复制」「刷新」「打开目录」等低频辅助操作，减少工具栏视觉噪音）。
#[allow(dead_code)]
pub fn ghost_icon_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let fg = dim_if_disabled(ui, t.text_weak);
    let job = icon_text_job(icon, 13.0, label, 12.0, fg);
    let btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(7.0));
    let resp = ui.add(btn);
    if ui.is_enabled() && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 工具栏/按钮组之间的柔和竖向分隔线（视觉区分主操作 / 辅助操作 / 危险操作）。
#[allow(dead_code)]
pub fn btn_divider(ui: &mut egui::Ui) {
    let t = Theme::from_ctx(ui.ctx());
    let h = ui.spacing().interact_size.y.clamp(20.0, 28.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(6.0, h), egui::Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [egui::pos2(x, rect.top() + 4.0), egui::pos2(x, rect.bottom() - 4.0)],
        Stroke::new(1.0_f32, t.border),
    );
}

fn danger_palette(dark: bool) -> (Color32, Color32, Color32) {
    if dark {
        (
            Color32::from_rgb(252, 129, 129),
            Color32::from_rgba_unmultiplied(239, 68, 68, 32),
            Color32::from_rgba_unmultiplied(239, 68, 68, 90),
        )
    } else {
        (
            Color32::from_rgb(185, 28, 28),
            Color32::from_rgb(254, 226, 226),
            Color32::from_rgb(252, 165, 165),
        )
    }
}

/// 带自定义最小尺寸的语义化危险操作按钮（如「停止」「一键停止」）。
pub fn danger_button_sized(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    min_size: Vec2,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let (fg, bg, stroke_c) = danger_palette(t.dark);
    let job = icon_text_job(icon, 14.5, label, 13.0, dim_if_disabled(ui, fg));
    let btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(dim_if_disabled(ui, bg))
        .stroke(Stroke::new(1.0_f32, dim_if_disabled(ui, stroke_c)))
        .rounding(Rounding::same(8.0))
        .min_size(min_size);
    let resp = ui.add(btn);
    if ui.is_enabled() && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 语义化危险操作按钮（如「一键停止」「删除」）。
pub fn danger_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    danger_button_sized(ui, icon, label, Vec2::new(124.0, 30.0))
}

/// 单控件版紧凑危险操作按钮（在 `horizontal_wrapped` 中按整颗按钮换行）。
pub fn small_danger_button_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: &str,
    label: &str,
) -> egui::Response {
    let eff_enabled = enabled && ui.is_enabled();
    let t = Theme::from_ctx(ui.ctx());
    let (fg, bg, stroke_c) = danger_palette(t.dark);
    let job = icon_text_job(icon, 13.0, label, 12.0, dim_if_disabled_flag(eff_enabled, fg));
    let btn = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(dim_if_disabled_flag(eff_enabled, bg))
        .stroke(Stroke::new(1.0_f32, dim_if_disabled_flag(eff_enabled, stroke_c)))
        .rounding(Rounding::same(7.0));
    let resp = ui.add_enabled(enabled, btn);
    if eff_enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 紧凑版语义化危险操作按钮（不强制最小宽度，适合卡片与侧栏）。
pub fn small_danger_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    small_danger_button_enabled(ui, ui.is_enabled(), icon, label)
}

/// 最左侧导航轨竖排图标按钮（上方图标 + 下方短标签）。
pub fn nav_rail_item(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let icon_f = icon_font(19.0);
    let lbl_font = egui::FontId::proportional(11.0);
    let item_w = ui.available_width().clamp(52.0, 60.0);
    let probe_icon_h = layout_no_wrap_cached(ui.painter(), icon, &icon_f, t.text).size().y;
    let probe_lbl_h = layout_no_wrap_cached(ui.painter(), label, &lbl_font, t.text).size().y;
    let item_h = (probe_icon_h + 4.0 + probe_lbl_h + 14.0).max(52.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(item_w, item_h), sense);

    let (fill, stroke_color, fg) = if !enabled {
        let muted = Color32::from_rgba_unmultiplied(
            t.text_weak.r(),
            t.text_weak.g(),
            t.text_weak.b(),
            if t.dark { 130 } else { 155 },
        );
        (Color32::TRANSPARENT, Color32::TRANSPARENT, muted)
    } else if selected {
        let sel_bg = if t.dark {
            Color32::from_rgba_unmultiplied(99, 102, 241, 46)
        } else {
            t.accent_soft
        };
        let sel_stroke = Color32::from_rgba_unmultiplied(99, 102, 241, if t.dark { 110 } else { 90 });
        let sel_fg = if t.dark {
            Color32::from_rgb(165, 180, 252)
        } else {
            ACCENT
        };
        (sel_bg, sel_stroke, sel_fg)
    } else if resp.hovered() {
        (t.hover, t.border, t.text)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, t.text_weak)
    };

    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, Rounding::same(10.0), fill);
    }
    if stroke_color != Color32::TRANSPARENT {
        painter.rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, stroke_color));
    }
    if selected && enabled {
        let bar = egui::Rect::from_min_size(
            rect.left_top() + Vec2::new(1.0, 12.0),
            Vec2::new(3.0, (rect.height() - 24.0).max(12.0)),
        );
        painter.rect_filled(bar, Rounding::same(1.5), ACCENT);
    }

    let icon_galley = layout_no_wrap_cached(painter, icon, &icon_f, fg);
    let lbl_full = layout_no_wrap_cached(painter, label, &lbl_font, fg);
    let max_lbl_w = (rect.width() - 6.0).max(24.0);
    let lbl_shown = truncate_to_width(painter, label, &lbl_full, &lbl_font, fg, max_lbl_w);
    let lbl_galley = if lbl_shown == label {
        lbl_full
    } else {
        layout_no_wrap_cached(painter, &lbl_shown, &lbl_font, fg)
    };
    let gap = 3.0;
    let total_h = icon_galley.size().y + gap + lbl_galley.size().y;
    let top_y = rect.center().y - total_h * 0.5;
    let icon_pos = egui::pos2(rect.center().x - icon_galley.size().x * 0.5, top_y);
    let lbl_pos = egui::pos2(
        rect.center().x - lbl_galley.size().x * 0.5,
        top_y + icon_galley.size().y + gap,
    );
    let clipped = painter.with_clip_rect(rect.shrink(1.0));
    clipped.galley(icon_pos, icon_galley, fg);
    clipped.galley(lbl_pos, lbl_galley, fg);

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if lbl_shown != label {
        resp.on_hover_text(label)
    } else {
        resp
    }
}

/// 二级菜单项（左图标 + 主标题 + 副标题，用于设置弹出菜单及设置页左侧导航卡片）。
pub fn submenu_item(
    ui: &mut egui::Ui,
    icon: &str,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let title_font = egui::FontId::proportional(13.5);
    let sub_font = egui::FontId::proportional(11.5);
    let title_h = layout_no_wrap_cached(ui.painter(), title, &title_font, t.text).size().y;
    let sub_h = layout_no_wrap_cached(ui.painter(), subtitle, &sub_font, t.text_muted).size().y;
    let line_gap = 2.0;
    let height = (title_h + line_gap + sub_h + 18.0).max(54.0);
    let width = ui.available_width().max(180.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());

    let (fill, stroke_c, icon_c, title_c) = if selected {
        let sel_bg = if t.dark {
            Color32::from_rgba_unmultiplied(99, 102, 241, 44)
        } else {
            t.accent_soft
        };
        let sel_stroke = Color32::from_rgba_unmultiplied(99, 102, 241, if t.dark { 105 } else { 85 });
        let sel_fg = if t.dark {
            Color32::from_rgb(165, 180, 252)
        } else {
            ACCENT
        };
        (sel_bg, sel_stroke, sel_fg, if t.dark { Color32::WHITE } else { ACCENT })
    } else if resp.hovered() {
        (t.hover, t.border, t.text, t.text)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, t.text_weak, t.text)
    };

    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, Rounding::same(10.0), fill);
    }
    if stroke_c != Color32::TRANSPARENT {
        painter.rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, stroke_c));
    }

    let icon_f = icon_font(18.0);
    let icon_g = layout_no_wrap_cached(painter, icon, &icon_f, icon_c);
    let icon_pos = egui::pos2(
        rect.left() + 14.0,
        rect.center().y - icon_g.size().y * 0.5,
    );
    painter.galley(icon_pos, icon_g, icon_c);

    let text_x = rect.left() + 42.0;
    let max_text_w = (rect.right() - 12.0 - text_x).max(40.0);
    let block_top = rect.center().y - (title_h + line_gap + sub_h) * 0.5;

    let title_full = layout_no_wrap_cached(painter, title, &title_font, title_c);
    let title_shown = truncate_to_width(painter, title, &title_full, &title_font, title_c, max_text_w);
    let clipped = painter.with_clip_rect(rect.shrink2(Vec2::new(6.0, 2.0)));
    text_cached(
        &clipped,
        egui::pos2(text_x, block_top),
        egui::Align2::LEFT_TOP,
        &title_shown,
        &title_font,
        title_c,
    );

    let sub_c = if selected && t.dark { t.text_weak } else { t.text_muted };
    let sub_full = layout_no_wrap_cached(painter, subtitle, &sub_font, sub_c);
    let sub_shown = truncate_to_width(painter, subtitle, &sub_full, &sub_font, sub_c, max_text_w);
    text_cached(
        &clipped,
        egui::pos2(text_x, block_top + title_h + line_gap),
        egui::Align2::LEFT_TOP,
        &sub_shown,
        &sub_font,
        sub_c,
    );

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if title_shown != title || sub_shown != subtitle {
        resp.on_hover_text(format!("{}\n{}", title, subtitle))
    } else {
        resp
    }
}

// ============================ galley 缓存 ============================
//
// egui 0.29 内部其实有 galley 缓存（epaint `Fonts` 里的 `GalleyCache`），但它每帧末
// `flush_cache` 只保留「本帧用过的」条目——隔帧复用是零。列表 30 行时每帧照样全量
// 重新排版约上百次（行高、行宽、省略号全靠它），所以在这里加一层跨帧缓存。

/// 缓存上限：条目超过这个数先清掉上一帧遗留的，还超就整表清空（兜底防膨胀）。
const GALLEY_CACHE_MAX: usize = 2048;

struct CachedGalley {
    galley: Arc<egui::Galley>,
    /// 最近一次命中所在的帧代号；每帧末把不等于当前代号的条目清掉。
    generation: u32,
}

#[derive(Default)]
struct GalleyCache {
    map: HashMap<u64, CachedGalley>,
    generation: u32,
    /// egui 的 end_pass 清扫回调只注册一次。
    hook_installed: bool,
}

thread_local! {
    /// egui UI 绘制单线程：thread_local + RefCell，命中路径零锁、零原子操作。
    static GALLEY_CACHE: RefCell<GalleyCache> = RefCell::new(GalleyCache::default());
}

/// 帧末清扫：只留下本帧命中过的 galley（与 epaint 自家缓存同一套策略），
/// 换主题 / 换窗口尺寸产生的旧键不会拖到下一帧。
fn ensure_end_pass_sweep(cache: &mut GalleyCache, ctx: &egui::Context) {
    if cache.hook_installed {
        return;
    }
    cache.hook_installed = true;
    ctx.on_end_pass("theme::galley_cache", Arc::new(|_ctx: &egui::Context| {
        GALLEY_CACHE.with(|c| {
            let mut cache = c.borrow_mut();
            let gen = cache.generation;
            cache.map.retain(|_, entry| entry.generation == gen);
            cache.generation = gen.wrapping_add(1);
        });
    }));
}

/// 缓存键：覆盖全部影响输出的输入——文本内容、FontId（自带 Hash：字号 OrderedFloat
/// + 字体族）、颜色、换行宽度与 DPI 缩放（f32 按位哈希，INFINITY 也稳定）。
fn galley_key(
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
    wrap_width: f32,
    pixels_per_point: f32,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    font.hash(&mut h);
    color.hash(&mut h);
    wrap_width.to_bits().hash(&mut h);
    pixels_per_point.to_bits().hash(&mut h);
    h.finish()
}

/// 按输入缓存排版结果：命中直接复用 `Arc<Galley>`，未命中才真正排版。
/// 注意：真正的 egui 排版永远在 RefCell 借用块之外执行，帧末清扫回调不会撞借用。
fn cached_galley(
    painter: &egui::Painter,
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
    wrap_width: f32,
) -> Arc<egui::Galley> {
    let key = galley_key(text, font, color, wrap_width, painter.ctx().pixels_per_point());
    // 命中路径：一次 with + get_mut + Arc clone，无锁。
    if let Some(hit) = GALLEY_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        let generation = cache.generation;
        cache
            .map
            .get_mut(&key)
            .map(|entry| {
                entry.generation = generation;
                entry.galley.clone()
            })
    }) {
        return hit;
    }
    let galley = painter.layout(text.to_owned(), font.clone(), color, wrap_width);
    GALLEY_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        ensure_end_pass_sweep(&mut cache, painter.ctx());
        if cache.map.len() >= GALLEY_CACHE_MAX {
            // 先清上一帧遗留的；单帧就塞爆（极端情况）再整表清空重来。
            let gen = cache.generation;
            cache.map.retain(|_, entry| entry.generation == gen);
            if cache.map.len() >= GALLEY_CACHE_MAX {
                cache.map.clear();
            }
        }
        let generation = cache.generation;
        cache.map.insert(
            key,
            CachedGalley {
                galley: galley.clone(),
                generation,
            },
        );
    });
    galley
}

/// `Painter::layout_no_wrap` 的缓存版：同输入复用上次排版结果。
fn layout_no_wrap_cached(
    painter: &egui::Painter,
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
) -> Arc<egui::Galley> {
    cached_galley(painter, text, font, color, f32::INFINITY)
}

/// `Painter::text` 的缓存版：排版走缓存，锚定逻辑与 egui 原版一致
/// （见 egui 0.29 `Painter::text`：`anchor.anchor_size` 后从 `rect.min` 画）。
fn text_cached(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
) -> egui::Rect {
    let galley = layout_no_wrap_cached(painter, text, font, color);
    let rect = anchor.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// 把 `name` 按真实字形宽度截到 `max_w` 以内，超出补省略号。
/// `full` 是 name 的完整 galley：直接扫它的 glyph 前沿位置找切割点，
/// 不再按「平均字符宽」估算——旧算法假设每字符等宽，中英混排（宽窄字符）会估偏。
/// glyph 与字符一一对应（epaint `Row::glyphs`：one for each `char`），
/// 一次线扫即可，不需要循环重排版。
fn truncate_to_width(
    painter: &egui::Painter,
    name: &str,
    full: &egui::Galley,
    font: &egui::FontId,
    color: egui::Color32,
    max_w: f32,
) -> String {
    let Some(row) = full.rows.first() else {
        return name.to_string();
    };
    if row.glyphs.is_empty() {
        return name.to_string();
    }
    let glyphs = &row.glyphs;
    let origin_x = glyphs[0].pos.x;
    let text_w = glyphs[glyphs.len() - 1].max_x() - origin_x;
    if text_w <= max_w {
        return name.to_string();
    }
    // 省略号本身也按真实排版量宽；目标宽度扣掉它。
    let ell_w = layout_no_wrap_cached(painter, "…", font, color).size().x;
    let target = (max_w - ell_w).max(0.0);
    let mut keep = 0usize;
    for (i, g) in glyphs.iter().enumerate() {
        if g.max_x() - origin_x <= target {
            keep = i + 1;
        } else {
            break;
        }
    }
    let mut out: String = name.chars().take(keep).collect();
    out.push('…');
    out
}

/// 胶囊标签（过滤按钮用）：选中 = 实心强调色 + 白字
pub fn pill(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let font = egui::FontId::proportional(12.5);
    let color = if selected { Color32::WHITE } else { t.text };
    let galley = layout_no_wrap_cached(ui.painter(), text, &font, color);
    let height = (galley.size().y + 10.0).max(28.0);
    let rounding = Rounding::same(height * 0.5);
    let size = Vec2::new(galley.size().x + 22.0, height);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if selected {
        ACCENT
    } else if resp.hovered() {
        t.accent_soft
    } else {
        t.surface
    };
    let painter = ui.painter();
    painter.rect_filled(rect, rounding, fill);
    if !selected {
        painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, t.border));
    }
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, color);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 列表行：圆点 + 编号 + 名字 + 右侧端口，选中时左侧有强调竖条
pub fn list_row(
    ui: &mut egui::Ui,
    num: &str,
    name: &str,
    port: &str,
    dot: Color32,
    selected: bool,
    running: bool,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let name_font = egui::FontId::proportional(13.0);
    let row_h = (layout_no_wrap_cached(ui.painter(), "Ag", &name_font, t.text).size().y + 14.0).max(34.0);
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), egui::Sense::click());

    let fill = if selected {
        t.accent_soft
    } else if running {
        // 已启动的整行淡淡的绿底，扫一眼就能看出哪几行在跑
        Color32::from_rgba_unmultiplied(70, 200, 120, 22)
    } else if resp.hovered() {
        if t.dark {
            Color32::from_rgb(44, 48, 58)
        } else {
            Color32::from_rgb(243, 245, 250)
        }
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, Rounding::same(8.0), fill);
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            rect.left_top() + Vec2::new(0.0, 8.0),
            Vec2::new(3.0, (rect.height() - 16.0).max(10.0)),
        );
        painter.rect_filled(bar, Rounding::same(2.0), ACCENT);
    }

    painter.circle_filled(rect.left_center() + Vec2::new(15.0, 0.0), 4.0, dot);

    // 已启动：深色主题用亮绿、浅色主题用深绿保证白底对比度
    let run_green = if t.dark {
        Color32::from_rgb(74, 214, 132)
    } else {
        Color32::from_rgb(20, 138, 72)
    };
    let name_color = if selected {
        readable_accent(ACCENT, t.dark)
    } else if running {
        run_green
    } else {
        t.text
    };
    let weak_color = if running && !selected { run_green } else { t.text_weak };
    let mut x = rect.left() + 28.0;

    if !num.is_empty() {
        let num_font = egui::FontId::monospace(11.0);
        let num_g = layout_no_wrap_cached(painter, num, &num_font, weak_color);
        let num_w = num_g.size().x;
        let anchored = egui::Align2::LEFT_CENTER.anchor_size(egui::pos2(x, rect.center().y), num_g.size());
        painter.galley(anchored.min, num_g, weak_color);
        x += num_w.max(20.0) + 6.0;
    }

    // 名字按可用宽度截断，给右侧端口留位置（端口使用等宽字体对齐并缓存复用）
    let port_font = egui::FontId::monospace(11.5);
    let port_galley = if port.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, port, &port_font, weak_color))
    };
    let port_w = port_galley.as_ref().map_or(0.0, |g| g.size().x);
    let name_max = (rect.right() - 12.0 - port_w - 10.0 - x).max(20.0);
    let name_galley = layout_no_wrap_cached(painter, name, &name_font, name_color);
    let shown = truncate_to_width(painter, name, &name_galley, &name_font, name_color, name_max);
    let clipped = painter.with_clip_rect(rect.shrink2(Vec2::new(4.0, 1.0)));
    text_cached(
        &clipped,
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &shown,
        &name_font,
        name_color,
    );

    if let Some(g) = &port_galley {
        let anchored = egui::Align2::RIGHT_CENTER.anchor_size(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            g.size(),
        );
        painter.galley(anchored.min, g.clone(), weak_color);
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 侧边栏模型库条目行：圆点 + 可选星标 + 名字 + 右侧微标（如 `VL` / `Q4_K_M`）+ 端口。
#[allow(clippy::too_many_arguments)]
pub fn model_list_row(
    ui: &mut egui::Ui,
    name: &str,
    badge: &str,
    badge_color: Color32,
    port: &str,
    dot: Color32,
    selected: bool,
    running: bool,
    pinned: bool,
    missing: bool,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let name_font = egui::FontId::proportional(13.0);
    let row_h = (layout_no_wrap_cached(ui.painter(), "Ag", &name_font, t.text).size().y + 14.0).max(34.0);
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), egui::Sense::click());

    let fill = if selected {
        t.accent_soft
    } else if running {
        Color32::from_rgba_unmultiplied(70, 200, 120, 22)
    } else if resp.hovered() {
        if t.dark {
            Color32::from_rgb(44, 48, 58)
        } else {
            Color32::from_rgb(243, 245, 250)
        }
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, Rounding::same(8.0), fill);
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            rect.left_top() + Vec2::new(0.0, 8.0),
            Vec2::new(3.0, (rect.height() - 16.0).max(10.0)),
        );
        painter.rect_filled(bar, Rounding::same(2.0), ACCENT);
    }

    painter.circle_filled(rect.left_center() + Vec2::new(15.0, 0.0), 4.0, dot);

    let run_green = if t.dark {
        Color32::from_rgb(74, 214, 132)
    } else {
        Color32::from_rgb(20, 138, 72)
    };
    let name_color = if missing {
        readable_accent(ERR, t.dark)
    } else if selected {
        readable_accent(ACCENT, t.dark)
    } else if running {
        run_green
    } else {
        t.text
    };
    let weak_color = if running && !selected { run_green } else { t.text_weak };
    let mut x = rect.left() + 26.0;

    if pinned {
        let star_font = icon_font(12.0);
        text_cached(
            painter,
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            egui_phosphor::regular::STAR,
            &star_font,
            readable_accent(WARN, t.dark),
        );
        x += 15.0;
    }

    let port_font = egui::FontId::monospace(11.5);
    let port_galley = if port.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, port, &port_font, weak_color))
    };
    let port_w = port_galley.as_ref().map_or(0.0, |g| g.size().x);

    let eff_badge_color = readable_accent(badge_color, t.dark);
    let badge_font = egui::FontId::proportional(10.0);
    let badge_galley = if badge.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, badge, &badge_font, eff_badge_color))
    };
    let badge_box_w = badge_galley.as_ref().map_or(0.0, |g| g.size().x + 10.0);
    let avail_with_badge = rect.right() - 10.0 - port_w - (if badge_box_w > 0.0 { badge_box_w + 6.0 } else { 0.0 }) - 8.0 - x;
    let show_badge = badge_galley.is_some() && avail_with_badge >= 44.0;
    let right_reserved = port_w + if show_badge { badge_box_w + 6.0 } else { 0.0 };

    let name_max = (rect.right() - 10.0 - right_reserved - 8.0 - x).max(20.0);
    let name_galley = layout_no_wrap_cached(painter, name, &name_font, name_color);
    let shown = truncate_to_width(painter, name, &name_galley, &name_font, name_color, name_max);
    let clipped = painter.with_clip_rect(rect.shrink2(Vec2::new(4.0, 1.0)));
    text_cached(
        &clipped,
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &shown,
        &name_font,
        name_color,
    );

    if let Some(g) = &port_galley {
        let anchored = egui::Align2::RIGHT_CENTER.anchor_size(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            g.size(),
        );
        painter.galley(anchored.min, g.clone(), weak_color);
    }

    if show_badge {
        if let Some(bg) = &badge_galley {
            let badge_h = (bg.size().y + 4.0).max(17.0);
            let badge_right = rect.right() - 10.0 - port_w - 6.0;
            let badge_rect = egui::Rect::from_min_size(
                egui::pos2(badge_right - badge_box_w, rect.center().y - badge_h * 0.5),
                Vec2::new(badge_box_w, badge_h),
            );
            let pill_bg = if t.dark {
                Color32::from_rgb(42, 46, 56)
            } else {
                Color32::from_rgb(238, 241, 247)
            };
            painter.rect_filled(badge_rect, Rounding::same(6.0), pill_bg);
            let pos = egui::pos2(
                badge_rect.center().x - bg.size().x * 0.5,
                badge_rect.center().y - bg.size().y * 0.5,
            );
            painter.galley(pos, bg.clone(), eff_badge_color);
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 小圆角标签（文本标签用）
pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    chip_with_font(ui, text, color, egui::FontId::proportional(12.0))
}

/// 等宽数字小圆角标签（顶部实时显存/温度/GPU 与端口用，避免数字跳动）
pub fn chip_mono(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    chip_with_font(ui, text, color, egui::FontId::monospace(11.5))
}

/// 浅色主题下把过亮的语义色（如亮绿/浅蓝/浅紫/亮琥珀）适度压深，保证浅底可读性。
pub(crate) fn readable_accent(color: Color32, dark: bool) -> Color32 {
    if dark {
        return color;
    }
    let lum = 0.299 * color.r() as f32 + 0.587 * color.g() as f32 + 0.114 * color.b() as f32;
    if lum > 130.0 {
        Color32::from_rgba_unmultiplied(
            (color.r() as f32 * 0.62) as u8,
            (color.g() as f32 * 0.62) as u8,
            (color.b() as f32 * 0.62) as u8,
            color.a(),
        )
    } else {
        color
    }
}

fn chip_with_font(
    ui: &mut egui::Ui,
    text: &str,
    color: Color32,
    font: egui::FontId,
) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let fg = readable_accent(color, t.dark);
    let galley = layout_no_wrap_cached(ui.painter(), text, &font, fg);
    let height = (galley.size().y + 8.0).max(24.0);
    let rounding = Rounding::same(height * 0.5);
    let size = Vec2::new(galley.size().x + 18.0, height);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    let bg = if t.dark {
        Color32::from_rgb(36, 41, 52)
    } else {
        Color32::from_rgb(243, 245, 250)
    };
    painter.rect_filled(rect, rounding, bg);
    painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, t.border));
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, fg);
    resp
}

/// 分区小标题（带左侧细强调色指示条，提升卡片与表单分区层次）
pub fn section(ui: &mut egui::Ui, text: &str) {
    let t = Theme::from_ctx(ui.ctx());
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 12.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_rect, Rounding::same(1.5), ACCENT);
        ui.label(
            egui::RichText::new(text)
                .size(11.5)
                .color(t.text_weak)
                .strong(),
        );
    });
    ui.add_space(3.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_readable_accent_and_tint_bounds() {
        // 深色主题保持原色
        assert_eq!(readable_accent(WARN, true), WARN);
        assert_eq!(readable_accent(OK, true), OK);
        // 浅色主题下过亮的语义色应被压深
        let light_warn = readable_accent(WARN, false);
        assert!(light_warn.r() < WARN.r() && light_warn.g() < WARN.g());
        let light_ok = readable_accent(OK, false);
        assert!(light_ok.g() < OK.g());
        // 已经足够深的颜色在浅色主题下保持不变
        let dark_indigo = Color32::from_rgb(55, 48, 163);
        assert_eq!(readable_accent(dark_indigo, false), dark_indigo);
        // tint 边界裁剪
        assert_eq!(tint(ACCENT, -0.5).a(), 0);
        assert_eq!(tint(ACCENT, 2.0).a(), 255);
        assert_eq!(tint(ACCENT, 0.5).a(), 128);
    }
}

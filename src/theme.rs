//! 界面主题：现代扁平风格的配色、圆角、间距，集中在这里改。

use egui::{Color32, Rounding, Stroke, Vec2};

/// 强调色（靛蓝），选中项、链接、主按钮都用它
pub const ACCENT: Color32 = Color32::from_rgb(99, 102, 241);
/// 运行中
pub const OK: Color32 = Color32::from_rgb(34, 197, 94);
pub const ERR: Color32 = Color32::from_rgb(239, 68, 68);
/// 加载中
pub const WARN: Color32 = Color32::from_rgb(245, 158, 11);
/// 未运行
#[allow(dead_code)]
pub const IDLE: Color32 = Color32::from_rgb(156, 163, 175);

/// 浅色 / 深色配色
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub accent_soft: Color32,
}

impl Theme {
    pub fn from_ctx(ctx: &egui::Context) -> Self {
        let dark = ctx.style().visuals.dark_mode;
        if dark {
            Self {
                dark,
                bg: Color32::from_rgb(24, 26, 31),
                surface: Color32::from_rgb(31, 34, 41),
                border: Color32::from_rgb(48, 52, 62),
                text: Color32::from_rgb(229, 231, 235),
                text_weak: Color32::from_rgb(148, 155, 168),
                accent_soft: Color32::from_rgb(56, 58, 92),
            }
        } else {
            Self {
                dark,
                bg: Color32::from_rgb(245, 246, 249),
                surface: Color32::from_rgb(255, 255, 255),
                border: Color32::from_rgb(226, 230, 236),
                text: Color32::from_rgb(31, 35, 41),
                text_weak: Color32::from_rgb(122, 129, 141),
                accent_soft: Color32::from_rgb(233, 235, 255),
            }
        }
    }

    #[allow(dead_code)]
    pub fn rounding(&self) -> Rounding {
        Rounding::same(9.0)
    }

    /// 卡片：白底、细边、圆角、内边距
    #[allow(dead_code)]
    pub fn card(&self) -> egui::Frame {
        egui::Frame::none()
            .fill(self.surface)
            .stroke(Stroke::new(1.0_f32, self.border))
            .rounding(self.rounding())
            .inner_margin(egui::Margin::symmetric(14.0, 10.0))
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
    v.extreme_bg_color = if dark {
        Color32::from_rgb(22, 24, 29)
    } else {
        Color32::from_rgb(250, 251, 253)
    };
    v.faint_bg_color = if dark {
        Color32::from_rgb(38, 41, 49)
    } else {
        Color32::from_rgb(240, 242, 246)
    };
    v.code_bg_color = v.extreme_bg_color;
    v.override_text_color = Some(t.text);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = t.accent_soft;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.warn_fg_color = WARN;
    v.error_fg_color = Color32::from_rgb(220, 80, 80);
    v.window_stroke = Stroke::new(1.0_f32, t.border);
    v.window_rounding = Rounding::same(12.0);
    v.menu_rounding = Rounding::same(10.0);
    v.button_frame = true;
    v.striped = false;
    v.window_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 6.0),
        blur: 18.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if dark { 60 } else { 24 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 4.0),
        blur: 14.0,
        spread: 0.0,
        color: Color32::from_black_alpha(if dark { 70 } else { 28 }),
    };

    let r = Rounding::same(8.0);
    v.widgets.noninteractive.bg_fill = t.surface;
    v.widgets.noninteractive.weak_bg_fill = t.bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.noninteractive.rounding = r;

    v.widgets.inactive.bg_fill = if dark {
        Color32::from_rgb(40, 44, 52)
    } else {
        Color32::from_rgb(255, 255, 255)
    };
    v.widgets.inactive.weak_bg_fill = if dark {
        Color32::from_rgb(40, 44, 52)
    } else {
        Color32::from_rgb(247, 248, 251)
    };
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, t.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text);
    v.widgets.inactive.rounding = r;
    v.widgets.inactive.expansion = 0.0;

    v.widgets.hovered.bg_fill = if dark {
        Color32::from_rgb(48, 52, 63)
    } else {
        Color32::from_rgb(244, 245, 250)
    };
    v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, if dark { Color32::from_rgb(72, 78, 95) } else { Color32::from_rgb(205, 211, 222) });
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
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 5.0);
    style.spacing.menu_margin = egui::Margin::same(6.0);
    style.spacing.indent = 16.0;
    style.spacing.interact_size.y = 26.0;
    style.spacing.scroll.bar_width = 9.0;
    style.spacing.scroll.floating = false;
    style.animation_time = 0.12;
    ctx.set_style(style);
}

/// 胶囊标签（过滤按钮用）：选中 = 实心强调色 + 白字
pub fn pill(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let font = egui::FontId::proportional(13.0);
    let color = if selected { Color32::WHITE } else { t.text };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let size = Vec2::new(galley.size().x + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if selected {
        ACCENT
    } else if resp.hovered() {
        t.accent_soft
    } else {
        t.surface
    };
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(14.0), fill);
    if !selected {
        painter.rect_stroke(rect, Rounding::same(14.0), Stroke::new(1.0_f32, t.border));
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
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::click());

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
            Vec2::new(3.0, rect.height() - 16.0),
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
        ACCENT
    } else if running {
        run_green
    } else {
        t.text
    };
    let weak_color = if running && !selected { run_green } else { t.text_weak };
    let mut x = rect.left() + 28.0;

    if !num.is_empty() {
        let num_font = egui::FontId::monospace(11.0);
        painter.text(
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            num,
            num_font,
            weak_color,
        );
        x += 22.0;
    }

    // 名字按可用宽度截断，给右侧端口留位置
    let port_font = egui::FontId::proportional(12.0);
    let port_w = if port.is_empty() {
        0.0
    } else {
        painter
            .layout_no_wrap(port.to_string(), port_font.clone(), weak_color)
            .size()
            .x
    };
    let name_max = (rect.right() - 12.0 - port_w - 20.0 - x).max(20.0);
    let name_font = egui::FontId::proportional(13.0);
    let full_w = painter
        .layout_no_wrap(name.to_string(), name_font.clone(), name_color)
        .size()
        .x;
    let shown = if full_w <= name_max || name.is_empty() {
        name.to_string()
    } else {
        // 按平均字符宽度估算能留下几个字，一次性截断（不要写循环，容易死循环）
        let count = name.chars().count() as f32;
        let per = (full_w / count.max(1.0)).max(1.0);
        let keep = ((name_max / per).floor() as usize).saturating_sub(1).max(1);
        let mut out: String = name.chars().take(keep).collect();
        out.push('…');
        out
    };
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &shown,
        name_font,
        name_color,
    );

    if !port.is_empty() {
        painter.text(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            port,
            port_font,
            weak_color,
        );
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 小圆角标签（顶部状态用）
pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let t = Theme::from_ctx(ui.ctx());
    let font = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let size = Vec2::new(galley.size().x + 18.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    let bg = if t.dark {
        Color32::from_rgb(38, 42, 50)
    } else {
        Color32::from_rgb(243, 245, 249)
    };
    painter.rect_filled(rect, Rounding::same(12.0), bg);
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, color);
    resp
}

/// 分区小标题
pub fn section(ui: &mut egui::Ui, text: &str) {
    let t = Theme::from_ctx(ui.ctx());
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .color(t.text_weak)
            .strong(),
    );
    ui.add_space(2.0);
}

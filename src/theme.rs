//! 界面主题：现代扁平风格的配色、圆角、间距，集中在这里改。

use egui::{Color32, Rounding, Stroke, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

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
#[derive(Clone, Copy)]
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

// ============================ galley 缓存 ============================
//
// egui 0.29 内部其实有 galley 缓存（epaint `Fonts` 里的 `GalleyCache`），但它每帧末
// `flush_cache` 只保留「本帧用过的」条目——隔帧复用是零。列表 30 行时每帧照样全量
// 重新排版约上百次（行高、行宽、省略号全靠它），所以在这里加一层跨帧缓存。

/// 缓存上限：条目超过这个数先清掉上一帧遗留的，还超就整表清空（兜底防膨胀）。
const GALLEY_CACHE_MAX: usize = 512;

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
    let font = egui::FontId::proportional(13.0);
    let color = if selected { Color32::WHITE } else { t.text };
    let galley = layout_no_wrap_cached(ui.painter(), text, &font, color);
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
        text_cached(
            painter,
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            num,
            &num_font,
            weak_color,
        );
        x += 22.0;
    }

    // 名字按可用宽度截断，给右侧端口留位置（端口的排版结果下面直接复用）
    let port_font = egui::FontId::proportional(12.0);
    let port_galley = if port.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, port, &port_font, weak_color))
    };
    let port_w = port_galley.as_ref().map_or(0.0, |g| g.size().x);
    let name_max = (rect.right() - 12.0 - port_w - 20.0 - x).max(20.0);
    let name_font = egui::FontId::proportional(13.0);
    let name_galley = layout_no_wrap_cached(painter, name, &name_font, name_color);
    let shown = truncate_to_width(painter, name, &name_galley, &name_font, name_color, name_max);
    text_cached(
        painter,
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
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::click());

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
            Vec2::new(3.0, rect.height() - 16.0),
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
        ERR
    } else if selected {
        ACCENT
    } else if running {
        run_green
    } else {
        t.text
    };
    let weak_color = if running && !selected { run_green } else { t.text_weak };
    let mut x = rect.left() + 26.0;

    if pinned {
        let star_font = egui::FontId::proportional(11.5);
        text_cached(
            painter,
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "★",
            &star_font,
            WARN,
        );
        x += 13.0;
    }

    let port_font = egui::FontId::proportional(11.5);
    let port_galley = if port.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, port, &port_font, weak_color))
    };
    let port_w = port_galley.as_ref().map_or(0.0, |g| g.size().x);

    let badge_font = egui::FontId::proportional(10.0);
    let badge_galley = if badge.is_empty() {
        None
    } else {
        Some(layout_no_wrap_cached(painter, badge, &badge_font, badge_color))
    };
    let badge_box_w = badge_galley.as_ref().map_or(0.0, |g| g.size().x + 10.0);
    let right_reserved = port_w + if badge_box_w > 0.0 { badge_box_w + 6.0 } else { 0.0 };

    let name_max = (rect.right() - 12.0 - right_reserved - 8.0 - x).max(20.0);
    let name_font = egui::FontId::proportional(13.0);
    let name_galley = layout_no_wrap_cached(painter, name, &name_font, name_color);
    let shown = truncate_to_width(painter, name, &name_galley, &name_font, name_color, name_max);
    text_cached(
        painter,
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

    if let Some(bg) = &badge_galley {
        let badge_right = rect.right() - 10.0 - port_w - 6.0;
        let badge_rect = egui::Rect::from_min_size(
            egui::pos2(badge_right - badge_box_w, rect.center().y - 8.5),
            Vec2::new(badge_box_w, 17.0),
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
        painter.galley(pos, bg.clone(), badge_color);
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
    let galley = layout_no_wrap_cached(ui.painter(), text, &font, color);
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

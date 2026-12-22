//! 60 秒硬件与推理吞吐实时折线图（显存 GB / GPU 温度 °C / 实时解码 t/s）。
//! 纯原生 `egui::Painter` 绘制，零额外依赖。

use crate::*;
use std::collections::VecDeque;

const MAX_SAMPLES: usize = 60;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TelemetrySample {
    pub(crate) vram_used_gb: f32,
    pub(crate) vram_total_gb: f32,
    pub(crate) temp_c: f32,
    pub(crate) util_pct: f32,
    pub(crate) decode_tps: f32,
    pub(crate) power_w: f32,
    pub(crate) cpu_pct: f32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TelemetryHistory {
    samples: VecDeque<TelemetrySample>,
}

fn sanitize_non_neg(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

impl TelemetryHistory {
    pub(crate) fn push(&mut self, s: TelemetrySample) {
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(TelemetrySample {
            vram_used_gb: sanitize_non_neg(s.vram_used_gb),
            vram_total_gb: sanitize_non_neg(s.vram_total_gb),
            temp_c: if s.temp_c.is_finite() { s.temp_c } else { 0.0 },
            util_pct: sanitize_non_neg(s.util_pct).min(100.0),
            decode_tps: sanitize_non_neg(s.decode_tps),
            power_w: sanitize_non_neg(s.power_w),
            cpu_pct: sanitize_non_neg(s.cpu_pct).min(100.0),
        });
    }

    pub(crate) fn push_from_status(&mut self, st: &system::SystemStatus, decode_tps: f32) {
        let (vram_used_gb, vram_total_gb) = parse_vram_pair(&st.vram);
        let temp_c = parse_first_f32(&st.temp)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let util_pct = parse_first_f32(&st.util)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0))
            .unwrap_or(0.0);
        self.push(TelemetrySample {
            vram_used_gb,
            vram_total_gb,
            temp_c,
            util_pct,
            decode_tps: if decode_tps.is_finite() && decode_tps > 0.0 {
                decode_tps
            } else {
                0.0
            },
            power_w: st.ext.power_w.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0),
            cpu_pct: st.ext.cpu_pct.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0),
        });
    }

    pub(crate) fn samples(&self) -> &VecDeque<TelemetrySample> {
        &self.samples
    }

    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }

    pub(crate) fn latest(&self) -> Option<&TelemetrySample> {
        self.samples.back()
    }

    pub(crate) fn has_visible_series(&self) -> bool {
        self.samples.len() >= 2
            && self.samples.iter().any(|s| {
                (s.vram_total_gb.is_finite() && s.vram_total_gb > 0.0)
                    || (s.vram_used_gb.is_finite() && s.vram_used_gb > 0.0)
                    || (s.temp_c.is_finite() && s.temp_c > 0.0)
                    || (s.decode_tps.is_finite() && s.decode_tps > 0.0)
            })
    }

    pub(crate) fn draw_card(&self, ui: &mut egui::Ui, th: theme::Theme) {
        if !self.has_visible_series() {
            return;
        }
        let Some(last) = self.latest() else {
            return;
        };
        let col_vram = if th.dark {
            egui::Color32::from_rgb(96, 165, 250)
        } else {
            egui::Color32::from_rgb(37, 99, 235)
        };
        let col_temp = if th.dark {
            egui::Color32::from_rgb(245, 158, 11)
        } else {
            egui::Color32::from_rgb(217, 119, 6)
        };
        let col_tps = if th.dark {
            egui::Color32::from_rgb(52, 211, 153)
        } else {
            egui::Color32::from_rgb(5, 150, 105)
        };

        let peak_vram = self
            .samples
            .iter()
            .map(|s| if s.vram_used_gb.is_finite() { s.vram_used_gb } else { 0.0 })
            .fold(0.0f32, f32::max);
        let peak_tps = self
            .samples
            .iter()
            .map(|s| if s.decode_tps.is_finite() { s.decode_tps } else { 0.0 })
            .fold(0.0f32, f32::max);

        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 4.0);
                ui.label(egui::RichText::new(i18n::t("实时趋势")).strong().size(12.5));
                if last.vram_total_gb > 0.0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "● 显存 {}/{} GB（峰值 {}）",
                            format!("{:.1}", last.vram_used_gb),
                            format!("{:.1}", last.vram_total_gb),
                            format!("{:.1}", peak_vram)
                        ))
                        .size(11.5)
                        .color(col_vram),
                    );
                }
                if last.temp_c > 0.0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "● 温度 {}°C · GPU {}%",
                            format!("{:.0}", last.temp_c),
                            format!("{:.0}", last.util_pct)
                        ))
                        .size(11.5)
                        .color(col_temp),
                    );
                } else if last.util_pct > 0.0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "● GPU {}%",
                            format!("{:.0}", last.util_pct)
                        ))
                        .size(11.5)
                        .color(col_temp),
                    );
                }
                if peak_tps > 0.0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "● 解码 {} t/s（峰值 {}）",
                            format!("{:.1}", last.decode_tps),
                            format!("{:.1}", peak_tps)
                        ))
                        .size(11.5)
                        .color(col_tps),
                    );
                }
            });
            ui.add_space(6.0);

            let desired_w = ui.available_width().max(100.0);
            let desired_h = 74.0;
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(desired_w, desired_h), egui::Sense::hover());
            let painter = ui.painter_at(rect);

            // 背景、边框与网格线
            let bg = if th.dark {
                egui::Color32::from_rgb(18, 20, 26)
            } else {
                egui::Color32::from_rgb(246, 248, 252)
            };
            let grid = if th.dark {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 16)
            } else {
                egui::Color32::from_rgba_unmultiplied(15, 23, 42, 16)
            };
            painter.rect_filled(rect, egui::Rounding::same(7.0), bg);
            painter.rect_stroke(
                rect,
                egui::Rounding::same(7.0),
                egui::Stroke::new(1.0_f32, th.border),
            );
            for frac in [0.25f32, 0.5, 0.75] {
                let y = rect.top() + rect.height() * frac;
                painter.line_segment(
                    [egui::pos2(rect.left() + 6.0, y), egui::pos2(rect.right() - 6.0, y)],
                    egui::Stroke::new(1.0_f32, grid),
                );
            }

            let pad_x = 8.0;
            let pad_y = 8.0;
            let inner = rect.shrink2(egui::vec2(pad_x, pad_y));
            let n = self.samples.len();
            let step_x = inner.width() / (MAX_SAMPLES.saturating_sub(1).max(1) as f32);
            let x_offset = MAX_SAMPLES.saturating_sub(n) as f32;

            let max_vram_total = self
                .samples
                .iter()
                .map(|s| if s.vram_total_gb.is_finite() { s.vram_total_gb } else { 0.0 })
                .fold(0.0f32, f32::max);
            let peak_temp = self
                .samples
                .iter()
                .map(|s| if s.temp_c.is_finite() { s.temp_c } else { 0.0 })
                .fold(0.0f32, f32::max);
            let vram_max = max_vram_total.max(peak_vram).max(1.0);
            let temp_max = peak_temp.max(100.0);
            let tps_max = (peak_tps * 1.15).max(10.0);

            let to_points = |extractor: fn(&TelemetrySample) -> f32, max_v: f32| -> Vec<egui::Pos2> {
                self.samples
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let x = inner.left() + (x_offset + i as f32) * step_x;
                        let raw = extractor(s);
                        let norm = if raw.is_finite() && max_v > 0.0 {
                            (raw / max_v).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let y = inner.bottom() - norm * inner.height();
                        egui::pos2(x, y)
                    })
                    .collect()
            };

            // 显存曲线（单 Mesh 逐梯形柔和底色面积，精确支持任意凹折线且仅 1 次绘制调用）
            if max_vram_total > 0.0 || peak_vram > 0.0 {
                let pts = to_points(|s| s.vram_used_gb, vram_max);
                if pts.len() >= 2 {
                    let fill = theme::tint(col_vram, if th.dark { 0.12 } else { 0.09 });
                    let mut mesh = egui::Mesh::default();
                    for seg in pts.windows(2) {
                        let (a, b) = (seg[0], seg[1]);
                        let base = mesh.vertices.len() as u32;
                        mesh.colored_vertex(a, fill);
                        mesh.colored_vertex(b, fill);
                        mesh.colored_vertex(egui::pos2(b.x, inner.bottom()), fill);
                        mesh.colored_vertex(egui::pos2(a.x, inner.bottom()), fill);
                        mesh.add_triangle(base, base + 1, base + 2);
                        mesh.add_triangle(base, base + 2, base + 3);
                    }
                    painter.add(egui::Shape::mesh(mesh));
                }
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.7_f32, col_vram)));
            }
            // 温度曲线
            if self.samples.iter().any(|s| s.temp_c.is_finite() && s.temp_c > 0.0) {
                let pts = to_points(|s| s.temp_c, temp_max);
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.4_f32, col_temp)));
            }
            // 解码速度曲线
            if peak_tps > 0.0 {
                let pts = to_points(|s| s.decode_tps, tps_max);
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.9_f32, col_tps)));
            }

            // 悬停十字准线与精确采样值提示
            if let Some(pointer) = resp.hover_pos() {
                if rect.contains(pointer) && step_x > 0.0 {
                    let slot = ((pointer.x - inner.left()) / step_x).round() - x_offset;
                    if slot >= 0.0 && (slot as usize) < n {
                        let idx = slot as usize;
                        let s = &self.samples[idx];
                        let cx = inner.left() + (x_offset + idx as f32) * step_x;
                        painter.line_segment(
                            [egui::pos2(cx, rect.top() + 3.0), egui::pos2(cx, rect.bottom() - 3.0)],
                            egui::Stroke::new(1.0_f32, theme::tint(th.text_weak, 0.55)),
                        );
                        let mut lines = Vec::new();
                        if s.vram_total_gb > 0.0 {
                            lines.push(crate::tf!(
                                "显存：{}/{} GB",
                                format!("{:.1}", s.vram_used_gb),
                                format!("{:.1}", s.vram_total_gb)
                            ));
                        }
                        if s.temp_c > 0.0 {
                            lines.push(crate::tf!(
                                "温度：{}°C · GPU：{}%",
                                format!("{:.0}", s.temp_c),
                                format!("{:.0}", s.util_pct)
                            ));
                        } else if s.util_pct > 0.0 {
                            lines.push(crate::tf!("GPU：{}%", format!("{:.0}", s.util_pct)));
                        }
                        if s.decode_tps > 0.0 {
                            lines.push(crate::tf!("解码：{} t/s", format!("{:.1}", s.decode_tps)));
                        }
                        if !lines.is_empty() {
                            resp.on_hover_text(lines.join("\n"));
                        }
                    }
                }
            }
        });
    }
}

fn parse_vram_val_and_scale(part: &str) -> (Option<f32>, Option<f32>) {
    let mut buf = String::new();
    let mut started = false;
    let mut seen_dot = false;
    let mut negative = false;
    let mut prev_minus = false;
    let mut end_idx = part.len();
    for (idx, ch) in part.char_indices() {
        if ch.is_ascii_digit() {
            if !started && prev_minus {
                negative = true;
            }
            buf.push(ch);
            started = true;
            prev_minus = false;
        } else if ch == '.' && !seen_dot {
            if started {
                buf.push(ch);
                seen_dot = true;
            } else if part[idx + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                if prev_minus {
                    negative = true;
                }
                buf.push_str("0.");
                started = true;
                seen_dot = true;
                prev_minus = false;
            } else {
                prev_minus = false;
            }
        } else if started {
            end_idx = idx;
            break;
        } else {
            prev_minus = ch == '-';
        }
    }
    let val = if negative {
        None
    } else {
        buf.parse::<f32>().ok().filter(|v| v.is_finite())
    };
    let rest = part[end_idx..].trim_start();
    let scale = match rest.chars().next().map(|c| c.to_ascii_lowercase()) {
        Some('t') => Some(1024.0),
        Some('g') => Some(1.0),
        Some('m') => Some(1.0 / 1024.0),
        Some('k') => Some(1.0 / (1024.0 * 1024.0)),
        Some('b') => Some(1.0 / (1024.0 * 1024.0 * 1024.0)),
        _ => None,
    };
    (val, scale)
}

/// 从 `"2.4 / 20.0 GB"`、`"512M / 24.0G"`、`"8192 / 24576 MB"` 等格式解析以 GB 为单位的 `(used, total)`。
pub(crate) fn parse_vram_pair(s: &str) -> (f32, f32) {
    let Some((lhs, rhs)) = s.split_once('/') else {
        return (0.0, 0.0);
    };
    // 跳过如 "GPU0: 12.4 / 24.0 GB" 中冒号前的设备编号前缀，避免把 "0" 误解析为已用显存
    let lhs_clean = lhs.rsplit_once(':').map(|(_, r)| r).unwrap_or(lhs);
    let (used_raw, used_scale) = parse_vram_val_and_scale(lhs_clean);
    let (total_raw, total_scale) = parse_vram_val_and_scale(rhs);
    let rhs_scale = total_scale.unwrap_or(1.0);
    let lhs_scale = used_scale.unwrap_or(rhs_scale);
    let used = used_raw.map(|v| v * lhs_scale).unwrap_or(0.0);
    let total = total_raw.map(|v| v * rhs_scale).unwrap_or(0.0);
    (used, total)
}

pub(crate) fn parse_first_f32(s: &str) -> Option<f32> {
    let mut buf = String::new();
    let mut started = false;
    let mut seen_dot = false;
    let mut prev_minus = false;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_digit() {
            if !started && prev_minus {
                buf.push('-');
            }
            buf.push(ch);
            started = true;
            prev_minus = false;
        } else if ch == '.' && !seen_dot {
            if started {
                buf.push(ch);
                seen_dot = true;
            } else if s[idx + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                if prev_minus {
                    buf.push('-');
                }
                buf.push_str("0.");
                started = true;
                seen_dot = true;
                prev_minus = false;
            } else {
                prev_minus = false;
            }
        } else if started {
            break;
        } else {
            prev_minus = ch == '-';
        }
    }
    buf.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_vram_pair_and_ring_buffer() {
        assert_eq!(parse_vram_pair("12.4 / 24.0 GB"), (12.4, 24.0));
        assert_eq!(parse_vram_pair("512M / 24.0G"), (0.5, 24.0));
        assert_eq!(parse_vram_pair("8192 / 24576 MB"), (8.0, 24.0));
        assert_eq!(parse_vram_pair("0.5 / 1.0 TB"), (512.0, 1024.0));
        let (kb_used, kb_tot) = parse_vram_pair("512 KB / 24.0 GB");
        assert!((kb_used - 512.0 / (1024.0 * 1024.0)).abs() < 1e-6);
        assert_eq!(kb_tot, 24.0);
        assert_eq!(parse_vram_pair("-1 / 24.0 GB"), (0.0, 24.0));
        assert_eq!(parse_vram_pair("24.0 GB"), (0.0, 0.0));
        assert_eq!(parse_vram_pair("-/-"), (0.0, 0.0));
        assert_eq!(parse_first_f32("63°C"), Some(63.0));
        assert_eq!(parse_first_f32("-5°C"), Some(-5.0));
        assert_eq!(parse_first_f32("87%"), Some(87.0));
        assert_eq!(parse_first_f32("-/-"), None);

        let mut h = TelemetryHistory::default();
        for i in 0..75 {
            h.push(TelemetrySample {
                vram_used_gb: i as f32,
                vram_total_gb: 24.0,
                temp_c: 55.0,
                util_pct: 50.0,
                decode_tps: 100.0,
                power_w: 120.0,
                cpu_pct: 25.0,
            });
        }
        assert_eq!(h.len(), MAX_SAMPLES);
        assert_eq!(h.latest().unwrap().vram_used_gb, 74.0);

        // 非有限/负值样本应被清理，避免折线图与图例出现 NaN/Inf
        h.push(TelemetrySample {
            vram_used_gb: f32::NAN,
            vram_total_gb: f32::INFINITY,
            temp_c: f32::NEG_INFINITY,
            util_pct: 180.0,
            decode_tps: -12.0,
            power_w: f32::NAN,
            cpu_pct: -5.0,
        });
        let last = h.latest().unwrap();
        assert_eq!(last.vram_used_gb, 0.0);
        assert_eq!(last.vram_total_gb, 0.0);
        assert_eq!(last.temp_c, 0.0);
        assert_eq!(last.util_pct, 100.0);
        assert_eq!(last.decode_tps, 0.0);
        assert_eq!(last.power_w, 0.0);
        assert_eq!(last.cpu_pct, 0.0);

        // 前导小数点不应放大 10 倍
        assert_eq!(parse_vram_pair(".5 / 24.0 GB"), (0.5, 24.0));
        assert_eq!(parse_first_f32(".5 tok/s"), Some(0.5));
        assert_eq!(parse_first_f32("-.5°C"), Some(-0.5));

        // B 字节单位与设备编号前缀（如 "GPU0: 12.4 / 24.0 GB"）应准确解析
        let (b_used, b_tot) = parse_vram_pair("512 B / 24.0 GB");
        assert!(b_used > 0.0 && b_used < 1e-6);
        assert_eq!(b_tot, 24.0);
        assert_eq!(parse_vram_pair("GPU0: 12.4 / 24.0 GB"), (12.4, 24.0));

        // 全零样本不应绘制空白曲线卡片
        let mut empty_h = TelemetryHistory::default();
        empty_h.push(TelemetrySample::default());
        empty_h.push(TelemetrySample::default());
        assert!(!empty_h.has_visible_series());
        empty_h.push(TelemetrySample {
            decode_tps: 42.5,
            ..Default::default()
        });
        assert!(empty_h.has_visible_series());
    }
}

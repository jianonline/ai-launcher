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

impl TelemetryHistory {
    pub(crate) fn push(&mut self, s: TelemetrySample) {
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(s);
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

    pub(crate) fn draw_card(&self, ui: &mut egui::Ui, th: theme::Theme) {
        if self.samples.len() < 2 {
            return;
        }
        let Some(last) = self.latest() else {
            return;
        };
        let col_vram = egui::Color32::from_rgb(96, 165, 250);
        let col_temp = egui::Color32::from_rgb(245, 158, 11);
        let col_tps = egui::Color32::from_rgb(52, 211, 153);

        let peak_vram = self
            .samples
            .iter()
            .map(|s| s.vram_used_gb)
            .fold(0.0f32, f32::max);
        let peak_tps = self
            .samples
            .iter()
            .map(|s| s.decode_tps)
            .fold(0.0f32, f32::max);

        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(i18n::t("实时趋势")).strong().size(12.0));
                if last.vram_total_gb > 0.0 {
                    ui.label(
                        egui::RichText::new(crate::tf!(
                            "● 显存 {}/{} GB（峰值 {}）",
                            format!("{:.1}", last.vram_used_gb),
                            format!("{:.1}", last.vram_total_gb),
                            format!("{:.1}", peak_vram)
                        ))
                        .size(11.0)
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
                        .size(11.0)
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
                        .size(11.0)
                        .color(col_tps),
                    );
                }
            });
            ui.add_space(3.0);

            let desired_w = ui.available_width().max(180.0);
            let desired_h = 62.0;
            let (rect, _resp) =
                ui.allocate_exact_size(egui::vec2(desired_w, desired_h), egui::Sense::hover());
            let painter = ui.painter_at(rect);

            // 背景与网格线
            let bg = if th.dark {
                egui::Color32::from_rgb(20, 22, 28)
            } else {
                egui::Color32::from_rgb(245, 247, 250)
            };
            let grid = if th.dark {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18)
            } else {
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 18)
            };
            painter.rect_filled(rect, egui::Rounding::same(5.0), bg);
            for frac in [0.25f32, 0.5, 0.75] {
                let y = rect.top() + rect.height() * frac;
                painter.line_segment(
                    [egui::pos2(rect.left() + 4.0, y), egui::pos2(rect.right() - 4.0, y)],
                    egui::Stroke::new(1.0_f32, grid),
                );
            }

            let pad_x = 6.0;
            let pad_y = 6.0;
            let inner = rect.shrink2(egui::vec2(pad_x, pad_y));
            let n = self.samples.len();
            let step_x = inner.width() / (MAX_SAMPLES.saturating_sub(1).max(1) as f32);
            let x_offset = MAX_SAMPLES.saturating_sub(n) as f32;

            let max_vram_total = self
                .samples
                .iter()
                .map(|s| s.vram_total_gb)
                .fold(0.0f32, f32::max);
            let peak_temp = self
                .samples
                .iter()
                .map(|s| s.temp_c)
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
                        let norm = (extractor(s) / max_v).clamp(0.0, 1.0);
                        let y = inner.bottom() - norm * inner.height();
                        egui::pos2(x, y)
                    })
                    .collect()
            };

            // 显存曲线（仅在有显存数据时绘制，避免纯 CPU 环境下始终在 y=0 画出一条蓝线）
            if max_vram_total > 0.0 || peak_vram > 0.0 {
                let pts = to_points(|s| s.vram_used_gb, vram_max);
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.6_f32, col_vram)));
            }
            // 温度曲线
            if self.samples.iter().any(|s| s.temp_c > 0.0) {
                let pts = to_points(|s| s.temp_c, temp_max);
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.3_f32, col_temp)));
            }
            // 解码速度曲线
            if peak_tps > 0.0 {
                let pts = to_points(|s| s.decode_tps, tps_max);
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.8_f32, col_tps)));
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
        } else if ch == '.' && started && !seen_dot {
            buf.push(ch);
            seen_dot = true;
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
        _ => None,
    };
    (val, scale)
}

/// 从 `"2.4 / 20.0 GB"`、`"512M / 24.0G"`、`"8192 / 24576 MB"` 等格式解析以 GB 为单位的 `(used, total)`。
pub(crate) fn parse_vram_pair(s: &str) -> (f32, f32) {
    let Some((lhs, rhs)) = s.split_once('/') else {
        return (0.0, 0.0);
    };
    let (used_raw, used_scale) = parse_vram_val_and_scale(lhs);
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
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !started && prev_minus {
                buf.push('-');
            }
            buf.push(ch);
            started = true;
            prev_minus = false;
        } else if ch == '.' && started && !seen_dot {
            buf.push(ch);
            seen_dot = true;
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
    }
}

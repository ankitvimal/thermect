use crate::ipc::CurvePoint;
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};

pub const BG_DEEP: Color32 = Color32::from_rgb(12, 15, 20);
pub const BG_SURFACE: Color32 = Color32::from_rgb(18, 22, 30);
pub const BG_CARD: Color32 = Color32::from_rgb(23, 28, 38);
pub const BG_INSET: Color32 = Color32::from_rgb(15, 19, 27);
pub const BORDER: Color32 = Color32::from_rgb(38, 46, 61);
pub const BORDER_BRIGHT: Color32 = Color32::from_rgb(60, 72, 94);
pub const ACCENT_RED: Color32 = Color32::from_rgb(230, 36, 41);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(62, 197, 240);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(142, 154, 174);
pub const TEXT_SUBTLE: Color32 = Color32::from_rgb(98, 110, 130);
pub const OK_GREEN: Color32 = Color32::from_rgb(56, 208, 134);
pub const WARN_AMBER: Color32 = Color32::from_rgb(245, 172, 46);

pub fn temp_color(temp_c: f32) -> Color32 {
    if temp_c >= 85.0 {
        ACCENT_RED
    } else if temp_c >= 72.0 {
        WARN_AMBER
    } else {
        OK_GREEN
    }
}

pub fn temp_state_label(temp_c: f32) -> &'static str {
    if temp_c >= 85.0 {
        "HOT"
    } else if temp_c >= 72.0 {
        "WARM"
    } else {
        "COOL"
    }
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// Compact original thermect emblem (thermal arc + 5-blade cooling rotor).
pub fn thermect_logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter_at(rect);
    let c = rect.center();
    let r = size * 0.42;
    let stroke_w = (size * 0.10).max(2.2);

    painter.rect_filled(rect, size * 0.22, Color32::from_rgb(20, 25, 35));
    painter.rect_stroke(rect, size * 0.22, Stroke::new(1.2, BORDER_BRIGHT), egui::StrokeKind::Inside);

    // 240° thermal gradient arc drawn in three smooth color segments.
    let segs: [(f32, f32, Color32); 3] = [
        (150.0, 230.0, ACCENT_CYAN),
        (230.0, 310.0, WARN_AMBER),
        (310.0, 390.0, Color32::from_rgb(240, 78, 78)),
    ];
    for (a0_deg, a1_deg, col) in segs {
        let steps = 10;
        let pts: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let a = (a0_deg + (a1_deg - a0_deg) * (i as f32 / steps as f32)).to_radians();
                Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, col)));
    }

    // Minimal 5-blade rotor hub.
    let blade_r = r * 0.60;
    for i in 0..5 {
        let a = (i as f32 * 72.0 - 90.0).to_radians();
        let tip = Pos2::new(c.x + blade_r * a.cos(), c.y + blade_r * a.sin());
        painter.line_segment([c, tip], Stroke::new((size * 0.08).max(1.8), Color32::from_rgb(212, 224, 240)));
    }
    painter.circle_filled(c, r * 0.22, Color32::from_rgb(21, 27, 38));
    painter.circle_stroke(c, r * 0.22, Stroke::new(1.4, ACCENT_CYAN));
}

/// Generates a crisp 64×64 RGBA window icon matching `desktop/thermect.svg`.
pub fn build_window_icon() -> egui::IconData {
    let size: u32 = 64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let c = (size as f32 - 1.0) * 0.5;
    let tile_half = 29.0_f32;
    let tile_r = 12.0_f32;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32;
            let fy = y as f32;
            let dx = fx - c;
            let dy = fy - c;
            let dist = (dx * dx + dy * dy).sqrt();

            // Rounded-square SDF for the tile background.
            let qx = dx.abs() - (tile_half - tile_r);
            let qy = dy.abs() - (tile_half - tile_r);
            let sdf = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - tile_r;
            if sdf > 0.8 {
                continue;
            }
            let edge_alpha = (0.8 - sdf).clamp(0.0, 1.0);

            // Obsidian tile gradient + subtle border.
            let grad = ((fx + fy) / (2.0 * size as f32)).clamp(0.0, 1.0);
            let mut r = 29.0 * (1.0 - grad) + 15.0 * grad;
            let mut g = 36.0 * (1.0 - grad) + 19.0 * grad;
            let mut b = 51.0 * (1.0 - grad) + 27.0 * grad;
            if sdf > -1.8 {
                r = 46.0;
                g = 58.0;
                b = 79.0;
            }

            // 240° thermal arc from 150° clockwise to 390° (bottom-left -> top -> bottom-right).
            let mut deg = dy.atan2(dx).to_degrees();
            if deg < 0.0 {
                deg += 360.0;
            }
            let in_arc = deg >= 150.0 || deg <= 30.0;
            if in_arc && (dist - 19.0).abs() <= 3.0 {
                let frac = if deg >= 150.0 {
                    (deg - 150.0) / 240.0
                } else {
                    (deg + 210.0) / 240.0
                };
                if frac < 0.5 {
                    let t = frac * 2.0;
                    r = 62.0 * (1.0 - t) + 245.0 * t;
                    g = 197.0 * (1.0 - t) + 172.0 * t;
                    b = 240.0 * (1.0 - t) + 46.0 * t;
                } else {
                    let t = (frac - 0.5) * 2.0;
                    r = 245.0 * (1.0 - t) + 240.0 * t;
                    g = 172.0 * (1.0 - t) + 78.0 * t;
                    b = 46.0 * (1.0 - t) + 78.0 * t;
                }
            } else if dist <= 13.0 {
                r = 17.0;
                g = 22.0;
                b = 31.0;
                // 5-blade fan rotor.
                for i in 0..5 {
                    let a = ((i as f32) * 72.0 - 90.0).to_radians();
                    let bx = a.cos();
                    let by = a.sin();
                    let proj = dx * bx + dy * by;
                    let perp = (-dx * by + dy * bx).abs();
                    if (2.5..=11.0).contains(&proj) && perp <= 2.3 {
                        r = 212.0;
                        g = 224.0;
                        b = 240.0;
                    }
                }
                if (dist - 3.6).abs() <= 1.2 {
                    r = 62.0;
                    g = 197.0;
                    b = 240.0;
                } else if dist <= 2.0 {
                    r = 62.0;
                    g = 197.0;
                    b = 240.0;
                }
            }

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = r.clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (edge_alpha * 255.0) as u8;
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

/// Compact pill status badge (e.g., CONNECTED, OC-LOCKED, MOCK).
pub fn status_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(with_alpha(color, 28))
        .stroke(Stroke::new(1.0, with_alpha(color, 110)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3.2, color);
                ui.label(RichText::new(text).size(11.0).strong().color(color));
            });
        });
}

/// Recessed key/value metric pill for quick telemetry scanning.
pub fn stat_pill(ui: &mut egui::Ui, key: &str, value: &str, value_color: Color32) {
    egui::Frame::new()
        .fill(BG_INSET)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new(key).size(10.0).color(TEXT_SUBTLE));
                ui.label(RichText::new(value).size(11.5).strong().color(value_color));
            });
        });
}

/// 240-degree radial arc temperature gauge rendered directly with `egui::Painter`.
pub fn temp_gauge(ui: &mut egui::Ui, temp_c: Option<f32>, min_c: f32, max_c: f32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    let painter = ui.painter_at(rect);
    let center = Pos2::new(rect.center().x, rect.center().y + diameter * 0.04);
    let radius = diameter * 0.42;
    let stroke_w = (diameter * 0.09).max(6.0);

    // 240° sweep from 150° (bottom-left) clockwise to 390° (bottom-right).
    let start_angle = 150.0_f32.to_radians();
    let sweep = 240.0_f32.to_radians();
    let steps = 40;

    let arc_points = |frac: f32| -> Vec<Pos2> {
        let count = ((steps as f32 * frac).ceil() as usize).max(2);
        (0..=count)
            .map(|i| {
                let t = (i as f32) / (count as f32);
                let a = start_angle + sweep * frac * t;
                Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
            })
            .collect()
    };

    // Subtle recessed disc + track arc.
    painter.circle_filled(center, radius - stroke_w * 0.55, BG_INSET);
    painter.add(egui::Shape::line(
        arc_points(1.0),
        Stroke::new(stroke_w, Color32::from_rgb(31, 37, 48)),
    ));

    let color = temp_c.map(temp_color).unwrap_or(TEXT_SUBTLE);
    if let Some(t) = temp_c {
        let frac = ((t - min_c) / (max_c - min_c)).clamp(0.03, 1.0);
        // Outer soft glow ring.
        painter.add(egui::Shape::line(
            arc_points(frac),
            Stroke::new(stroke_w + 5.0, with_alpha(color, 36)),
        ));
        painter.add(egui::Shape::line(
            arc_points(frac),
            Stroke::new(stroke_w, color),
        ));
        // Endpoint cap dot.
        let end_a = start_angle + sweep * frac;
        let tip = Pos2::new(center.x + radius * end_a.cos(), center.y + radius * end_a.sin());
        painter.circle_filled(tip, stroke_w * 0.45, Color32::WHITE);
    }

    // Center readout.
    let val_text = temp_c
        .map(|t| format!("{t:.0}°"))
        .unwrap_or_else(|| "--°".into());
    painter.text(
        Pos2::new(center.x, center.y - diameter * 0.04),
        Align2::CENTER_CENTER,
        val_text,
        FontId::proportional(diameter * 0.25),
        Color32::WHITE,
    );
    let sub_text = temp_c.map(temp_state_label).unwrap_or("OFFLINE");
    painter.text(
        Pos2::new(center.x, center.y + diameter * 0.17),
        Align2::CENTER_CENTER,
        sub_text,
        FontId::proportional((diameter * 0.10).max(9.5)),
        color,
    );

    // Min/max tick captions.
    painter.text(
        Pos2::new(center.x - radius * 0.72, center.y + radius * 0.78),
        Align2::CENTER_CENTER,
        format!("{min_c:.0}°"),
        FontId::proportional(9.5),
        TEXT_SUBTLE,
    );
    painter.text(
        Pos2::new(center.x + radius * 0.72, center.y + radius * 0.78),
        Align2::CENTER_CENTER,
        format!("{max_c:.0}°"),
        FontId::proportional(9.5),
        TEXT_SUBTLE,
    );
}

/// Interactive draggable fan curve canvas rendered directly with `egui::Painter`.
/// - Drag existing points to adjust `(temp_c, pct)`.
/// - Click empty space to add a point.
/// - Right-click a point (when > 2 points) to remove it.
pub fn curve_editor(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    line_color: Color32,
    points: &mut Vec<CurvePoint>,
    live_temp_c: Option<f32>,
    safety_temp_c: u8,
    drag_idx: &mut Option<usize>,
) -> bool {
    let mut changed = false;
    let temp_min = 30.0_f32;
    let temp_max = 100.0_f32;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .strong()
                .size(15.0)
                .color(Color32::WHITE),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(t) = live_temp_c {
                let pct = evaluate_curve(points, t);
                stat_pill(ui, "LIVE", &format!("{t:.0}°C → {pct:.0}%"), line_color);
            }
        });
    });
    ui.add_space(6.0);

    let desired = Vec2::new(ui.available_width().max(260.0), 235.0);
    let (rect, response) = ui.push_id(id_salt, |ui| {
        ui.allocate_exact_size(desired, Sense::click_and_drag())
    }).inner;
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 8.0, BG_INSET);
    painter.rect_stroke(rect, 8.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);

    let pad_left = 42.0;
    let pad_right = 18.0;
    let pad_top = 18.0;
    let pad_bottom = 28.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_left, rect.top() + pad_top),
        Pos2::new(rect.right() - pad_right, rect.bottom() - pad_bottom),
    );

    let to_screen = |temp: f32, pct: f32| -> Pos2 {
        let tx = ((temp - temp_min) / (temp_max - temp_min)).clamp(0.0, 1.0);
        let py = (pct / 100.0).clamp(0.0, 1.0);
        Pos2::new(
            plot.left() + tx * plot.width(),
            plot.bottom() - py * plot.height(),
        )
    };
    let from_screen = |pos: Pos2| -> (u8, u8) {
        let tx = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let py = ((plot.bottom() - pos.y) / plot.height()).clamp(0.0, 1.0);
        let temp = (temp_min + tx * (temp_max - temp_min)).round() as u8;
        let pct = (py * 100.0).round() as u8;
        (temp, pct)
    };

    // Thermal danger zone tint past safety_temp_c.
    let sx = to_screen(safety_temp_c as f32, 0.0).x;
    let danger_rect = Rect::from_min_max(Pos2::new(sx, plot.top()), plot.max);
    painter.rect_filled(danger_rect, 0.0, with_alpha(ACCENT_RED, 22));

    // Grid lines.
    for pct in [0, 25, 50, 75, 100] {
        let y = to_screen(temp_min, pct as f32).y;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0, Color32::from_rgb(26, 32, 42)),
        );
        painter.text(
            Pos2::new(plot.left() - 7.0, y),
            Align2::RIGHT_CENTER,
            format!("{pct}%"),
            FontId::proportional(10.5),
            TEXT_SUBTLE,
        );
    }
    for temp in [30, 40, 50, 60, 70, 80, 90, 100] {
        let x = to_screen(temp as f32, 0.0).x;
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0, Color32::from_rgb(26, 32, 42)),
        );
        painter.text(
            Pos2::new(x, plot.bottom() + 9.0),
            Align2::CENTER_TOP,
            format!("{temp}°"),
            FontId::proportional(10.5),
            TEXT_SUBTLE,
        );
    }

    // Safety override line.
    painter.line_segment(
        [Pos2::new(sx, plot.top()), Pos2::new(sx, plot.bottom())],
        Stroke::new(1.2, with_alpha(ACCENT_RED, 165)),
    );
    painter.text(
        Pos2::new(sx - 4.0, plot.top() + 3.0),
        Align2::RIGHT_TOP,
        format!("SAFETY {safety_temp_c}°"),
        FontId::proportional(9.5),
        ACCENT_RED,
    );

    // Handle pointer interactions.
    let hit_radius = 13.0;
    let hover_pos = response.hover_pos();
    let hovered_idx: Option<usize> = hover_pos.and_then(|pointer| {
        points
            .iter()
            .enumerate()
            .map(|(i, pt)| (i, to_screen(pt.temp_c as f32, pt.pct as f32).distance(pointer)))
            .filter(|(_, d)| *d <= hit_radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });

    if drag_idx.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if hovered_idx.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    } else if response.hovered() && hover_pos.map(|p| plot.contains(p)).unwrap_or(false) {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }

    if response.drag_started() {
        let hit = response
            .interact_pointer_pos()
            .and_then(|pointer| {
                points
                    .iter()
                    .enumerate()
                    .map(|(i, pt)| (i, to_screen(pt.temp_c as f32, pt.pct as f32).distance(pointer)))
                    .filter(|(_, d)| *d <= hit_radius)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            })
            .or(hovered_idx);
        *drag_idx = hit;
    }

    if response.dragged() {
        if let (Some(idx), Some(pointer)) = (*drag_idx, response.interact_pointer_pos()) {
            if idx < points.len() {
                let (mut temp, pct) = from_screen(pointer);
                let min_t = if idx == 0 {
                    30
                } else {
                    points[idx - 1].temp_c.saturating_add(1)
                };
                let max_t = if idx + 1 >= points.len() {
                    100
                } else {
                    points[idx + 1].temp_c.saturating_sub(1)
                };
                temp = temp.clamp(min_t, max_t.max(min_t));
                if points[idx].temp_c != temp || points[idx].pct != pct {
                    points[idx].temp_c = temp;
                    points[idx].pct = pct;
                    changed = true;
                }
            }
        }
    }

    if response.drag_stopped() {
        *drag_idx = None;
    }

    if response.secondary_clicked() && points.len() > 2 {
        if let Some(pointer) = response.interact_pointer_pos() {
            if let Some((idx, _)) = points
                .iter()
                .enumerate()
                .map(|(i, pt)| (i, to_screen(pt.temp_c as f32, pt.pct as f32).distance(pointer)))
                .filter(|(_, d)| *d <= hit_radius)
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                points.remove(idx);
                changed = true;
            }
        }
    }

    if response.clicked() && points.len() < 16 {
        if let Some(pointer) = response.interact_pointer_pos() {
            if plot.contains(pointer) && hovered_idx.is_none() {
                let (temp, pct) = from_screen(pointer);
                if !points.iter().any(|p| p.temp_c == temp) {
                    points.push(CurvePoint { temp_c: temp, pct });
                    points.sort_by_key(|p| p.temp_c);
                    changed = true;
                }
            }
        }
    }

    // Build curve polyline & translucent fill under the curve.
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        let mut poly: Vec<Pos2> = Vec::with_capacity(points.len() + 2);
        poly.push(to_screen(temp_min, first.pct as f32));
        for pt in points.iter() {
            poly.push(to_screen(pt.temp_c as f32, pt.pct as f32));
        }
        poly.push(to_screen(temp_max, last.pct as f32));

        // Vertical quad segments for smooth area fill (works for non-convex curves).
        for win in poly.windows(2) {
            let a = win[0];
            let b = win[1];
            let mut mesh = egui::epaint::Mesh::default();
            let top_col = with_alpha(line_color, 46);
            let bot_col = with_alpha(line_color, 4);
            let i0 = mesh.vertices.len() as u32;
            mesh.colored_vertex(a, top_col);
            mesh.colored_vertex(b, top_col);
            mesh.colored_vertex(Pos2::new(b.x, plot.bottom()), bot_col);
            mesh.colored_vertex(Pos2::new(a.x, plot.bottom()), bot_col);
            mesh.add_triangle(i0, i0 + 1, i0 + 2);
            mesh.add_triangle(i0, i0 + 2, i0 + 3);
            painter.add(egui::Shape::mesh(mesh));
        }

        // Glow stroke + crisp primary curve line.
        painter.add(egui::Shape::line(poly.clone(), Stroke::new(5.5, with_alpha(line_color, 42))));
        painter.add(egui::Shape::line(poly, Stroke::new(2.5, line_color)));
    }

    // Live operating crosshair.
    if let Some(live_t) = live_temp_c {
        let live_pct = evaluate_curve(points, live_t);
        let p = to_screen(live_t, live_pct);
        painter.line_segment(
            [Pos2::new(p.x, plot.top()), Pos2::new(p.x, plot.bottom())],
            Stroke::new(1.0, with_alpha(Color32::WHITE, 55)),
        );
        painter.circle_filled(p, 9.0, with_alpha(temp_color(live_t), 55));
        painter.circle_filled(p, 4.5, temp_color(live_t));
    }

    // Control point handles.
    for (i, pt) in points.iter().enumerate() {
        let p = to_screen(pt.temp_c as f32, pt.pct as f32);
        let active = *drag_idx == Some(i) || hovered_idx == Some(i);
        if active {
            painter.circle_filled(p, 11.0, with_alpha(line_color, 60));
        }
        painter.circle_filled(p, if active { 7.0 } else { 5.5 }, BG_CARD);
        painter.circle_stroke(
            p,
            if active { 7.0 } else { 5.5 },
            Stroke::new(2.2, if active { Color32::WHITE } else { line_color }),
        );

        // Floating tooltip badge on active handle.
        if active {
            let label = format!("{}°C  •  {}%", pt.temp_c, pt.pct);
            let tip_pos = Pos2::new(
                p.x.clamp(plot.left() + 44.0, plot.right() - 44.0),
                (p.y - 20.0).max(plot.top() + 10.0),
            );
            let bg = Rect::from_center_size(tip_pos, Vec2::new(82.0, 20.0));
            painter.rect_filled(bg, 5.0, Color32::from_rgb(14, 18, 25));
            painter.rect_stroke(bg, 5.0, Stroke::new(1.0, line_color), egui::StrokeKind::Inside);
            painter.text(
                tip_pos,
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.5),
                Color32::WHITE,
            );
        }
    }

    changed
}

/// Area-filled sparkline with current/peak header readout and glowing tail dot.
pub fn sparkline(
    ui: &mut egui::Ui,
    label: &str,
    values: &[f32],
    color: Color32,
    y_min: f32,
    y_max: f32,
) {
    let desired = Vec2::new(ui.available_width().max(120.0), 74.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 7.0, BG_INSET);
    painter.rect_stroke(rect, 7.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);

    // Subtle mid guide line.
    let pad_top = 22.0;
    let pad_bottom = 8.0;
    let inner_h = (rect.height() - pad_top - pad_bottom).max(10.0);
    let mid_y = rect.bottom() - pad_bottom - inner_h * 0.5;
    painter.line_segment(
        [Pos2::new(rect.left() + 8.0, mid_y), Pos2::new(rect.right() - 8.0, mid_y)],
        Stroke::new(1.0, Color32::from_rgb(24, 30, 40)),
    );

    painter.text(
        Pos2::new(rect.left() + 10.0, rect.top() + 6.0),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(10.5),
        TEXT_MUTED,
    );

    if let Some(last) = values.last() {
        let peak = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.top() + 6.0),
            Align2::RIGHT_TOP,
            format!("Now {last:.0}  •  Peak {peak:.0}"),
            FontId::proportional(10.0),
            color,
        );
    }

    if values.len() < 2 {
        painter.text(
            Pos2::new(rect.center().x, rect.center().y + 6.0),
            Align2::CENTER_CENTER,
            "Collecting telemetry...",
            FontId::proportional(10.5),
            TEXT_SUBTLE,
        );
        return;
    }
    let span = (y_max - y_min).max(1.0);
    let step_x = (rect.width() - 16.0) / ((values.len() - 1) as f32);

    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let norm = ((v - y_min) / span).clamp(0.0, 1.0);
            Pos2::new(
                rect.left() + 8.0 + (i as f32) * step_x,
                rect.bottom() - pad_bottom - norm * inner_h,
            )
        })
        .collect();

    // Soft area fill.
    let base_y = rect.bottom() - pad_bottom;
    for win in pts.windows(2) {
        let mut mesh = egui::epaint::Mesh::default();
        let top_col = with_alpha(color, 44);
        let bot_col = with_alpha(color, 3);
        let i0 = mesh.vertices.len() as u32;
        mesh.colored_vertex(win[0], top_col);
        mesh.colored_vertex(win[1], top_col);
        mesh.colored_vertex(Pos2::new(win[1].x, base_y), bot_col);
        mesh.colored_vertex(Pos2::new(win[0].x, base_y), bot_col);
        mesh.add_triangle(i0, i0 + 1, i0 + 2);
        mesh.add_triangle(i0, i0 + 2, i0 + 3);
        painter.add(egui::Shape::mesh(mesh));
    }

    painter.add(egui::Shape::line(pts.clone(), Stroke::new(2.0, color)));
    if let Some(tip) = pts.last().copied() {
        painter.circle_filled(tip, 5.5, with_alpha(color, 65));
        painter.circle_filled(tip, 2.8, Color32::WHITE);
    }
}

fn evaluate_curve(points: &[CurvePoint], temp_c: f32) -> f32 {
    if points.is_empty() {
        return 0.0;
    }
    if temp_c <= points[0].temp_c as f32 {
        return points[0].pct as f32;
    }
    if let Some(last) = points.last() {
        if temp_c >= last.temp_c as f32 {
            return last.pct as f32;
        }
    }
    for win in points.windows(2) {
        let p0 = &win[0];
        let p1 = &win[1];
        if temp_c >= p0.temp_c as f32 && temp_c <= p1.temp_c as f32 {
            let span = (p1.temp_c as f32 - p0.temp_c as f32).max(1.0);
            let frac = (temp_c - p0.temp_c as f32) / span;
            return p0.pct as f32 + (p1.pct as f32 - p0.pct as f32) * frac;
        }
    }
    points.last().map(|p| p.pct as f32).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_curve_clamping_and_interpolation() {
        let pts = vec![
            CurvePoint { temp_c: 40, pct: 20 },
            CurvePoint { temp_c: 60, pct: 60 },
            CurvePoint { temp_c: 80, pct: 100 },
        ];
        assert_eq!(evaluate_curve(&[], 50.0), 0.0);
        assert_eq!(evaluate_curve(&pts, 25.0), 20.0);
        assert_eq!(evaluate_curve(&pts, 40.0), 20.0);
        assert_eq!(evaluate_curve(&pts, 50.0), 40.0);
        assert_eq!(evaluate_curve(&pts, 70.0), 80.0);
        assert_eq!(evaluate_curve(&pts, 95.0), 100.0);
    }

    #[test]
    fn temp_color_thresholds() {
        assert_eq!(temp_color(55.0), OK_GREEN);
        assert_eq!(temp_color(72.0), WARN_AMBER);
        assert_eq!(temp_color(85.0), ACCENT_RED);
    }
}

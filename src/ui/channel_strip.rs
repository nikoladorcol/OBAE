use crate::dsp::{
    MasterBusSettings, MasterLimiterSettings, ReverbType, TrackCompSettings, TrackEqSettings,
};
use crate::model::{ClipFxSettings, Track, TrackClip};
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::PI;

/// Compact standalone window for a track's 4-Band Broadcast EQ (100 Hz / 600 Hz / 3.5 kHz / 15.0 kHz).
/// Returns `true` if any EQ parameter changed.
pub fn draw_eq_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new(format!("T{} — 4-Band EQ", track_idx + 1))
        .id(egui::Id::new("qep_eq_window"))
        .open(open)
        .resizable(false)
        .default_width(265.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut track.eq.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Reset")
                        .on_hover_text("Reset all 4 bands to 0.0 dB")
                        .clicked()
                    {
                        track.eq = TrackEqSettings {
                            enabled: track.eq.enabled,
                            ..Default::default()
                        };
                        changed = true;
                    }
                    ui.label(
                        RichText::new("4-Band EQ")
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(130, 210, 250)),
                    );
                });
            });

            ui.separator();

            let ptr_dbl =
                ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
            let ptr_pos =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

            for (lbl, freq, val) in [
                ("HIGH", "15.0 kHz", &mut track.eq.high_db),
                ("HI-M", " 3.5 kHz", &mut track.eq.high_mid_db),
                ("LO-M", " 600 Hz ", &mut track.eq.mid_db),
                ("LOW ", " 100 Hz ", &mut track.eq.low_db),
            ] {
                ui.horizontal(|ui| {
                    let lbl_r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(lbl)
                                    .font(FontId::monospace(10.5))
                                    .color(Color32::from_rgb(205, 215, 228))
                                    .strong(),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");
                    ui.label(
                        RichText::new(freq)
                            .font(FontId::monospace(9.0))
                            .color(Color32::from_rgb(125, 138, 155)),
                    );
                    let sl = ui
                        .add(
                            egui::Slider::new(val, -12.0..=12.0)
                                .step_by(0.5)
                                .show_value(false),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");
                    let val_r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{:+5.1} dB", *val))
                                    .font(FontId::monospace(10.0))
                                    .color(if val.abs() > 0.05 {
                                        Color32::from_rgb(130, 220, 255)
                                    } else {
                                        Color32::from_rgb(140, 150, 165)
                                    }),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");

                    let sl_rect_dbl =
                        ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                    if sl.double_clicked()
                        || sl_rect_dbl
                        || lbl_r.double_clicked()
                        || val_r.double_clicked()
                    {
                        *val = 0.0;
                        changed = true;
                    } else if sl.changed() {
                        if !track.eq.enabled && val.abs() > 0.05 {
                            track.eq.enabled = true;
                        }
                        changed = true;
                    }
                });
                ui.add_space(3.0);
            }
        });

    changed
}

/// Compact standalone window for a track's One-Knob Broadcast Compressor
/// (Ratio 1:2.4, Attack 10 ms, Release 200 ms) + live GR meter.
/// Returns `true` if the compressor knob changed.
pub fn draw_comp_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    gr_db: f32,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new(format!("T{} — 1:2.4 Comp", track_idx + 1))
        .id(egui::Id::new("qep_comp_window"))
        .open(open)
        .resizable(false)
        .default_width(185.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut track.comp.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    if track.comp.enabled && track.comp.amount < 0.01 {
                        track.comp.amount = 0.35;
                    }
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("1:{:.1}", TrackCompSettings::RATIO))
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(245, 180, 65)),
                    );
                });
            });
            ui.label(
                RichText::new(format!(
                    "{:.0}ms Att • {:.0}ms Rel",
                    TrackCompSettings::ATTACK_MS,
                    TrackCompSettings::RELEASE_MS
                ))
                .font(FontId::monospace(9.0))
                .color(Color32::from_rgb(145, 158, 175)),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if draw_rotary_one_knob(ui, &mut track.comp.amount) {
                    if track.comp.amount > 0.005 {
                        track.comp.enabled = true;
                    }
                    changed = true;
                }
                ui.add_space(8.0);
                draw_gr_meter(ui, if track.comp.enabled { gr_db } else { 0.0 });
            });
        });

    changed
}

pub struct SlmWindowOutcome {
    pub changed: bool,
    pub bake_clicked: bool,
}

/// Compact floating window for Per-Track Broadcast Field-Recording Soft Limiter (`SLM`).
pub fn draw_slm_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    gr_db: f32,
    open: &mut bool,
) -> SlmWindowOutcome {
    let mut changed = false;
    let mut bake_clicked = false;
    let has_clips = !track.clips.is_empty();

    egui::Window::new(format!("T{} — Soft Limiter (SLM)", track_idx + 1))
        .id(egui::Id::new("obae_slm_window"))
        .open(open)
        .resizable(false)
        .default_width(250.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut track.slm.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Field Voice Tamer")
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(235, 130, 155)),
                    );
                });
            });

            ui.add_space(4.0);

            // One-click Broadcast Rescue Presets
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (label, amt, ceil) in [
                    ("Light", 0.40_f32, -1.0_f32),
                    ("Field Voice", 0.65_f32, -1.0_f32),
                    ("Heavy Rescue", 0.90_f32, -1.5_f32),
                ] {
                    let is_cur = track.slm.enabled && (track.slm.amount - amt).abs() < 0.04;
                    let btn = egui::Button::new(
                        RichText::new(label)
                            .size(10.5)
                            .color(if is_cur {
                                Color32::BLACK
                            } else {
                                Color32::from_rgb(232, 238, 248)
                            })
                            .strong(),
                    )
                    .small()
                    .fill(if is_cur {
                        Color32::from_rgb(235, 95, 130)
                    } else {
                        Color32::from_rgb(41, 48, 61)
                    });
                    if ui.add(btn).clicked() {
                        track.slm.enabled = true;
                        track.slm.amount = amt;
                        track.slm.ceiling_db = ceil;
                        changed = true;
                    }
                }
            });

            ui.add_space(6.0);

            // Amount knob + Live GR meter
            ui.horizontal(|ui| {
                let mut amt = track.slm.amount;
                if draw_rotary_one_knob(ui, &mut amt) {
                    track.slm.amount = amt;
                    if amt > 0.005 {
                        track.slm.enabled = true;
                    }
                    changed = true;
                }
                ui.add_space(10.0);
                draw_gr_meter(ui, if track.slm.enabled { gr_db } else { 0.0 });
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Ceiling")
                            .size(10.5)
                            .color(Color32::from_rgb(175, 188, 206)),
                    );
                    if ui
                        .add(
                            egui::Slider::new(&mut track.slm.ceiling_db, -12.0..=-0.3)
                                .suffix(" dB")
                                .step_by(0.1)
                                .max_decimals(1),
                        )
                        .changed()
                    {
                        track.slm.enabled = true;
                        changed = true;
                    }
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for &c_db in &[-1.0_f32, -3.0, -6.0] {
                            if ui.small_button(format!("{:.0}", c_db)).clicked() {
                                track.slm.ceiling_db = c_db;
                                track.slm.enabled = true;
                                changed = true;
                            }
                        }
                    });
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(3.0);

            let bake_btn = egui::Button::new(
                RichText::new("Bake SLM into Track Audio (Undoable)")
                    .size(11.0)
                    .color(Color32::WHITE)
                    .strong(),
            )
            .fill(Color32::from_rgb(34, 108, 72));
            if ui
                .add_enabled(has_clips, bake_btn)
                .on_hover_text(
                    "Applies Soft Limiter directly to the track's waveform (1 Undo step) so you can see flattened peaks and hit Q to Peak Normalize!",
                )
                .clicked()
            {
                bake_clicked = true;
            }
        });

    SlmWindowOutcome {
        changed,
        bake_clicked,
    }
}

/// Custom rotary broadcast One-Knob widget (`0.0..=1.0`, drag up/down, double-click resets to 0% OFF).
fn draw_rotary_one_knob(ui: &mut Ui, amount: &mut f32) -> bool {
    let mut changed = false;
    let size = Vec2::new(82.0, 94.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());

    if resp.double_clicked() {
        *amount = 0.0;
        changed = true;
    } else if resp.dragged() {
        let dy = -resp.drag_delta().y;
        *amount = (*amount + dy * 0.006).clamp(0.0, 1.0);
        changed = true;
    }

    let p = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + 35.0);
    let radius = 25.0;

    let start_angle = 0.75 * PI;
    let total_sweep = 1.5 * PI;
    let active_sweep = total_sweep * (*amount);

    draw_arc(
        p,
        center,
        radius + 5.0,
        start_angle,
        total_sweep,
        Stroke::new(3.5_f32, Color32::from_rgb(36, 42, 52)),
    );
    if *amount > 0.005 {
        draw_arc(
            p,
            center,
            radius + 5.0,
            start_angle,
            active_sweep,
            Stroke::new(3.5_f32, Color32::from_rgb(245, 170, 40)),
        );
    }

    p.circle_filled(center, radius, Color32::from_rgb(32, 37, 46));
    p.circle_stroke(
        center,
        radius,
        Stroke::new(
            1.5_f32,
            if resp.hovered() || resp.dragged() {
                Color32::from_rgb(245, 195, 80)
            } else {
                Color32::from_rgb(65, 74, 88)
            },
        ),
    );

    let angle = start_angle + active_sweep;
    let inner = Pos2::new(
        center.x + angle.cos() * (radius * 0.35),
        center.y + angle.sin() * (radius * 0.35),
    );
    let outer = Pos2::new(
        center.x + angle.cos() * (radius - 3.0),
        center.y + angle.sin() * (radius - 3.0),
    );
    p.line_segment(
        [inner, outer],
        Stroke::new(
            2.5_f32,
            if *amount > 0.005 {
                Color32::from_rgb(255, 220, 95)
            } else {
                Color32::from_rgb(155, 165, 180)
            },
        ),
    );

    let pct = (*amount * 100.0).round() as i32;
    let lbl = if pct == 0 {
        "OFF".to_string()
    } else {
        format!("{}%", pct)
    };
    p.text(
        Pos2::new(center.x, rect.bottom() - 20.0),
        egui::Align2::CENTER_CENTER,
        lbl,
        FontId::monospace(11.5),
        if pct > 0 {
            Color32::from_rgb(250, 200, 75)
        } else {
            Color32::from_rgb(130, 140, 155)
        },
    );

    let thr_lbl = if pct == 0 {
        "Bypass".to_string()
    } else {
        format!("Thr {:.0} dB", -36.0 * (*amount))
    };
    p.text(
        Pos2::new(center.x, rect.bottom() - 6.0),
        egui::Align2::CENTER_CENTER,
        thr_lbl,
        FontId::monospace(9.0),
        Color32::from_rgb(135, 148, 165),
    );

    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }

    changed
}

fn draw_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    sweep: f32,
    stroke: Stroke,
) {
    let steps = 32;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start_angle + sweep * (i as f32 / steps as f32);
        pts.push(Pos2::new(
            center.x + a.cos() * radius,
            center.y + a.sin() * radius,
        ));
    }
    painter.add(Shape::line(pts, stroke));
}

fn draw_gr_meter(ui: &mut Ui, gr_db: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 94.0), Sense::hover());
    let p = ui.painter();

    p.text(
        Pos2::new(rect.center().x, rect.top() + 6.0),
        egui::Align2::CENTER_CENTER,
        "GR",
        FontId::monospace(9.0),
        Color32::from_rgb(235, 160, 55),
    );

    let bar = Rect::from_min_max(
        Pos2::new(rect.left() + 13.0, rect.top() + 15.0),
        Pos2::new(rect.left() + 25.0, rect.bottom() - 18.0),
    );
    p.rect_filled(bar, Rounding::same(2.0), Color32::from_rgb(22, 26, 32));
    p.rect_stroke(
        bar,
        Rounding::same(2.0),
        Stroke::new(0.75_f32, Color32::from_rgb(44, 50, 62)),
    );

    let frac = (gr_db / 15.0).clamp(0.0, 1.0);
    if frac > 0.01 {
        let h = bar.height() * frac;
        let fill = Rect::from_min_max(bar.min, Pos2::new(bar.max.x, bar.top() + h));
        p.rect_filled(fill, Rounding::ZERO, Color32::from_rgb(240, 145, 35));
    }

    let txt = if gr_db < 0.1 {
        "0.0".to_string()
    } else {
        format!("-{:.1}", gr_db)
    };
    p.text(
        Pos2::new(rect.center().x, rect.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        txt,
        FontId::monospace(9.0),
        if gr_db >= 0.5 {
            Color32::from_rgb(250, 185, 65)
        } else {
            Color32::from_rgb(125, 135, 150)
        },
    );
}

/// Compact standalone window for the Stereo Out (Master Bus) 4-Band Broadcast EQ.
pub fn draw_master_eq_window(
    ctx: &egui::Context,
    master: &mut MasterBusSettings,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new("STEREO OUT — 4-Band EQ")
        .id(egui::Id::new("obae_master_eq_window"))
        .open(open)
        .resizable(false)
        .default_width(265.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("MASTER 4-BAND EQ")
                        .font(FontId::monospace(10.5))
                        .color(Color32::from_rgb(130, 210, 250))
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Reset")
                        .on_hover_text("Reset all 4 bands to 0.0 dB")
                        .clicked()
                    {
                        master.eq = TrackEqSettings {
                            enabled: master.eq.enabled,
                            ..Default::default()
                        };
                        changed = true;
                    }
                    let on_btn = egui::Button::new(
                        RichText::new(if master.eq.enabled { "ON" } else { "BYP" })
                            .font(FontId::monospace(10.0))
                            .color(if master.eq.enabled {
                                Color32::BLACK
                            } else {
                                Color32::from_rgb(165, 175, 190)
                            })
                            .strong(),
                    )
                    .small()
                    .fill(if master.eq.enabled {
                        Color32::from_rgb(65, 195, 245)
                    } else {
                        Color32::from_rgb(34, 38, 46)
                    });
                    if ui.add(on_btn).clicked() {
                        master.eq.enabled = !master.eq.enabled;
                        changed = true;
                    }
                });
            });

            ui.separator();

            let ptr_dbl =
                ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
            let ptr_pos =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

            for (lbl, freq, val) in [
                ("HIGH", "15.0 kHz", &mut master.eq.high_db),
                ("HI-M", " 3.5 kHz", &mut master.eq.high_mid_db),
                ("LO-M", " 600 Hz ", &mut master.eq.mid_db),
                ("LOW ", " 100 Hz ", &mut master.eq.low_db),
            ] {
                ui.horizontal(|ui| {
                    let lbl_r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(lbl)
                                    .font(FontId::monospace(10.5))
                                    .color(Color32::from_rgb(205, 215, 228))
                                    .strong(),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");
                    ui.label(
                        RichText::new(freq)
                            .font(FontId::monospace(9.0))
                            .color(Color32::from_rgb(125, 138, 155)),
                    );
                    let sl = ui
                        .add(
                            egui::Slider::new(val, -12.0..=12.0)
                                .step_by(0.5)
                                .show_value(false),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");
                    let val_r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{:+5.1} dB", *val))
                                    .font(FontId::monospace(10.0))
                                    .color(if val.abs() > 0.05 {
                                        Color32::from_rgb(130, 220, 255)
                                    } else {
                                        Color32::from_rgb(140, 150, 165)
                                    }),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Double-click to reset band to 0.0 dB");

                    let sl_rect_dbl =
                        ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                    if sl.double_clicked()
                        || sl_rect_dbl
                        || lbl_r.double_clicked()
                        || val_r.double_clicked()
                    {
                        *val = 0.0;
                        changed = true;
                    } else if sl.changed() {
                        if !master.eq.enabled && val.abs() > 0.05 {
                            master.eq.enabled = true;
                        }
                        changed = true;
                    }
                });
                ui.add_space(3.0);
            }
        });

    changed
}

/// Compact standalone window for the Stereo Out (Master Bus) One-Knob 1:2.4 Compressor.
pub fn draw_master_comp_window(
    ctx: &egui::Context,
    master: &mut MasterBusSettings,
    gr_db: f32,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new("STEREO OUT — 1:2.4 Comp")
        .id(egui::Id::new("obae_master_comp_window"))
        .open(open)
        .resizable(false)
        .default_width(185.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut master.comp.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    if master.comp.enabled && master.comp.amount < 0.01 {
                        master.comp.amount = 0.35;
                    }
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("MASTER 1:{:.1}", TrackCompSettings::RATIO))
                            .font(FontId::monospace(9.0))
                            .color(Color32::from_rgb(245, 180, 65)),
                    );
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if draw_rotary_one_knob(ui, &mut master.comp.amount) {
                    if master.comp.amount > 0.005 {
                        master.comp.enabled = true;
                    }
                    changed = true;
                }
                ui.add_space(8.0);
                draw_gr_meter(ui, if master.comp.enabled { gr_db } else { 0.0 });
            });
        });

    changed
}

/// Compact standalone window for the Stereo Out (Master Bus) Broadcast Brickwall Peak Limiter.
pub fn draw_master_limiter_window(
    ctx: &egui::Context,
    master: &mut MasterBusSettings,
    lim_gr_db: f32,
    open: &mut bool,
) -> bool {
    let mut changed = false;
    let lim = &mut master.limiter;

    egui::Window::new("STEREO OUT — Broadcast Limiter")
        .id(egui::Id::new("obae_master_limiter_window"))
        .open(open)
        .resizable(false)
        .default_width(270.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("BRICKWALL LIMITER")
                        .font(FontId::monospace(10.5))
                        .color(Color32::from_rgb(255, 125, 115))
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Reset")
                        .on_hover_text("Reset Drive=0dB, Ceiling=-1.0dB, Release=80ms")
                        .clicked()
                    {
                        *lim = MasterLimiterSettings {
                            enabled: lim.enabled,
                            ..Default::default()
                        };
                        changed = true;
                    }
                    let on_btn = egui::Button::new(
                        RichText::new(if lim.enabled { "ON" } else { "BYP" })
                            .font(FontId::monospace(10.0))
                            .color(if lim.enabled {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(165, 175, 190)
                            })
                            .strong(),
                    )
                    .small()
                    .fill(if lim.enabled {
                        Color32::from_rgb(215, 48, 48)
                    } else {
                        Color32::from_rgb(34, 38, 46)
                    });
                    if ui.add(on_btn).clicked() {
                        lim.enabled = !lim.enabled;
                        changed = true;
                    }
                });
            });

            ui.separator();

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    // 1. Input Drive (0 .. +18 dB)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("DRIVE  ")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.drive_db, 0.0..=18.0)
                                .step_by(0.5)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.drive_db = 0.0;
                            changed = true;
                        } else if sl.changed() {
                            if !lim.enabled && lim.drive_db > 0.05 {
                                lim.enabled = true;
                            }
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("+{:4.1} dB", lim.drive_db))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(255, 195, 120)),
                        );
                    });

                    ui.add_space(4.0);

                    // 2. Output Ceiling (-12 .. 0 dBFS)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("CEILING")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.ceiling_db, -12.0..=0.0)
                                .step_by(0.1)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.ceiling_db = -1.0;
                            changed = true;
                        } else if sl.changed() {
                            if !lim.enabled {
                                lim.enabled = true;
                            }
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:5.1} dB", lim.ceiling_db))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(255, 125, 115)),
                        );
                    });

                    ui.add_space(4.0);

                    // 3. Release (10 .. 500 ms)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("RELEASE")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.release_ms, 10.0..=500.0)
                                .step_by(5.0)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.release_ms = 80.0;
                            changed = true;
                        } else if sl.changed() {
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:4.0} ms", lim.release_ms))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(170, 185, 205)),
                        );
                    });

                    ui.add_space(5.0);

                    // Quick broadcast ceiling presets (-1 dB, -3 dB, -9 dB)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            RichText::new("Preset:")
                                .font(FontId::monospace(9.5))
                                .color(Color32::from_rgb(135, 148, 168)),
                        );
                        for (lbl, ceil) in [("-1 dB", -1.0_f32), ("-3 dB", -3.0), ("-9 dB", -9.0)]
                        {
                            let active = (lim.ceiling_db - ceil).abs() < 0.05 && lim.enabled;
                            let btn = egui::Button::new(lbl).small().fill(if active {
                                Color32::from_rgb(185, 52, 48)
                            } else {
                                Color32::from_rgb(36, 42, 52)
                            });
                            if ui.add(btn).clicked() {
                                lim.ceiling_db = ceil;
                                lim.enabled = true;
                                changed = true;
                            }
                        }
                    });
                });

                ui.add_space(6.0);
                draw_gr_meter(ui, lim_gr_db);
            });
        });

    changed
}

/// Compact floating studio window for Per-Track Brickwall Limiter (`LIM`).
pub fn draw_track_limiter_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    lim_gr_db: f32,
    open: &mut bool,
) -> bool {
    let mut changed = false;
    let lim = &mut track.limiter;

    egui::Window::new(format!("T{} — Limiter (LIM)", track_idx + 1))
        .id(egui::Id::new("obae_track_lim_window"))
        .open(open)
        .resizable(false)
        .default_width(270.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut lim.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Reset")
                        .on_hover_text("Reset Drive=0dB, Ceiling=-1.0dB, Release=80ms")
                        .clicked()
                    {
                        *lim = MasterLimiterSettings {
                            enabled: lim.enabled,
                            ..Default::default()
                        };
                        changed = true;
                    }
                    ui.label(
                        RichText::new("BRICKWALL LIM")
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(255, 125, 115)),
                    );
                });
            });

            ui.separator();

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("DRIVE  ")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.drive_db, 0.0..=18.0)
                                .step_by(0.5)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.drive_db = 0.0;
                            changed = true;
                        } else if sl.changed() {
                            if !lim.enabled && lim.drive_db > 0.05 {
                                lim.enabled = true;
                            }
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("+{:4.1} dB", lim.drive_db))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(255, 195, 120)),
                        );
                    });

                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("CEILING")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.ceiling_db, -12.0..=0.0)
                                .step_by(0.1)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.ceiling_db = -1.0;
                            changed = true;
                        } else if sl.changed() {
                            if !lim.enabled {
                                lim.enabled = true;
                            }
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:5.1} dB", lim.ceiling_db))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(255, 125, 115)),
                        );
                    });

                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("RELEASE")
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(205, 215, 228))
                                .strong(),
                        );
                        let sl = ui.add(
                            egui::Slider::new(&mut lim.release_ms, 10.0..=500.0)
                                .step_by(5.0)
                                .show_value(false),
                        );
                        if sl.double_clicked() {
                            lim.release_ms = 80.0;
                            changed = true;
                        } else if sl.changed() {
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:4.0} ms", lim.release_ms))
                                .font(FontId::monospace(10.0))
                                .color(Color32::from_rgb(170, 185, 205)),
                        );
                    });

                    ui.add_space(5.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            RichText::new("Preset:")
                                .font(FontId::monospace(9.5))
                                .color(Color32::from_rgb(135, 148, 168)),
                        );
                        for (lbl, ceil) in [("-1 dB", -1.0_f32), ("-3 dB", -3.0), ("-9 dB", -9.0)]
                        {
                            let active = (lim.ceiling_db - ceil).abs() < 0.05 && lim.enabled;
                            let btn = egui::Button::new(lbl).small().fill(if active {
                                Color32::from_rgb(185, 52, 48)
                            } else {
                                Color32::from_rgb(36, 42, 52)
                            });
                            if ui.add(btn).clicked() {
                                lim.ceiling_db = ceil;
                                lim.enabled = true;
                                changed = true;
                            }
                        }
                    });
                });

                ui.add_space(6.0);
                draw_gr_meter(ui, if lim.enabled { lim_gr_db } else { 0.0 });
            });
        });

    changed
}

/// Compact floating studio window for Per-Track Stereo Reverb (`RVB`):
/// Controls: Short / Long type, Wet/Dry rotary knob, and Reverb Time (seconds).
pub fn draw_reverb_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new(format!("T{} — Reverb (RVB)", track_idx + 1))
        .id(egui::Id::new("obae_rvb_window"))
        .open(open)
        .resizable(false)
        .default_width(252.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut track.reverb.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Stereo Reverb")
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(185, 145, 255)),
                    );
                });
            });

            ui.add_space(6.0);

            // Type selector: Short / Long
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Type:")
                        .size(11.0)
                        .color(Color32::from_rgb(185, 198, 215)),
                );
                for (rtype, lbl, default_t) in [
                    (ReverbType::Short, "Short", 0.9_f32),
                    (ReverbType::Long, "Long", 2.6_f32),
                ] {
                    let is_cur = track.reverb.reverb_type == rtype;
                    let btn = egui::Button::new(
                        RichText::new(lbl)
                            .size(11.0)
                            .color(if is_cur {
                                Color32::BLACK
                            } else {
                                Color32::from_rgb(232, 238, 248)
                            })
                            .strong(),
                    )
                    .fill(if is_cur {
                        Color32::from_rgb(172, 128, 255)
                    } else {
                        Color32::from_rgb(41, 48, 61)
                    })
                    .min_size(Vec2::new(68.0, 22.0));
                    if ui.add(btn).clicked() {
                        if track.reverb.reverb_type != rtype {
                            track.reverb.reverb_type = rtype;
                            track.reverb.reverb_time_secs = default_t;
                        }
                        track.reverb.enabled = true;
                        changed = true;
                    }
                }
            });

            ui.add_space(8.0);

            // Wet/Dry Rotary Knob + Reverb Time slider
            ui.horizontal(|ui| {
                let mut mix = track.reverb.mix;
                if draw_rotary_wet_dry_knob(
                    ui,
                    &mut mix,
                    Color32::from_rgb(172, 128, 255),
                    "WET / DRY",
                ) {
                    track.reverb.mix = mix;
                    if mix > 0.005 {
                        track.reverb.enabled = true;
                    }
                    changed = true;
                }

                ui.add_space(10.0);

                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("Reverb Time")
                            .size(11.0)
                            .color(Color32::from_rgb(190, 202, 220))
                            .strong(),
                    );
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut track.reverb.reverb_time_secs, 0.2..=6.0)
                                .suffix(" s")
                                .step_by(0.05)
                                .max_decimals(2),
                        )
                        .changed()
                    {
                        track.reverb.enabled = true;
                        changed = true;
                    }
                });
            });
        });

    changed
}

/// Compact floating studio window for Per-Track Stereo Delay (`DLY`):
/// Controls: Wet/Dry rotary knob and Delay Time (ms) only.
pub fn draw_delay_window(
    ctx: &egui::Context,
    track: &mut Track,
    track_idx: usize,
    open: &mut bool,
) -> bool {
    let mut changed = false;

    egui::Window::new(format!("T{} — Delay (DLY)", track_idx + 1))
        .id(egui::Id::new("obae_dly_window"))
        .open(open)
        .resizable(false)
        .default_width(252.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut track.delay.enabled, RichText::new("Active").strong())
                    .changed()
                {
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Stereo Delay")
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(72, 222, 205)),
                    );
                });
            });

            ui.add_space(8.0);

            // Wet/Dry Rotary Knob + Delay Time slider
            ui.horizontal(|ui| {
                let mut mix = track.delay.mix;
                if draw_rotary_wet_dry_knob(
                    ui,
                    &mut mix,
                    Color32::from_rgb(56, 214, 196),
                    "WET / DRY",
                ) {
                    track.delay.mix = mix;
                    if mix > 0.005 {
                        track.delay.enabled = true;
                    }
                    changed = true;
                }

                ui.add_space(10.0);

                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("Delay Time")
                            .size(11.0)
                            .color(Color32::from_rgb(190, 202, 220))
                            .strong(),
                    );
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut track.delay.time_ms, 20.0..=1500.0)
                                .suffix(" ms")
                                .step_by(5.0)
                                .max_decimals(0),
                        )
                        .changed()
                    {
                        track.delay.enabled = true;
                        changed = true;
                    }
                });
            });
        });

    changed
}

/// Custom rotary studio Wet/Dry mix knob (`0.0..=1.0`, drag up/down, double-click resets to 25%).
fn draw_rotary_wet_dry_knob(
    ui: &mut Ui,
    mix: &mut f32,
    accent: Color32,
    caption: &str,
) -> bool {
    let mut changed = false;
    let size = Vec2::new(82.0, 94.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());

    if resp.double_clicked() {
        *mix = 0.25;
        changed = true;
    } else if resp.dragged() {
        let dy = -resp.drag_delta().y;
        let fine = ui.input(|i| i.modifiers.shift);
        let sens = if fine { 0.001 } else { 0.003 };
        *mix = (*mix + dy * sens).clamp(0.0, 1.0);
        changed = true;
    }

    let p = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + 34.0);
    let radius = 24.0;

    let start_angle = 0.75 * PI;
    let total_sweep = 1.5 * PI;
    let active_sweep = total_sweep * (*mix);

    draw_arc(
        p,
        center,
        radius + 5.0,
        start_angle,
        total_sweep,
        Stroke::new(3.5_f32, Color32::from_rgb(36, 42, 52)),
    );
    if *mix > 0.005 {
        draw_arc(
            p,
            center,
            radius + 5.0,
            start_angle,
            active_sweep,
            Stroke::new(3.5_f32, accent),
        );
    }

    p.circle_filled(center, radius, Color32::from_rgb(32, 37, 46));
    p.circle_stroke(
        center,
        radius,
        Stroke::new(
            1.5_f32,
            if resp.hovered() || resp.dragged() {
                accent
            } else {
                Color32::from_rgb(65, 74, 88)
            },
        ),
    );

    let angle = start_angle + active_sweep;
    let inner = Pos2::new(
        center.x + angle.cos() * (radius * 0.35),
        center.y + angle.sin() * (radius * 0.35),
    );
    let outer = Pos2::new(
        center.x + angle.cos() * (radius - 3.0),
        center.y + angle.sin() * (radius - 3.0),
    );
    p.line_segment(
        [inner, outer],
        Stroke::new(
            2.5_f32,
            if *mix > 0.005 {
                accent
            } else {
                Color32::from_rgb(155, 165, 180)
            },
        ),
    );

    let pct = (*mix * 100.0).round() as i32;
    let lbl = if pct == 0 {
        "DRY".to_string()
    } else if pct == 100 {
        "100% WET".to_string()
    } else {
        format!("{}% WET", pct)
    };
    p.text(
        Pos2::new(center.x, rect.bottom() - 21.0),
        egui::Align2::CENTER_CENTER,
        lbl,
        FontId::monospace(10.5),
        if pct > 0 {
            accent
        } else {
            Color32::from_rgb(145, 155, 170)
        },
    );
    p.text(
        Pos2::new(center.x, rect.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        caption,
        FontId::monospace(8.5),
        Color32::from_rgb(155, 168, 185),
    );

    changed
}

/// Compact floating studio window for Clip-Based Processing (`FX` button in clip header):
/// Per-clip Pan, 4-Band EQ, 1:2.4 Compressor, Stereo Delay (DLY), and Stereo Reverb (RVB).
pub fn draw_clip_fx_window(
    ctx: &egui::Context,
    clip: &mut TrackClip,
    track_idx: usize,
    open: &mut bool,
) -> bool {
    let mut changed = false;
    let fx = &mut clip.fx;

    egui::Window::new(format!("Clip FX — T{}: {}", track_idx + 1, clip.name))
        .id(egui::Id::new("tinydaw_clip_fx_window"))
        .open(open)
        .resizable(false)
        .default_width(310.0)
        .show(ctx, |ui| {
            let ptr_dbl =
                ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
            let ptr_pos =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

            // Header bar with Active status badge & Reset All button
            ui.horizontal(|ui| {
                let active = fx.is_active();
                let mut master_on = fx.enabled;
                if ui
                    .checkbox(
                        &mut master_on,
                        RichText::new(if active {
                            "● Active"
                        } else if !fx.enabled && fx.has_any_configured() {
                            "○ Bypassed"
                        } else {
                            "○ Inactive"
                        })
                        .font(FontId::monospace(10.0))
                        .color(if active {
                            Color32::from_rgb(245, 185, 65)
                        } else {
                            Color32::from_rgb(145, 155, 170)
                        })
                        .strong(),
                    )
                    .on_hover_text("Master Clip FX On/Off (right-click the FX badge on the clip to toggle)")
                    .changed()
                {
                    fx.enabled = master_on;
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Reset All")
                        .on_hover_text("Reset all Clip FX (Pan, EQ, CMP, DLY, RVB)")
                        .clicked()
                    {
                        *fx = ClipFxSettings::default();
                        changed = true;
                    }
                });
            });

            ui.separator();

            // 1. Clip PAN (-1.0 .. 0.0 .. +1.0)
            ui.horizontal(|ui| {
                let pan_lbl = ui
                    .add(
                        egui::Label::new(
                            RichText::new("PAN ")
                                .font(FontId::monospace(10.5))
                                .color(Color32::from_rgb(130, 215, 255))
                                .strong(),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text("Double-click to reset Clip Pan to Center (0)");
                let pan_before = fx.pan;
                let sl = ui
                    .add(
                        egui::Slider::new(&mut fx.pan, -1.0..=1.0)
                            .step_by(0.01)
                            .show_value(false),
                    )
                    .on_hover_text("Clip Pan L / R (double-click to reset to Center)");
                let pan_pct = (fx.pan * 100.0).round() as i32;
                let pan_txt = if pan_pct.abs() < 2 {
                    "  C ".to_string()
                } else if pan_pct < 0 {
                    format!("L{:>3}", -pan_pct)
                } else {
                    format!("R{:>3}", pan_pct)
                };
                let pan_val = ui
                    .add(
                        egui::Label::new(
                            RichText::new(pan_txt)
                                .font(FontId::monospace(10.0))
                                .color(if pan_pct.abs() < 2 {
                                    Color32::from_rgb(160, 175, 195)
                                } else {
                                    Color32::from_rgb(130, 215, 255)
                                }),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text("Double-click to reset Clip Pan to Center (0)");
                let sl_dbl = ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                if sl.double_clicked()
                    || sl_dbl
                    || pan_lbl.double_clicked()
                    || pan_val.double_clicked()
                {
                    fx.pan = 0.0;
                    changed = true;
                } else if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.pan - pan_before).abs() > 1e-4 {
                    if fx.pan.abs() < 0.03 {
                        fx.pan = 0.0;
                    } else {
                        fx.enabled = true;
                    }
                    changed = true;
                }
            });

            ui.separator();

            // 2. Clip 4-Band EQ
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut fx.eq.enabled,
                        RichText::new("EQ (4-Band)")
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgb(110, 210, 255))
                            .strong(),
                    )
                    .changed()
                {
                    if fx.eq.enabled {
                        fx.enabled = true;
                    }
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Flat").clicked() {
                        fx.eq = TrackEqSettings {
                            enabled: fx.eq.enabled,
                            ..Default::default()
                        };
                        changed = true;
                    }
                });
            });
            for (lbl, freq, val) in [
                ("HIGH", "15.0k", &mut fx.eq.high_db),
                ("HI-M", " 3.5k", &mut fx.eq.high_mid_db),
                ("LO-M", " 600 ", &mut fx.eq.mid_db),
                ("LOW ", " 100 ", &mut fx.eq.low_db),
            ] {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} {}", lbl, freq))
                            .font(FontId::monospace(9.5))
                            .color(Color32::from_rgb(175, 190, 210)),
                    );
                    let before = *val;
                    let sl = ui.add(
                        egui::Slider::new(val, -12.0..=12.0)
                            .step_by(0.5)
                            .show_value(false),
                    );
                    let sl_dbl = ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                    if sl.double_clicked() || sl_dbl {
                        *val = 0.0;
                        changed = true;
                    } else if sl.changed() && (sl.dragged() || sl.has_focus()) && (*val - before).abs() > 1e-4 {
                        if !fx.eq.enabled && val.abs() > 0.05 {
                            fx.eq.enabled = true;
                            fx.enabled = true;
                        }
                        changed = true;
                    }
                    ui.label(
                        RichText::new(format!("{:+5.1} dB", *val))
                            .font(FontId::monospace(9.5))
                            .color(if val.abs() > 0.05 {
                                Color32::from_rgb(130, 220, 255)
                            } else {
                                Color32::from_rgb(140, 150, 165)
                            }),
                    );
                });
            }

            ui.separator();

            // 3. Clip One-Knob Compressor (CMP)
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut fx.comp.enabled,
                        RichText::new("CMP (1:2.4)")
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgb(245, 180, 65))
                            .strong(),
                    )
                    .changed()
                {
                    if fx.comp.enabled {
                        fx.enabled = true;
                        if fx.comp.amount < 0.01 {
                            fx.comp.amount = 0.35;
                        }
                    }
                    changed = true;
                }
                let cmp_before = fx.comp.amount;
                let sl = ui.add(
                    egui::Slider::new(&mut fx.comp.amount, 0.0..=1.0)
                        .step_by(0.01)
                        .show_value(false),
                );
                let sl_dbl = ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                if sl.double_clicked() || sl_dbl {
                    fx.comp.amount = 0.0;
                    changed = true;
                } else if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.comp.amount - cmp_before).abs() > 1e-4 {
                    if fx.comp.amount > 0.01 {
                        fx.comp.enabled = true;
                        fx.enabled = true;
                    }
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("{:>3.0}%", fx.comp.amount * 100.0))
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(245, 200, 110)),
                );
            });

            ui.separator();

            // 4. Clip Stereo Delay (DLY)
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut fx.delay.enabled,
                        RichText::new("DLY (Delay)")
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgb(95, 225, 205))
                            .strong(),
                    )
                    .changed()
                {
                    if fx.delay.enabled {
                        fx.enabled = true;
                        if fx.delay.mix < 0.01 {
                            fx.delay.mix = 0.25;
                        }
                    }
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Mix ")
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(175, 190, 210)),
                );
                let dly_mix_before = fx.delay.mix;
                let sl = ui.add(
                    egui::Slider::new(&mut fx.delay.mix, 0.0..=1.0)
                        .step_by(0.01)
                        .show_value(false),
                );
                if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.delay.mix - dly_mix_before).abs() > 1e-4 {
                    if fx.delay.mix > 0.01 {
                        fx.delay.enabled = true;
                        fx.enabled = true;
                    }
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("{:>3.0}%", fx.delay.mix * 100.0))
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(130, 235, 215)),
                );
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Time")
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(175, 190, 210)),
                );
                let dly_time_before = fx.delay.time_ms;
                let sl = ui.add(
                    egui::Slider::new(&mut fx.delay.time_ms, 20.0..=1500.0)
                        .step_by(5.0)
                        .show_value(false),
                );
                if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.delay.time_ms - dly_time_before).abs() > 1e-3 {
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("{:>4.0}ms", fx.delay.time_ms))
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(130, 235, 215)),
                );
            });

            ui.separator();

            // 5. Clip Stereo Reverb (RVB)
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut fx.reverb.enabled,
                        RichText::new("RVB (Reverb)")
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgb(185, 145, 255))
                            .strong(),
                    )
                    .changed()
                {
                    if fx.reverb.enabled {
                        fx.enabled = true;
                        if fx.reverb.mix < 0.01 {
                            fx.reverb.mix = 0.25;
                        }
                    }
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (rt, lbl) in [(ReverbType::Long, "Long"), (ReverbType::Short, "Short")] {
                        let sel = fx.reverb.reverb_type == rt;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(lbl)
                                        .font(FontId::monospace(9.0))
                                        .color(if sel { Color32::BLACK } else { Color32::from_rgb(190, 200, 215) })
                                        .strong(),
                                )
                                .fill(if sel {
                                    Color32::from_rgb(178, 138, 255)
                                } else {
                                    Color32::from_rgb(36, 42, 52)
                                })
                                .small(),
                            )
                            .clicked()
                        {
                            fx.reverb.reverb_type = rt;
                            fx.reverb.enabled = true;
                            fx.enabled = true;
                            changed = true;
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Mix ")
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(175, 190, 210)),
                );
                let rvb_mix_before = fx.reverb.mix;
                let sl = ui.add(
                    egui::Slider::new(&mut fx.reverb.mix, 0.0..=1.0)
                        .step_by(0.01)
                        .show_value(false),
                );
                if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.reverb.mix - rvb_mix_before).abs() > 1e-4 {
                    if fx.reverb.mix > 0.01 {
                        fx.reverb.enabled = true;
                        fx.enabled = true;
                    }
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("{:>3.0}%", fx.reverb.mix * 100.0))
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(200, 165, 255)),
                );
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Time")
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(175, 190, 210)),
                );
                let rvb_time_before = fx.reverb.reverb_time_secs;
                let sl = ui.add(
                    egui::Slider::new(&mut fx.reverb.reverb_time_secs, 0.2..=6.0)
                        .step_by(0.1)
                        .show_value(false),
                );
                if sl.changed() && (sl.dragged() || sl.has_focus()) && (fx.reverb.reverb_time_secs - rvb_time_before).abs() > 1e-3 {
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("{:>4.1} s", fx.reverb.reverb_time_secs))
                        .font(FontId::monospace(9.5))
                        .color(Color32::from_rgb(200, 165, 255)),
                );
            });
        });

    changed
}

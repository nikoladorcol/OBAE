use crate::audio::TransportStatus;
use crate::model::{format_timecode_parts, linear_to_db, MIN_DB};
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, Stroke, Ui, Vec2};

/// Render HH:MM:SS large + cc (hundredths, no dot, top-aligned superscript style).
pub fn draw_timecode_label(
    ui: &mut Ui,
    samples: u64,
    sample_rate: u32,
    big_size: f32,
    small_size: f32,
    color: Color32,
) {
    let (hms, cs) = format_timecode_parts(samples, sample_rate);
    let cs_nodot = cs.trim_start_matches('.');
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(
            RichText::new(hms)
                .font(FontId::monospace(big_size))
                .color(color)
                .strong(),
        );
        ui.add_space(2.5);
        ui.label(
            RichText::new(cs_nodot)
                .font(FontId::monospace(small_size))
                .color(color.gamma_multiply(0.88)),
        );
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecArmState {
    Off,
    ArmedNormal,
    ArmedFromMarker,
}

/// Draw the authentic QEP clock cluster:
/// Top row: Yellow START, Green LENGTH, Red END
/// Bottom row: Big PLAYHEAD clock + Transport / Rec-Arm Status badge
pub fn draw_qep_clocks(
    ui: &mut Ui,
    playhead: u64,
    sel_start: u64,
    sel_end: u64,
    sample_rate: u32,
    status: TransportStatus,
    rec_arm: RecArmState,
) {
    // Always display REAL absolute timeline positions for Start & End markers
    let s = sel_start;
    let e = sel_end;
    let len = sel_start.abs_diff(sel_end);

    egui::Frame::none()
        .fill(Color32::from_rgb(8, 10, 14))
        .stroke(Stroke::new(1.25_f32, Color32::from_rgb(64, 76, 96)))
        .rounding(Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(11.0, 6.0))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                // Upper row: Yellow START, Green LENGTH, Red END
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("START")
                                .size(9.0)
                                .color(Color32::from_rgb(230, 195, 65)),
                        );
                        draw_timecode_label(
                            ui,
                            s,
                            sample_rate,
                            13.0,
                            9.5,
                            Color32::from_rgb(245, 210, 75),
                        );
                    });

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("LENGTH")
                                .size(9.0)
                                .color(Color32::from_rgb(95, 215, 130)),
                        );
                        draw_timecode_label(
                            ui,
                            len,
                            sample_rate,
                            13.0,
                            9.5,
                            Color32::from_rgb(105, 230, 145),
                        );
                    });

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("END")
                                .size(9.0)
                                .color(Color32::from_rgb(235, 95, 95)),
                        );
                        draw_timecode_label(
                            ui,
                            e,
                            sample_rate,
                            13.0,
                            9.5,
                            Color32::from_rgb(245, 105, 105),
                        );
                    });
                });

                ui.add_space(3.0);

                // Lower row: Big Playhead Clock + Status Badge
                ui.horizontal(|ui| {
                    draw_timecode_label(
                        ui,
                        playhead,
                        sample_rate,
                        24.0,
                        14.0,
                        Color32::from_rgb(240, 245, 250),
                    );
                    ui.add_space(10.0);

                    let (badge_txt, badge_bg, badge_fg) = match status {
                        TransportStatus::Stopped => match rec_arm {
                            RecArmState::ArmedNormal => (
                                "● REC ARMED",
                                Color32::from_rgb(155, 30, 30),
                                Color32::from_rgb(255, 225, 225),
                            ),
                            RecArmState::ArmedFromMarker => (
                                "● M-REC ARMED",
                                Color32::from_rgb(165, 80, 18),
                                Color32::from_rgb(255, 235, 195),
                            ),
                            RecArmState::Off => (
                                "READY",
                                Color32::from_rgb(35, 40, 48),
                                Color32::from_rgb(160, 170, 185),
                            ),
                        },
                        TransportStatus::Playing => (
                            "▶ PLAY",
                            Color32::from_rgb(22, 85, 48),
                            Color32::from_rgb(140, 255, 175),
                        ),
                        TransportStatus::Paused => (
                            "⏸ PAUSE",
                            Color32::from_rgb(100, 80, 20),
                            Color32::from_rgb(255, 225, 100),
                        ),
                        TransportStatus::RecordingPreRoll => (
                            "● PRE-ROLL",
                            Color32::from_rgb(145, 75, 15),
                            Color32::from_rgb(255, 210, 95),
                        ),
                        TransportStatus::Recording => (
                            "● REC",
                            Color32::from_rgb(205, 25, 30),
                            Color32::WHITE,
                        ),
                        TransportStatus::ClipPreview => (
                            "▶ CLIP",
                            Color32::from_rgb(25, 70, 110),
                            Color32::from_rgb(150, 215, 255),
                        ),
                    };

                    egui::Frame::none()
                        .fill(badge_bg)
                        .rounding(Rounding::same(3.0))
                        .inner_margin(egui::Margin::symmetric(7.0, 3.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(badge_txt)
                                    .font(FontId::monospace(11.0))
                                    .color(badge_fg)
                                    .strong(),
                            );
                        });
                });
            });
        });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeterMode {
    Input,
    Output,
}

/// Exact 4-zone broadcast color matching the vertical PPM bar:
/// Green (< -12 dBFS), Yellow (-12..-9), Dark Orange (-9..-3), Red (>= -3).
pub fn broadcast_meter_color(db: f32) -> Color32 {
    if db <= MIN_DB + 0.5 {
        Color32::from_rgb(48, 105, 72)
    } else if db >= -3.0 {
        Color32::from_rgb(255, 56, 56) // Red >= -3 dB
    } else if db >= -9.0 {
        Color32::from_rgb(245, 122, 22) // Dark Orange -9..-3 dB
    } else if db >= -12.0 {
        Color32::from_rgb(250, 222, 48) // Yellow -12..-9 dB
    } else {
        Color32::from_rgb(52, 228, 116) // Green < -12 dB
    }
}

/// Frame-rate-independent relaxed broadcast PPM ballistics for both
/// the unified vertical stereo bar meter and the 1980s 7-segment LED gain readout.
pub struct BroadcastMeterBallistics {
    pub bar_l_db: f32,
    pub bar_r_db: f32,
    pub hold_l_db: f32,
    pub hold_r_db: f32,
    hold_l_timer: f32,
    hold_r_timer: f32,
    /// Calmed numeric readout shown in the 1980s 7-segment LED box.
    pub led_db: f32,
    led_window_peak_db: f32,
    led_timer: f32,
    last_mode: MeterMode,
}

impl Default for BroadcastMeterBallistics {
    fn default() -> Self {
        Self {
            bar_l_db: MIN_DB,
            bar_r_db: MIN_DB,
            hold_l_db: MIN_DB,
            hold_r_db: MIN_DB,
            hold_l_timer: 0.0,
            hold_r_timer: 0.0,
            led_db: MIN_DB,
            led_window_peak_db: MIN_DB,
            led_timer: 0.0,
            last_mode: MeterMode::Output,
        }
    }
}

impl BroadcastMeterBallistics {
    pub fn update(&mut self, raw_l: f32, raw_r: f32, mode: MeterMode, dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        if mode != self.last_mode {
            self.last_mode = mode;
            self.bar_l_db = MIN_DB;
            self.bar_r_db = MIN_DB;
            self.hold_l_db = MIN_DB;
            self.hold_r_db = MIN_DB;
            self.hold_l_timer = 0.0;
            self.hold_r_timer = 0.0;
            self.led_db = MIN_DB;
            self.led_window_peak_db = MIN_DB;
            self.led_timer = 0.0;
        }

        let in_l_db = linear_to_db(raw_l);
        let in_r_db = linear_to_db(raw_r);

        // Relaxed broadcast PPM ballistics:
        //  - Smooth ~28ms rise (not twitchy millisecond spikes)
        //  - Relaxed 13.5 dB/sec fall rate (easy on the eyes like a studio PPM)
        let attack_alpha = 1.0 - (-dt / 0.028).exp();
        let fall_db = 13.5 * dt;

        let step_ch = |cur: &mut f32, hold: &mut f32, hold_t: &mut f32, target: f32| {
            if target > *cur {
                *cur += (target - *cur) * attack_alpha;
            } else {
                *cur = (*cur - fall_db).max(target).max(MIN_DB);
            }
            if *cur >= *hold {
                *hold = *cur;
                *hold_t = 1.15; // hold peak marker for 1.15s
            } else if *hold_t > 0.0 {
                *hold_t = (*hold_t - dt).max(0.0);
            } else {
                *hold = (*hold - 10.0 * dt).max(*cur).max(MIN_DB);
            }
        };

        step_ch(&mut self.bar_l_db, &mut self.hold_l_db, &mut self.hold_l_timer, in_l_db);
        step_ch(&mut self.bar_r_db, &mut self.hold_r_db, &mut self.hold_r_timer, in_r_db);

        // Calmed 1980s 7-segment LED numeric readout:
        // Collects peak over ~180ms windows & decays gently (~11 dB/s) so digits are crisp & readable!
        let cur_max = self.bar_l_db.max(self.bar_r_db);
        self.led_window_peak_db = self.led_window_peak_db.max(cur_max);
        self.led_timer += dt;

        if cur_max >= -3.0 && cur_max > self.led_db {
            // Instant clip warning if entering red zone
            self.led_db = cur_max;
            self.led_timer = 0.0;
            self.led_window_peak_db = MIN_DB;
        } else if self.led_timer >= 0.18 {
            let target = self.led_window_peak_db;
            if target >= self.led_db {
                self.led_db = target;
            } else {
                self.led_db = (self.led_db - 11.0 * self.led_timer).max(target).max(MIN_DB);
            }
            self.led_timer = 0.0;
            self.led_window_peak_db = MIN_DB;
        }
    }
}

/// Vertical meter upper ceiling in dBFS (extends +6 dB above 0 dBFS to show clipping headroom!).
const METER_MAX_DB: f32 = 6.0;

/// Draw a single unified vertical broadcast PPM / dBFS Level Meter panel
/// placed between the Tracks and the Clip List:
/// - Top: compact dedicated 1980s digital-clock readout box (clean digits only, NO ghost/overlay!)
/// - Below: IN/OUT mode indicator + [ L | R ] bars (-60 .. +6 dBFS) + broadcast scale
pub fn draw_vertical_meter_panel(
    ui: &mut Ui,
    peaks_db: (f32, f32),
    hold_db: (f32, f32),
    led_db: f32,
    mode: MeterMode,
) {
    let avail = ui.available_rect_before_wrap();
    let w = avail.width().max(64.0);
    let h = avail.height().max(200.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(9, 11, 15));

    // 1. Dedicated compact 1980s digital-clock box right between the top toolbar and the meter!
    //    Clean lit digits ONLY (no ghost 88.8 overlay, no glow smear).
    let readout_box = Rect::from_min_max(
        Pos2::new(rect.left() + 3.0, rect.top() + 3.0),
        Pos2::new(rect.right() - 3.0, rect.top() + 26.0),
    );
    draw_compact_retro_led_box(p, readout_box, led_db);

    // Subtle divider between readout box and meter section
    let sep_y = readout_box.bottom() + 3.0;
    p.line_segment(
        [
            Pos2::new(rect.left(), sep_y),
            Pos2::new(rect.right(), sep_y),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(46, 55, 70)),
    );

    // 2. Compact IN / OUT mode pill below the readout box
    let (mode_lbl, mode_bg, mode_fg) = match mode {
        MeterMode::Input => (
            "IN",
            Color32::from_rgb(130, 42, 24),
            Color32::from_rgb(255, 220, 195),
        ),
        MeterMode::Output => (
            "OUT",
            Color32::from_rgb(24, 72, 46),
            Color32::from_rgb(160, 245, 190),
        ),
    };
    let pill_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 6.0, sep_y + 4.0),
        Pos2::new(rect.right() - 6.0, sep_y + 17.0),
    );
    p.rect_filled(pill_rect, Rounding::same(2.5), mode_bg);
    p.text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        mode_lbl,
        FontId::monospace(9.0),
        mode_fg,
    );

    let meter_top = pill_rect.bottom() + 5.0;
    let bot_footer_h = 19.0;
    let meter_bot = rect.bottom() - bot_footer_h;
    let meter_h = (meter_bot - meter_top).max(40.0);

    // Single sleek stereo pair [ L | R ] + clear dBFS scale (-60 .. +6 dB) on the right
    let left_col_x = rect.left() + 6.0;
    let bar_w = 12.0;
    let bar_gap = 3.0;
    let scale_x = left_col_x + bar_w * 2.0 + bar_gap + 15.0;

    // Broadcast standard 4-zone thresholds mapped across [MIN_DB .. METER_MAX_DB] (-60 .. +6 dB):
    //   Green       : -60 .. -12 dBFS
    //   Yellow      : -12 ..  -9 dBFS
    //   Dark Orange :  -9 ..  -3 dBFS
    //   Red         :  -3 ..  +6 dBFS (extends above 0 dBFS to show clipping!)
    let db_to_norm = |db: f32| -> f32 { ((db - MIN_DB) / (METER_MAX_DB - MIN_DB)).clamp(0.0, 1.0) };
    let green_end = db_to_norm(-12.0);
    let yellow_end = db_to_norm(-9.0);
    let orange_end = db_to_norm(-3.0);
    let zero_mark = db_to_norm(0.0);

    let bars = [
        (left_col_x, peaks_db.0, hold_db.0, "L"),
        (left_col_x + bar_w + bar_gap, peaks_db.1, hold_db.1, "R"),
    ];

    for (bx, db, h_db, ch_lbl) in bars {
        let bar_rect = Rect::from_min_max(
            Pos2::new(bx, meter_top),
            Pos2::new(bx + bar_w, meter_bot),
        );
        p.rect_filled(bar_rect, Rounding::same(1.5), Color32::from_rgb(20, 24, 31));
        p.rect_stroke(
            bar_rect,
            Rounding::same(1.5),
            Stroke::new(0.8_f32, Color32::from_rgb(42, 50, 62)),
        );

        let norm = db_to_norm(db);
        if norm > 0.002 {
            // 1) Green: -60 .. -12 dBFS
            let g_f = norm.min(green_end);
            if g_f > 0.0 {
                let y0 = meter_bot - g_f * meter_h;
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(bx + 1.0, y0),
                        Pos2::new(bx + bar_w - 1.0, meter_bot),
                    ),
                    Rounding::ZERO,
                    Color32::from_rgb(42, 200, 95),
                );
            }
            // 2) Yellow: -12 .. -9 dBFS
            if norm > green_end {
                let y_f = norm.min(yellow_end);
                let y_bot = meter_bot - green_end * meter_h;
                let y_top = meter_bot - y_f * meter_h;
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(bx + 1.0, y_top),
                        Pos2::new(bx + bar_w - 1.0, y_bot),
                    ),
                    Rounding::ZERO,
                    Color32::from_rgb(245, 215, 45),
                );
            }
            // 3) Dark Orange: -9 .. -3 dBFS
            if norm > yellow_end {
                let o_f = norm.min(orange_end);
                let y_bot = meter_bot - yellow_end * meter_h;
                let y_top = meter_bot - o_f * meter_h;
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(bx + 1.0, y_top),
                        Pos2::new(bx + bar_w - 1.0, y_bot),
                    ),
                    Rounding::ZERO,
                    Color32::from_rgb(230, 108, 18),
                );
            }
            // 4) Red: -3 .. +6 dBFS (stays red all the way into + clipping territory!)
            if norm > orange_end {
                let y_bot = meter_bot - orange_end * meter_h;
                let y_top = meter_bot - norm * meter_h;
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(bx + 1.0, y_top),
                        Pos2::new(bx + bar_w - 1.0, y_bot),
                    ),
                    Rounding::ZERO,
                    Color32::from_rgb(240, 48, 48),
                );
            }
        }

        // Peak-hold horizontal tick line
        if h_db > MIN_DB + 0.8 {
            let h_norm = db_to_norm(h_db);
            let hy = meter_bot - h_norm * meter_h;
            p.line_segment(
                [Pos2::new(bx + 1.0, hy), Pos2::new(bx + bar_w - 1.0, hy)],
                Stroke::new(2.0_f32, broadcast_meter_color(h_db)),
            );
        }

        // Broadcast threshold hairlines across bars at -12, -9, -3, and crisp 0 dBFS clip line!
        for &(th_frac, th_col, th_w) in &[
            (green_end, Color32::from_rgba_unmultiplied(245, 215, 45, 90), 0.8_f32),
            (yellow_end, Color32::from_rgba_unmultiplied(235, 115, 22, 145), 0.8_f32),
            (orange_end, Color32::from_rgba_unmultiplied(240, 55, 55, 120), 0.8_f32),
            (zero_mark, Color32::from_rgba_unmultiplied(255, 255, 255, 210), 1.2_f32),
        ] {
            let ty = meter_bot - th_frac * meter_h;
            p.line_segment(
                [Pos2::new(bx, ty), Pos2::new(bx + bar_w, ty)],
                Stroke::new(th_w, th_col),
            );
        }

        // L / R label at bottom
        p.text(
            Pos2::new(bx + bar_w * 0.5, rect.bottom() - 9.0),
            egui::Align2::CENTER_CENTER,
            ch_lbl,
            FontId::monospace(9.0),
            Color32::from_rgb(140, 152, 170),
        );
    }

    // Broadcast dBFS scale ticks including +6, +3, 0 (clip), and -9 (broadcast reference)!
    for &tick_db in &[
        6.0_f32, 3.0, 0.0, -3.0, -6.0, -9.0, -12.0, -18.0, -24.0, -36.0, -48.0, -60.0,
    ] {
        let frac = db_to_norm(tick_db);
        let y = meter_bot - frac * meter_h;
        let col = if tick_db > 0.1 {
            Color32::from_rgb(255, 72, 72) // +3 / +6 over-0 clipping marks
        } else if tick_db.abs() < 0.1 {
            Color32::from_rgb(255, 125, 125) // Crisp 0 dBFS boundary
        } else if tick_db >= -3.0 {
            Color32::from_rgb(245, 75, 75)
        } else if (tick_db - (-9.0)).abs() < 0.1 {
            Color32::from_rgb(250, 142, 35) // Prominent -9 dBFS broadcast mark
        } else if tick_db >= -9.0 {
            Color32::from_rgb(235, 122, 42)
        } else if tick_db >= -12.0 {
            Color32::from_rgb(245, 218, 60)
        } else {
            Color32::from_rgb(130, 142, 160)
        };
        let font_sz = if (tick_db - (-9.0)).abs() < 0.1 || tick_db.abs() < 0.1 {
            8.5
        } else {
            7.8
        };
        let label = if tick_db > 0.1 {
            format!("+{}", tick_db as i32)
        } else {
            format!("{}", tick_db as i32)
        };
        p.text(
            Pos2::new(scale_x, y),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::monospace(font_sz),
            col,
        );
    }
}

/// Compact 1980s 7-segment digital-clock readout inside its own crisp box right above the meter.
/// Clean lit characters ONLY — NO ghost unlit segments, NO graphic overlay/glow smear.
/// Color tracks the exact 4 broadcast zones (Green / Yellow / Dark Orange / Red including +dB overs).
fn draw_compact_retro_led_box(p: &egui::Painter, rect: Rect, display_db: f32) {
    let silent = display_db <= MIN_DB + 0.5;
    let lit_col = broadcast_meter_color(display_db);

    p.rect_filled(rect, Rounding::same(3.0), Color32::from_rgb(5, 7, 10));
    p.rect_stroke(
        rect,
        Rounding::same(3.0),
        Stroke::new(1.0_f32, Color32::from_rgb(50, 60, 76)),
    );

    // Format: [sign: '-' | '+' | none] [tens] [ones] [.] [tenths]
    // Examples: "-09.4", "+02.3", "-12.0", "--.-"
    let (sign_ch, d_tens, d_ones, d_tenths) = if silent {
        (Some('-'), Some('-'), Some('-'), Some('-'))
    } else {
        let clamped = display_db.clamp(-59.9, 12.0);
        let abs_tenths = (clamped.abs() * 10.0).round() as u32;
        let tens = (abs_tenths / 100) % 10;
        let ones = (abs_tenths / 10) % 10;
        let tenths = abs_tenths % 10;
        let sign = if clamped > 0.04 {
            Some('+')
        } else if clamped < -0.04 {
            Some('-')
        } else {
            None
        };
        (
            sign,
            char::from_digit(tens, 10),
            char::from_digit(ones, 10),
            char::from_digit(tenths, 10),
        )
    };

    // Compact crisp 7-segment geometry centered vertically inside the ~60x23 box
    let dig_h = 13.0;
    let dig_w = 7.6;
    let seg_t = 1.6;
    let dig_top = rect.center().y - dig_h * 0.5;

    // Total width: sign(6) + gap(3) + d1(7.6) + gap(3.5) + d2(7.6) + dot(4.5) + d3(7.6) = 39.8px
    let total_w = 6.0 + 3.0 + dig_w + 3.5 + dig_w + 5.0 + dig_w;
    let mut x = rect.center().x - total_w * 0.5;

    // Sign ('-' or '+' — only drawn when active, zero ghost overlay!)
    let mid_y = dig_top + dig_h * 0.5;
    if let Some(sc) = sign_ch {
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x, mid_y - seg_t * 0.5), Vec2::new(6.0, seg_t)),
            Rounding::same(0.5),
            lit_col,
        );
        if sc == '+' {
            p.rect_filled(
                Rect::from_min_size(
                    Pos2::new(x + 3.0 - seg_t * 0.5, mid_y - 3.0),
                    Vec2::new(seg_t, 6.0),
                ),
                Rounding::same(0.5),
                lit_col,
            );
        }
    }
    x += 9.0;

    // Tens
    draw_7seg_digit_clean(p, Pos2::new(x, dig_top), dig_w, dig_h, seg_t, d_tens, lit_col);
    x += dig_w + 3.5;

    // Ones
    draw_7seg_digit_clean(p, Pos2::new(x, dig_top), dig_w, dig_h, seg_t, d_ones, lit_col);
    x += dig_w + 2.5;

    // Decimal dot
    if !silent {
        p.circle_filled(Pos2::new(x, dig_top + dig_h - 1.1), 1.15, lit_col);
    }
    x += 2.5;

    // Tenths
    draw_7seg_digit_clean(p, Pos2::new(x, dig_top), dig_w, dig_h, seg_t, d_tenths, lit_col);
}

/// Paint ONLY the lit 1980s 7-segment LED strokes (zero ghost overlay, zero glow smear).
fn draw_7seg_digit_clean(
    p: &egui::Painter,
    pos: Pos2,
    w: f32,
    h: f32,
    t: f32,
    ch: Option<char>,
    lit: Color32,
) {
    // Segment bitmask: a(top)=0, b(tr)=1, c(br)=2, d(bot)=3, e(bl)=4, f(tl)=5, g(mid)=6
    let mask: u8 = match ch {
        Some('0') => 0b0111111,
        Some('1') => 0b0000110,
        Some('2') => 0b1011011,
        Some('3') => 0b1001111,
        Some('4') => 0b1100110,
        Some('5') => 0b1101101,
        Some('6') => 0b1111101,
        Some('7') => 0b0000111,
        Some('8') => 0b1111111,
        Some('9') => 0b1101111,
        Some('-') => 0b1000000,
        _ => 0b0000000,
    };

    let pad = t * 0.5;
    let mid_y = pos.y + h * 0.5;
    let x0 = pos.x;
    let x1 = pos.x + w;
    let y0 = pos.y;
    let y1 = pos.y + h;

    let segs: [Rect; 7] = [
        // a: top horizontal
        Rect::from_min_max(Pos2::new(x0 + pad, y0), Pos2::new(x1 - pad, y0 + t)),
        // b: top-right vertical
        Rect::from_min_max(Pos2::new(x1 - t, y0 + pad), Pos2::new(x1, mid_y - pad * 0.4)),
        // c: bottom-right vertical
        Rect::from_min_max(Pos2::new(x1 - t, mid_y + pad * 0.4), Pos2::new(x1, y1 - pad)),
        // d: bottom horizontal
        Rect::from_min_max(Pos2::new(x0 + pad, y1 - t), Pos2::new(x1 - pad, y1)),
        // e: bottom-left vertical
        Rect::from_min_max(Pos2::new(x0, mid_y + pad * 0.4), Pos2::new(x0 + t, y1 - pad)),
        // f: top-left vertical
        Rect::from_min_max(Pos2::new(x0, y0 + pad), Pos2::new(x0 + t, mid_y - pad * 0.4)),
        // g: middle horizontal
        Rect::from_min_max(
            Pos2::new(x0 + pad, mid_y - t * 0.5),
            Pos2::new(x1 - pad, mid_y + t * 0.5),
        ),
    ];

    for (i, r) in segs.iter().enumerate() {
        if (mask & (1 << i)) != 0 {
            p.rect_filled(*r, Rounding::same(0.5), lit);
        }
    }
}

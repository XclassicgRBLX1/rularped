//! Rularped Smart Performance Settings, Scene-State Cache indicator, and
//! real AI/MCP Usage Dashboard (`Tab::Rularped`).
//!
//! All profiles actually call `rustudio_core::rustudio_settings::set_choice(...)`
//! so every change affects the underlying wgpu renderer, shadows, SSAO, grass,
//! render resolution, mesh detail, and frame-rate limiter. Metrics shown are
//! strictly live measurements (zero fabricated FPS or token numbers).

use egui::{Color32, RichText};
use rustudio_core::rustudio_settings as rs;
use rustudio_engine::theme;

use crate::app::Editor;

const RULARPED_CYAN: Color32 = Color32::from_rgb(0x38, 0xbd, 0xf8);
const RULARPED_VIOLET: Color32 = Color32::from_rgb(0x8b, 0x5c, 0xf6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerfProfile {
    Automatic,
    Low,
    Balanced,
    High,
    Custom,
}

impl PerfProfile {
    pub const ALL: [PerfProfile; 5] = [
        PerfProfile::Automatic,
        PerfProfile::Low,
        PerfProfile::Balanced,
        PerfProfile::High,
        PerfProfile::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PerfProfile::Automatic => "Automatic",
            PerfProfile::Low => "Low",
            PerfProfile::Balanced => "Balanced",
            PerfProfile::High => "High",
            PerfProfile::Custom => "Custom",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            PerfProfile::Automatic => "Adapts quality, shadows, and resolution to detected GPU hardware.",
            PerfProfile::Low => "Maximum FPS & lowest battery/RAM (50% scale, shadows/SSAO/grass off, 60 FPS).",
            PerfProfile::Balanced => "Smooth 60 FPS with reduced shadows, 75%–85% scale, and low grass.",
            PerfProfile::High => "Full 100% resolution, high detail, shadows on, display refresh rate.",
            PerfProfile::Custom => "Your custom combination of rendering, shadow, detail, and FPS controls.",
        }
    }

    /// Infers the active profile from saved `rustudio_settings`.
    pub fn detect() -> Self {
        let q = rs::performance_value("quality");
        let detail = rs::performance_value("detail");
        let res = rs::performance_value("resolution");
        let sh = rs::performance_value("shadows");
        let ssao = rs::performance_value("ssao");
        let grass = rs::performance_value("grass");
        if q == "automatic" {
            return PerfProfile::Automatic;
        }
        if detail == "low" && res == "50" && sh == "off" && ssao == "off" && grass == "off" {
            return PerfProfile::Low;
        }
        if detail == "high" && res == "100" && sh != "off" && grass != "off" {
            return PerfProfile::High;
        }
        if res == "75" || res == "85" || (detail == "medium" && sh == "reduced") {
            return PerfProfile::Balanced;
        }
        PerfProfile::Custom
    }

    /// Applies this profile directly to `rustudio_settings` and flushes to disk.
    pub fn apply(self) {
        let q_def = rs::choice_default("quality").unwrap_or("automatic");
        let d_def = rs::choice_default("detail").unwrap_or("high");
        let r_def = rs::choice_default("resolution").unwrap_or("100");
        let sh_def = rs::choice_default("shadows").unwrap_or("full");
        let ssao_def = rs::choice_default("ssao").unwrap_or("on");
        let gr_def = rs::choice_default("grass").unwrap_or("full");
        match self {
            PerfProfile::Automatic => {
                rs::set_choice("quality", "automatic", q_def);
                rs::set_choice("detail", d_def, d_def);
                rs::set_choice("resolution", r_def, r_def);
                rs::set_choice("shadows", sh_def, sh_def);
                rs::set_choice("ssao", ssao_def, ssao_def);
                rs::set_choice("grass", gr_def, gr_def);
                rs::set_choice("fps", "display", "display");
            }
            PerfProfile::Low => {
                rs::set_choice("quality", "manual", q_def);
                rs::set_choice("detail", "low", d_def);
                rs::set_choice("resolution", "50", r_def);
                rs::set_choice("shadows", "off", sh_def);
                rs::set_choice("ssao", "off", ssao_def);
                rs::set_choice("grass", "off", gr_def);
                rs::set_choice("fps", "60", "display");
            }
            PerfProfile::Balanced => {
                rs::set_choice("quality", "manual", q_def);
                rs::set_choice("detail", "medium", d_def);
                rs::set_choice("resolution", "75", r_def);
                rs::set_choice("shadows", "reduced", sh_def);
                rs::set_choice("ssao", "off", ssao_def);
                rs::set_choice("grass", "reduced", gr_def);
                rs::set_choice("fps", "60", "display");
            }
            PerfProfile::High => {
                rs::set_choice("quality", "manual", q_def);
                rs::set_choice("detail", "high", d_def);
                rs::set_choice("resolution", "100", r_def);
                rs::set_choice("shadows", "full", sh_def);
                rs::set_choice("ssao", "on", ssao_def);
                rs::set_choice("grass", "full", gr_def);
                rs::set_choice("fps", "display", "display");
            }
            PerfProfile::Custom => {
                rs::set_choice("quality", "manual", q_def);
            }
        }
        rs::flush();
    }
}

/// Persisted UI preferences owned by `Editor`.
#[derive(Clone, Debug, Default)]
pub struct PerformanceUiState {
    pub show_fps_overlay: bool,
    pub status_msg: Option<String>,
}

impl Editor {
    /// Renders the **Rularped** Hub panel (`Tab::Rularped`): branding header,
    /// Smart Performance Profiles & real renderer knobs, live telemetry, and
    /// real AI / MCP Usage Dashboard.
    pub fn rularped_panel_ui(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("rularped_hub_scroll")
            .show(ui, |ui| {
                // Brand header
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("◆ RULARPED").strong().size(16.0).color(RULARPED_CYAN));
                    ui.label(RichText::new("3D Studio · Performance & MCP Hub").size(12.0).color(theme::text_dim()));
                });
                ui.separator();

                // Live measured stats (never faked)
                let inst_count = self.game.doc.dom.descendants().count();
                let doc_rev = self.game.doc.revision;
                let fps = self.fps;
                let frame_ms = if fps > 0.1 { 1000.0 / fps } else { self.last_work_ms };
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new("Live Viewport Telemetry (Measured)").strong().size(12.5).color(theme::text()));
                    ui.add_space(3.0);
                    ui.horizontal_wrapped(|ui| {
                        let fps_str = if fps > 0.1 { format!("{fps:.1} FPS") } else { "idle".into() };
                        ui.label(RichText::new(fps_str).strong().color(RULARPED_CYAN));
                        ui.separator();
                        ui.label(RichText::new(format!("{frame_ms:.1} ms/frame")).color(theme::text()));
                        ui.separator();
                        ui.label(RichText::new(format!("{inst_count} instances")).color(theme::text()));
                        ui.separator();
                        ui.label(RichText::new(format!("rev #{doc_rev}")).color(theme::text_dim()));
                    });
                    ui.checkbox(&mut self.perf_ui.show_fps_overlay, "Track FPS counter in status bar");
                });

                ui.add_space(8.0);

                // Smart Performance Profiles
                let active = PerfProfile::detect();
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new("Smart Performance Profile").strong().size(12.5));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for profile in PerfProfile::ALL {
                            let selected = active == profile;
                            if ui.selectable_label(selected, profile.label()).clicked() && !selected {
                                profile.apply();
                                self.perf_ui.status_msg = Some(format!("Applied {} performance profile.", profile.label()));
                            }
                        }
                    });
                    ui.add_space(3.0);
                    ui.label(RichText::new(active.description()).size(11.0).color(theme::text_dim()));
                    ui.add_space(6.0);

                    // Individual real renderer knobs (switching any flips to Manual/Custom)
                    let mut changed = false;
                    let res = rs::performance_value("resolution");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Render Scale:").size(11.5));
                        for v in ["50", "75", "85", "100"] {
                            if ui.selectable_label(res == v, format!("{v}%")).clicked() {
                                rs::set_choice("quality", "manual", "automatic");
                                rs::set_choice("resolution", v, "100");
                                changed = true;
                            }
                        }
                    });
                    let sh = rs::performance_value("shadows");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Shadows:").size(11.5));
                        for v in ["off", "reduced", "full"] {
                            if ui.selectable_label(sh == v, v).clicked() {
                                rs::set_choice("quality", "manual", "automatic");
                                rs::set_choice("shadows", v, "full");
                                changed = true;
                            }
                        }
                    });
                    let det = rs::performance_value("detail");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("LOD / Detail:").size(11.5));
                        for v in ["low", "medium", "high"] {
                            if ui.selectable_label(det == v, v).clicked() {
                                rs::set_choice("quality", "manual", "automatic");
                                rs::set_choice("detail", v, "high");
                                changed = true;
                            }
                        }
                    });
                    let ssao = rs::performance_value("ssao");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("SSAO:").size(11.5));
                        for v in ["off", "on"] {
                            if ui.selectable_label(ssao == v, v).clicked() {
                                rs::set_choice("quality", "manual", "automatic");
                                rs::set_choice("ssao", v, "on");
                                changed = true;
                            }
                        }
                    });
                    let gr = rs::performance_value("grass");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Grass:").size(11.5));
                        for v in ["off", "reduced", "full"] {
                            if ui.selectable_label(gr == v, v).clicked() {
                                rs::set_choice("quality", "manual", "automatic");
                                rs::set_choice("grass", v, "full");
                                changed = true;
                            }
                        }
                    });
                    let fps_mode = rs::fps_limit_mode();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("FPS Limit:").size(11.5));
                        let choices = [
                            ("30", "30 FPS", matches!(fps_mode, rs::FpsLimit::Cap(f) if (f - 30.0).abs() < 0.5)),
                            ("60", "60 FPS", matches!(fps_mode, rs::FpsLimit::Cap(f) if (f - 60.0).abs() < 0.5)),
                            ("120", "120 FPS", matches!(fps_mode, rs::FpsLimit::Cap(f) if (f - 120.0).abs() < 0.5)),
                            ("display", "Display", matches!(fps_mode, rs::FpsLimit::Display)),
                            ("unlimited", "Unlimited", matches!(fps_mode, rs::FpsLimit::Unlimited)),
                        ];
                        for (val, lbl, sel) in choices {
                            if ui.selectable_label(sel, lbl).clicked() {
                                rs::set_choice("fps", val, "display");
                                changed = true;
                            }
                        }
                    });
                    if changed {
                        rs::flush();
                        self.perf_ui.status_msg = Some("Performance setting saved and applied.".into());
                    }
                    if let Some(msg) = &self.perf_ui.status_msg {
                        ui.add_space(2.0);
                        ui.label(RichText::new(msg).size(11.0).color(theme::success()));
                    }
                });

                ui.add_space(8.0);

                // AI & MCP Usage Dashboard (real measured counters only)
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let u = &self.mcp.usage;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("AI & MCP Usage Dashboard").strong().size(12.5).color(RULARPED_VIOLET));
                        if ui.small_button("Reset").clicked() {
                            self.mcp.usage.reset();
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("MCP Calls: {}", u.mcp_calls)).size(11.5));
                        ui.separator();
                        ui.label(RichText::new(format!("Cache Hits: {}", u.cache_hits)).size(11.5).color(theme::success()));
                        ui.separator();
                        ui.label(RichText::new(format!("Transactions: {}", u.transactions)).size(11.5));
                        ui.separator();
                        ui.label(RichText::new(format!("Batched Edits: {}", u.batched_edits)).size(11.5));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("Visual Inspections: {}", u.visual_inspections)).size(11.5));
                        ui.separator();
                        ui.label(RichText::new(format!("Screenshots: {}", u.screenshots)).size(11.5));
                        ui.separator();
                        ui.label(RichText::new(format!("Failed Ops: {}", u.failed_ops)).size(11.5).color(if u.failed_ops > 0 { theme::error() } else { theme::text_dim() }));
                    });
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Note: Token counts depend on your external AI provider (Claude/Gemini/etc.) and are not invented here.")
                            .size(10.5)
                            .color(theme::text_dim()),
                    );
                });

                ui.add_space(8.0);

                // Quick Navigation
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new("Rularped Workspaces").strong().size(12.5));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Open Vault").clicked() {
                            self.ui.panel_requests.push((crate::app::Tab::Vault, Some(true)));
                        }
                        if ui.button("Open History").clicked() {
                            self.ui.panel_requests.push((crate::app::Tab::History, Some(true)));
                        }
                        if ui.button("MCP Panel").clicked() {
                            self.mcp.panel_open = true;
                        }
                    });
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perf_profiles_list_all_five_and_describe_each() {
        assert_eq!(PerfProfile::ALL.len(), 5);
        for p in PerfProfile::ALL {
            assert!(!p.label().is_empty());
            assert!(!p.description().is_empty());
        }
    }
}

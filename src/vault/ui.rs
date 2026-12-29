//! Dockable Obsidian-style Markdown Vault panel (`Tab::Vault`) and merged
//! `vault_*` MCP tool handlers running on Rustudio's existing `/__mcp/...` server.

use std::path::{Path, PathBuf};

use egui::{Color32, Pos2, RichText, Sense, Stroke, Vec2};
use rustudio_engine::theme;
use serde_json::{json, Value as J};

use crate::app::Editor;
use crate::mcp::server::ToolResult;
use crate::mcp::Step;

use super::{VaultViewMode, TRASH_DIR};

/// Names of Vault MCP tools that mutate files on disk.
pub fn is_vault_write_tool(name: &str) -> bool {
    matches!(
        name,
        "vault_create_note" | "vault_update_note" | "vault_append_note" | "vault_delete_note"
    )
}

/// Returns true if `name` is one of the merged Vault MCP tools.
pub fn is_vault_tool(name: &str) -> bool {
    name.starts_with("vault_")
}

const USER_NODE_COLOR: Color32 = Color32::from_rgb(0x4f, 0xa8, 0xff);
const AI_NODE_COLOR: Color32 = Color32::from_rgb(0xb4, 0x7c, 0xff);

impl Editor {
    /// Active vault root for the currently open place/project.
    pub fn vault_root(&self) -> PathBuf {
        #[cfg(not(target_arch = "wasm32"))]
        let project_root = self
            .project
            .as_ref()
            .map(|p| p.root.clone());
        #[cfg(target_arch = "wasm32")]
        let project_root: Option<PathBuf> = None;

        self.vault
            .resolve_root(self.game.doc.path.as_deref(), project_root.as_deref())
    }

    /// Executes any `vault_*` MCP tool directly inside the existing `/__mcp/...` server.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn vault_mcp_call(&mut self, tool: &str, a: &J) -> Result<Step, String> {
        let root = self.vault_root();
        let res = match tool {
            "vault_list_notes" => {
                let folder = a.get("folder").and_then(|v| v.as_str());
                let tag = a.get("tag").and_then(|v| v.as_str());
                let notes = super::list_notes(&root, folder, tag)?;
                ToolResult::json(&json!({
                    "root": root.display().to_string(),
                    "count": notes.len(),
                    "notes": notes,
                }))
            }
            "vault_search_notes" => {
                let query = a
                    .get("query")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"query\" (a string)".to_string())?;
                let hits = super::search_notes(&root, query)?;
                ToolResult::json(&json!({
                    "query": query,
                    "count": hits.len(),
                    "results": hits,
                }))
            }
            "vault_read_note" => {
                let path = a
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"path\" (note path or title)".to_string())?;
                let detail = super::read_note(&root, path)?;
                ToolResult::json(&json!(detail))
            }
            "vault_list_tags" => {
                let tags = super::list_tags(&root)?;
                let entries: Vec<J> = tags
                    .into_iter()
                    .map(|(tag, count)| json!({ "tag": tag, "count": count }))
                    .collect();
                ToolResult::json(&json!({ "count": entries.len(), "tags": entries }))
            }
            "vault_get_graph" => {
                let graph = super::get_graph(&root)?;
                ToolResult::json(&json!(graph))
            }
            "vault_create_note" => {
                let path = a
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"path\" (a string)".to_string())?;
                let content = a
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"content\" (a string)".to_string())?;
                let rel = super::create_note(&root, path, content, "ai")?;
                self.vault.needs_refresh = true;
                ToolResult::json(&json!({
                    "ok": true,
                    "path": rel,
                    "created_by": "ai",
                }))
            }
            "vault_update_note" => {
                let path = a
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"path\" (a string)".to_string())?;
                let content = a
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"content\" (a string)".to_string())?;
                let (rel, backup) = super::update_note(&root, path, content, Some("ai"))?;
                if self.vault.selected_path.as_deref() == Some(rel.as_str()) {
                    if let Ok(detail) = super::read_note(&root, &rel) {
                        self.vault.editor_text = detail.content;
                        self.vault.dirty = false;
                    }
                }
                self.vault.needs_refresh = true;
                ToolResult::json(&json!({
                    "ok": true,
                    "path": rel,
                    "backup": backup.map(|p| p.display().to_string()),
                }))
            }
            "vault_append_note" => {
                let path = a
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"path\" (a string)".to_string())?;
                let content = a
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"content\" (a string)".to_string())?;
                let (rel, backup) = super::append_note(&root, path, content, "ai")?;
                if self.vault.selected_path.as_deref() == Some(rel.as_str()) {
                    if let Ok(detail) = super::read_note(&root, &rel) {
                        self.vault.editor_text = detail.content;
                        self.vault.dirty = false;
                    }
                }
                self.vault.needs_refresh = true;
                ToolResult::json(&json!({
                    "ok": true,
                    "path": rel,
                    "backup": backup.map(|p| p.display().to_string()),
                }))
            }
            "vault_delete_note" => {
                let path = a
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "missing \"path\" (a string)".to_string())?;
                let (rel, trashed) = super::delete_note(&root, path)?;
                if self.vault.selected_path.as_deref() == Some(rel.as_str()) {
                    self.vault.selected_path = None;
                    self.vault.editor_text.clear();
                    self.vault.dirty = false;
                }
                self.vault.needs_refresh = true;
                ToolResult::json(&json!({
                    "ok": true,
                    "path": rel,
                    "trashed_to": trashed.display().to_string(),
                    "trash_dir": TRASH_DIR,
                }))
            }
            _ => return Err(format!("Unknown vault tool {tool}")),
        };
        Ok(res.into())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_vault_note(&mut self, root: &Path, path_or_title: &str) {
        match super::read_note(root, path_or_title) {
            Ok(detail) => {
                self.vault.selected_path = Some(detail.path);
                self.vault.editor_text = detail.content;
                self.vault.backlinks = detail.backlinks;
                self.vault.dirty = false;
                self.vault.confirm_delete = false;
            }
            Err(e) => self.vault.set_status(e, true),
        }
    }

    /// Dockable Obsidian-style Markdown Vault panel (`Tab::Vault`).
    pub fn vault_panel_ui(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_arch = "wasm32")]
        {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Markdown Vault requires native filesystem access.").color(theme::text_dim()));
            });
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = ui.ctx().clone();
            let root = self.vault_root();
            if self.vault.needs_refresh {
                self.vault.refresh_for_root(&root);
            }

            // Header bar.
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Markdown Vault").strong().size(14.5).color(theme::text()));
                ui.separator();
                if ui.button("Daily Note").clicked() {
                    match super::open_or_create_daily(&root) {
                        Ok(rel) => {
                            self.vault.refresh_for_root(&root);
                            self.open_vault_note(&root, &rel);
                            if self.vault.view_mode == VaultViewMode::Graph {
                                self.vault.view_mode = VaultViewMode::Split;
                            }
                        }
                        Err(e) => self.vault.set_status(e, true),
                    }
                }
                if ui.button("Open Folder").clicked() {
                    let _ = crate::autosave::open_folder(&root);
                }
                if ui.button("Refresh").clicked() {
                    self.vault.refresh_for_root(&root);
                }
                ui.separator();
                for (mode, lbl) in [
                    (VaultViewMode::Edit, "Edit"),
                    (VaultViewMode::Split, "Split"),
                    (VaultViewMode::Preview, "Preview"),
                    (VaultViewMode::Graph, "Graph"),
                ] {
                    if ui.selectable_label(self.vault.view_mode == mode, lbl).clicked() {
                        self.vault.view_mode = mode;
                    }
                }
            });

            // Vault directory override bar.
            ui.horizontal(|ui| {
                ui.label(RichText::new("Path:").size(11.0).color(theme::text_dim()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.vault.path_input)
                        .hint_text("Vault folder path…")
                        .desired_width((ui.available_width() - 130.0).max(120.0)),
                );
                if ui.small_button("Use Path").clicked() {
                    let p = PathBuf::from(self.vault.path_input.trim());
                    if !p.as_os_str().is_empty() {
                        self.vault.set_root(p);
                    }
                }
                if self.vault.root_override.is_some() && ui.small_button("Auto").clicked() {
                    self.vault.root_override = None;
                    self.vault.needs_refresh = true;
                }
                #[cfg(target_os = "android")]
                if ui.small_button("Docs").on_hover_text("Use /storage/emulated/0/Documents/Rularped/vault").clicked() {
                    self.vault.set_root(PathBuf::from("/storage/emulated/0/Documents/Rularped/vault"));
                }
            });

            // Merged MCP control bar: Read & Write / Read-Only + write approval + activity.
            egui::Frame::group(ui.style()).show(ui, |ui| {
                let mut mcp_changed = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("MCP:").strong().size(11.5));
                    let mut rw = !self.mcp.settings.vault_read_only;
                    if ui.selectable_label(rw, "Read & Write").clicked() && !rw {
                        rw = true;
                        self.mcp.settings.vault_read_only = false;
                        mcp_changed = true;
                    }
                    if ui.selectable_label(!rw, "Read-Only").clicked() && rw {
                        self.mcp.settings.vault_read_only = true;
                        mcp_changed = true;
                    }
                    ui.separator();
                    mcp_changed |= ui
                        .checkbox(&mut self.mcp.settings.vault_confirm_writes, "Approve AI writes")
                        .changed();
                });
                if mcp_changed {
                    self.mcp.save_settings();
                }

                // Pending vault write approval requests.
                let pending_vault: Vec<(u64, String, String)> = self
                    .mcp
                    .confirm
                    .iter()
                    .filter(|(job, _, _)| is_vault_tool(&job.tool))
                    .map(|(job, act, _)| (*act, job.tool.clone(), job.args.to_string()))
                    .collect();
                let mut decision: Option<(u64, bool)> = None;
                for (act, tool, args) in pending_vault {
                    ui.horizontal_wrapped(|ui| {
                        let preview: String = args.chars().take(80).collect();
                        ui.label(RichText::new(format!("Pending {tool}: {preview}")).size(11.0).color(theme::warn()));
                        if ui.small_button("Allow").clicked() {
                            decision = Some((act, true));
                        }
                        if ui.small_button("Decline").clicked() {
                            decision = Some((act, false));
                        }
                    });
                }
                if let Some((act, allow)) = decision {
                    self.mcp_answer(&ctx, act, allow);
                }

                // Compact recent Vault MCP activity log.
                let recent: Vec<(String, String, Option<bool>)> = self
                    .mcp
                    .activity
                    .iter()
                    .filter(|a| is_vault_tool(&a.tool))
                    .take(3)
                    .map(|a| (a.at.clone(), a.tool.clone(), a.ok))
                    .collect();
                if !recent.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Recent:").size(10.5).color(theme::text_dim()));
                        for (at, tool, ok) in recent {
                            let col = match ok {
                                Some(true) => theme::success(),
                                Some(false) => theme::error(),
                                None => theme::warn(),
                            };
                            ui.label(RichText::new(format!("{at} {tool}")).size(10.5).color(col));
                        }
                    });
                }
            });

            if let Some((msg, is_err)) = &self.vault.status_msg {
                let col = if *is_err { theme::error() } else { theme::success() };
                ui.label(RichText::new(msg).size(11.0).color(col));
            }
            ui.separator();

            // Main layout: sidebar (search/tags/notes) + editor/preview/graph.
            let mut open_target: Option<String> = None;
            let mut clicked_tag: Option<String> = None;
            let mut do_save = false;
            let mut do_delete = false;
            let mut do_create = false;

            let total_w = ui.available_width();
            let side_w = (total_w * 0.30).clamp(130.0, 230.0);
            ui.horizontal_top(|ui| {
                // Left sidebar: search, new note, tags, folder-grouped notes.
                ui.allocate_ui(Vec2::new(side_w, ui.available_height().max(180.0)), |ui| {
                    ui.vertical(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.vault.search)
                                .hint_text("Search text or #tag…")
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault.new_note_name)
                                    .hint_text("Folder/Note")
                                    .desired_width((ui.available_width() - 48.0).max(70.0)),
                            );
                            if ui.small_button("+ New").clicked() {
                                do_create = true;
                            }
                        });

                        if !self.vault.tags.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if self.vault.tag_filter.is_some() && ui.small_button("All").clicked() {
                                    self.vault.tag_filter = None;
                                }
                                for (tag, count) in self.vault.tags.iter().take(12) {
                                    let active = self.vault.tag_filter.as_deref() == Some(tag.as_str());
                                    if ui.selectable_label(active, format!("#{tag} ({count})")).clicked() {
                                        self.vault.tag_filter = if active { None } else { Some(tag.clone()) };
                                    }
                                }
                            });
                        }
                        ui.separator();

                        // Filter notes in-memory from cached index.
                        let q_low = self.vault.search.trim().to_ascii_lowercase();
                        let active_tag = self.vault.tag_filter.clone();
                        let tree = super::folder_tree(&self.vault.notes);
                        egui::ScrollArea::vertical()
                            .id_salt("vault_notes_scroll")
                            .show(ui, |ui| {
                                for (folder, indices) in tree {
                                    let visible: Vec<&super::NoteSummary> = indices
                                        .into_iter()
                                        .filter_map(|i| self.vault.notes.get(i))
                                        .filter(|n| {
                                            if let Some(ref t) = active_tag {
                                                if !n.tags.iter().any(|nt| nt == t || nt.starts_with(&format!("{t}/"))) {
                                                    return false;
                                                }
                                            }
                                            if !q_low.is_empty() {
                                                let matches_tag = q_low
                                                    .strip_prefix('#')
                                                    .is_some_and(|t| n.tags.iter().any(|nt| nt.contains(t)));
                                                let matches_text = n.title.to_ascii_lowercase().contains(&q_low)
                                                    || n.path.to_ascii_lowercase().contains(&q_low);
                                                return matches_tag || matches_text;
                                            }
                                            true
                                        })
                                        .collect();
                                    if visible.is_empty() {
                                        continue;
                                    }
                                    let header = if folder.is_empty() { "(root)" } else { &folder };
                                    egui::CollapsingHeader::new(header)
                                        .default_open(true)
                                        .show(ui, |ui| {
                                            for n in visible {
                                                let sel = self.vault.selected_path.as_deref() == Some(n.path.as_str());
                                                let label = if n.is_ai {
                                                    format!("{} [AI]", n.title)
                                                } else {
                                                    n.title.clone()
                                                };
                                                if ui.selectable_label(sel, label).clicked() {
                                                    open_target = Some(n.path.clone());
                                                }
                                            }
                                        });
                                }
                            });
                    });
                });

                ui.separator();

                // Right/center workspace: Editor / Split / Preview / Graph.
                let main_w = ui.available_width().max(160.0);
                ui.allocate_ui(Vec2::new(main_w, ui.available_height().max(180.0)), |ui| {
                    ui.vertical(|ui| {
                        if self.vault.view_mode == VaultViewMode::Graph {
                            draw_graph_view(
                                ui,
                                &self.vault.graph,
                                &mut self.vault.graph_positions,
                                &mut self.vault.graph_drag_node,
                                &mut open_target,
                            );
                            return;
                        }

                        let Some(sel_path) = self.vault.selected_path.clone() else {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("Select a note, click Daily Note, or create a new note in the sidebar.")
                                    .color(theme::text_dim()),
                            );
                            return;
                        };

                        // Note toolbar.
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&sel_path).strong().size(12.5));
                            if self.vault.dirty {
                                ui.label(RichText::new("(unsaved)").size(11.0).color(theme::warn()));
                            }
                            if ui.small_button("Save").clicked() {
                                do_save = true;
                            }
                            if self.vault.confirm_delete {
                                if ui.small_button("Confirm Trash").clicked() {
                                    do_delete = true;
                                }
                                if ui.small_button("Cancel").clicked() {
                                    self.vault.confirm_delete = false;
                                }
                            } else if ui.small_button("Delete (.trash)").clicked() {
                                self.vault.confirm_delete = true;
                            }
                        });

                        let meta = super::parse_note_meta(&self.vault.editor_text);
                        if meta.created_by.is_some() || meta.updated_at.is_some() {
                            ui.horizontal_wrapped(|ui| {
                                if let Some(ref by) = meta.created_by {
                                    let col = if meta.is_ai_authored() { AI_NODE_COLOR } else { USER_NODE_COLOR };
                                    ui.label(RichText::new(format!("by {by}")).size(10.5).color(col));
                                }
                                if let Some(ref upd) = meta.updated_at {
                                    ui.label(RichText::new(format!("updated {upd}")).size(10.5).color(theme::text_dim()));
                                }
                            });
                        }
                        ui.separator();

                        match self.vault.view_mode {
                            VaultViewMode::Edit => {
                                render_editor(ui, &mut self.vault.editor_text, &mut self.vault.dirty);
                            }
                            VaultViewMode::Preview => {
                                render_preview(
                                    ui,
                                    &self.vault.editor_text,
                                    &self.vault.backlinks,
                                    &mut open_target,
                                    &mut clicked_tag,
                                );
                            }
                            VaultViewMode::Split => {
                                // On narrow portrait screens, stack editor above preview instead of squeezing columns.
                                if main_w < 380.0 {
                                    render_editor(ui, &mut self.vault.editor_text, &mut self.vault.dirty);
                                    ui.separator();
                                    render_preview(
                                        ui,
                                        &self.vault.editor_text,
                                        &self.vault.backlinks,
                                        &mut open_target,
                                        &mut clicked_tag,
                                    );
                                } else {
                                    ui.columns(2, |cols| {
                                        render_editor(&mut cols[0], &mut self.vault.editor_text, &mut self.vault.dirty);
                                        render_preview(
                                            &mut cols[1],
                                            &self.vault.editor_text,
                                            &self.vault.backlinks,
                                            &mut open_target,
                                            &mut clicked_tag,
                                        );
                                    });
                                }
                            }
                            VaultViewMode::Graph => {}
                        }
                    });
                });
            });

            if do_create {
                let raw = self.vault.new_note_name.trim().to_string();
                if !raw.is_empty() {
                    let title = super::note_title(&raw);
                    let content = format!("# {title}\n\n");
                    match super::create_note(&root, &raw, &content, "user") {
                        Ok(rel) => {
                            self.vault.new_note_name.clear();
                            self.vault.refresh_for_root(&root);
                            self.open_vault_note(&root, &rel);
                            self.vault.set_status(format!("Created {rel}"), false);
                        }
                        Err(e) => self.vault.set_status(e, true),
                    }
                }
            }
            if do_save {
                if let Some(sel) = self.vault.selected_path.clone() {
                    match super::update_note(&root, &sel, &self.vault.editor_text, None) {
                        Ok((_, backup)) => {
                            self.vault.dirty = false;
                            let bk = if backup.is_some() { " (previous backed up to .trash/history/)" } else { "" };
                            self.vault.set_status(format!("Saved {sel}{bk}"), false);
                            self.vault.refresh_for_root(&root);
                        }
                        Err(e) => self.vault.set_status(e, true),
                    }
                }
            }
            if do_delete {
                self.vault.confirm_delete = false;
                if let Some(sel) = self.vault.selected_path.clone() {
                    match super::delete_note(&root, &sel) {
                        Ok((_, trashed)) => {
                            self.vault.selected_path = None;
                            self.vault.editor_text.clear();
                            self.vault.dirty = false;
                            self.vault.set_status(format!("Moved to {}", trashed.display()), false);
                            self.vault.refresh_for_root(&root);
                        }
                        Err(e) => self.vault.set_status(e, true),
                    }
                }
            }
            if let Some(tag) = clicked_tag {
                self.vault.tag_filter = Some(tag);
            }
            if let Some(target) = open_target {
                self.open_vault_note(&root, &target);
                if self.vault.view_mode == VaultViewMode::Graph {
                    self.vault.view_mode = VaultViewMode::Split;
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn render_editor(ui: &mut egui::Ui, text: &mut String, dirty: &mut bool) {
    egui::ScrollArea::vertical()
        .id_salt("vault_editor_scroll")
        .show(ui, |ui| {
            let resp = ui.add(
                egui::TextEdit::multiline(text)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(20),
            );
            if resp.changed() {
                *dirty = true;
            }
        });
}

#[cfg(not(target_arch = "wasm32"))]
fn render_preview(
    ui: &mut egui::Ui,
    markdown: &str,
    backlinks: &[String],
    open_target: &mut Option<String>,
    clicked_tag: &mut Option<String>,
) {
    let (_, body) = super::split_frontmatter(markdown);
    egui::ScrollArea::vertical()
        .id_salt("vault_preview_scroll")
        .show(ui, |ui| {
            let mut in_code = false;
            for raw_line in body.lines() {
                let trimmed = raw_line.trim_start();
                if trimmed.starts_with("```") {
                    in_code = !in_code;
                    continue;
                }
                if in_code {
                    ui.label(RichText::new(raw_line).monospace().size(11.5).color(theme::text_dim()));
                    continue;
                }
                if let Some(h) = trimmed.strip_prefix("### ") {
                    ui.label(RichText::new(h).strong().size(13.0));
                } else if let Some(h) = trimmed.strip_prefix("## ") {
                    ui.label(RichText::new(h).strong().size(14.5));
                } else if let Some(h) = trimmed.strip_prefix("# ") {
                    ui.label(RichText::new(h).strong().size(16.5));
                } else if trimmed.is_empty() {
                    ui.add_space(4.0);
                } else {
                    render_inline_md_line(ui, raw_line, open_target, clicked_tag);
                }
            }
            if !backlinks.is_empty() {
                ui.add_space(10.0);
                ui.separator();
                ui.label(RichText::new("Backlinks").strong().size(11.5).color(theme::text_dim()));
                ui.horizontal_wrapped(|ui| {
                    for bl in backlinks {
                        let title = super::note_title(bl);
                        if ui.link(format!("[[{title}]]")).clicked() {
                            *open_target = Some(bl.clone());
                        }
                    }
                });
            }
        });
}

#[cfg(not(target_arch = "wasm32"))]
fn render_inline_md_line(
    ui: &mut egui::Ui,
    line: &str,
    open_target: &mut Option<String>,
    clicked_tag: &mut Option<String>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(ws) = rest.find("[[") {
                if ws > 0 {
                    emit_text_and_tags(ui, &rest[..ws], clicked_tag);
                }
                let after = &rest[ws + 2..];
                if let Some(we) = after.find("]]") {
                    let inner = &after[..we];
                    let (target_raw, display) = match inner.split_once('|') {
                        Some((t, a)) => (t.trim(), a.trim()),
                        None => (inner.trim(), inner.trim()),
                    };
                    let target = target_raw.split('#').next().unwrap_or(target_raw).trim();
                    if ui.link(RichText::new(format!("[[{display}]]")).color(USER_NODE_COLOR)).clicked() {
                        *open_target = Some(target.to_string());
                    }
                    rest = &after[we + 2..];
                    continue;
                }
            }
            emit_text_and_tags(ui, rest, clicked_tag);
            break;
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn emit_text_and_tags(ui: &mut egui::Ui, text: &str, clicked_tag: &mut Option<String>) {
    for tok in text.split_inclusive(' ') {
        let bare = tok.trim_end();
        if let Some(tag) = bare.strip_prefix('#') {
            let norm = super::normalize_tag_public(tag);
            if !norm.is_empty() {
                if ui.link(RichText::new(bare).color(AI_NODE_COLOR)).clicked() {
                    *clicked_tag = Some(norm);
                }
                continue;
            }
        }
        ui.label(tok);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn draw_graph_view(
    ui: &mut egui::Ui,
    graph: &super::VaultGraph,
    positions: &mut std::collections::HashMap<String, Vec2>,
    drag_node: &mut Option<String>,
    open_target: &mut Option<String>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Interactive Graph View").strong().size(12.5));
        ui.separator();
        ui.label(RichText::new("● User note").size(11.0).color(USER_NODE_COLOR));
        ui.label(RichText::new("● AI note").size(11.0).color(AI_NODE_COLOR));
    });
    let avail = ui.available_size().max(Vec2::new(200.0, 200.0));
    let (rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::panel_dark());
    let center = rect.center();

    // Seed positions on a circle for new nodes.
    let n = graph.nodes.len().max(1);
    let radius = (rect.width().min(rect.height()) * 0.34).max(50.0);
    for (i, node) in graph.nodes.iter().enumerate() {
        positions.entry(node.id.clone()).or_insert_with(|| {
            let angle = (i as f32) * std::f32::consts::TAU / (n as f32);
            Vec2::new(angle.cos() * radius, angle.sin() * radius)
        });
    }

    // Draw edges first.
    let edge_stroke = Stroke::new(1.2, theme::divider());
    for edge in &graph.edges {
        if let (Some(&a), Some(&b)) = (positions.get(&edge.source), positions.get(&edge.target)) {
            painter.line_segment([center + a, center + b], edge_stroke);
        }
    }

    // Handle node dragging and clicks.
    let pointer_pos = resp.interact_pointer_pos();
    if resp.drag_started() {
        if let Some(p) = pointer_pos {
            for node in &graph.nodes {
                if let Some(&off) = positions.get(&node.id) {
                    if (center + off).distance(p) <= 16.0 {
                        *drag_node = Some(node.id.clone());
                        break;
                    }
                }
            }
        }
    }
    if resp.dragged() {
        if let Some(ref id) = *drag_node {
            if let Some(off) = positions.get_mut(id) {
                *off += resp.drag_delta();
            }
        }
    }
    if resp.drag_stopped() {
        *drag_node = None;
    }

    // Draw nodes and labels.
    for node in &graph.nodes {
        let Some(&off) = positions.get(&node.id) else { continue };
        let pos: Pos2 = center + off;
        let r = 8.0 + (node.link_count as f32 * 1.6).min(10.0);
        let fill = if node.is_ai { AI_NODE_COLOR } else { USER_NODE_COLOR };
        painter.circle_filled(pos, r, fill);
        painter.circle_stroke(pos, r, Stroke::new(1.0, Color32::WHITE));
        painter.text(
            pos + Vec2::new(0.0, r + 4.0),
            egui::Align2::CENTER_TOP,
            &node.title,
            egui::FontId::proportional(11.0),
            theme::text(),
        );
        if resp.clicked() {
            if let Some(p) = pointer_pos {
                if pos.distance(p) <= r + 4.0 {
                    *open_target = Some(node.id.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_mcp_tools_end_to_end_and_block_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = crate::app::RustudioApp::new_in(
            &ctx, None, None, None, crate::app::Harness::test_empty(), false,
        );
        let ed = &mut app.ed;
        ed.vault.set_root(dir.path().to_path_buf());

        // Create two notes.
        let Step::Done(r) = ed.vault_mcp_call("vault_create_note", &json!({
            "path": "Notes/Alpha",
            "content": "Links to [[Beta]] #alpha"
        })).unwrap() else { panic!("expected sync step") };
        assert!(!r.is_error, "{r:?}");

        let Step::Done(r) = ed.vault_mcp_call("vault_create_note", &json!({
            "path": "Notes/Beta",
            "content": "Target note #beta"
        })).unwrap() else { panic!("expected sync step") };
        assert!(!r.is_error, "{r:?}");

        // List & search & tags & graph.
        let Step::Done(list) = ed.vault_mcp_call("vault_list_notes", &json!({ "folder": "Notes" })).unwrap() else { panic!() };
        assert!(!list.is_error && list.summary().contains("Alpha"), "{list:?}");

        let Step::Done(search) = ed.vault_mcp_call("vault_search_notes", &json!({ "query": "#alpha Beta" })).unwrap() else { panic!() };
        assert!(!search.is_error && search.summary().contains("Notes/Alpha.md"), "{search:?}");

        let Step::Done(read) = ed.vault_mcp_call("vault_read_note", &json!({ "path": "Beta" })).unwrap() else { panic!() };
        assert!(!read.is_error && read.summary().contains("Notes/Alpha.md"), "{read:?}");

        let Step::Done(tags) = ed.vault_mcp_call("vault_list_tags", &json!({})).unwrap() else { panic!() };
        assert!(!tags.is_error && tags.summary().contains("alpha"), "{tags:?}");

        let Step::Done(graph) = ed.vault_mcp_call("vault_get_graph", &json!({})).unwrap() else { panic!() };
        assert!(!graph.is_error && graph.summary().contains("edges"), "{graph:?}");

        // Update + append + delete.
        let Step::Done(upd) = ed.vault_mcp_call("vault_update_note", &json!({
            "path": "Notes/Beta",
            "content": "Updated body #beta"
        })).unwrap() else { panic!() };
        assert!(!upd.is_error && upd.summary().contains(".trash"), "{upd:?}");

        let Step::Done(app_res) = ed.vault_mcp_call("vault_append_note", &json!({
            "path": "Notes/Beta",
            "content": "Extra line"
        })).unwrap() else { panic!() };
        assert!(!app_res.is_error, "{app_res:?}");

        // Traversal rejected.
        assert!(ed.vault_mcp_call("vault_read_note", &json!({ "path": "../secret" })).is_err());
        assert!(ed.vault_mcp_call("vault_create_note", &json!({ "path": "../pwn", "content": "x" })).is_err());

        let Step::Done(del) = ed.vault_mcp_call("vault_delete_note", &json!({
            "path": "Notes/Alpha"
        })).unwrap() else { panic!() };
        assert!(!del.is_error && del.summary().contains(".trash"), "{del:?}");
    }
}

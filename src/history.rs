//! Place Version History (`Tab::History`): organizes snapshots on disk into
//! **one folder per place** (`<history_root>/<sanitized_place_folder>/`) every
//! time a place is uploaded/published or manually snapshotted, with SHA-256
//! checksums, auto-incrementing version numbers (`v1`, `v2`, ...), metadata,
//! and a safe Restore flow that auto-saves a `pre-restore` snapshot first.

use std::path::{Component, Path, PathBuf};

use egui::{Color32, RichText};
use rustudio_engine::theme;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::Editor;

pub const MANIFEST_FILE: &str = "manifest.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SnapshotSource {
    Upload,
    Publish,
    Manual,
    PreRestore,
}

impl SnapshotSource {
    pub fn label(self) -> &'static str {
        match self {
            SnapshotSource::Upload => "upload",
            SnapshotSource::Publish => "publish",
            SnapshotSource::Manual => "manual",
            SnapshotSource::PreRestore => "pre-restore",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            SnapshotSource::Upload => Color32::from_rgb(0x4f, 0xa8, 0xff),
            SnapshotSource::Publish => Color32::from_rgb(0x3a, 0xc4, 0x7d),
            SnapshotSource::Manual => Color32::from_rgb(0xd4, 0x9b, 0x3b),
            SnapshotSource::PreRestore => Color32::from_rgb(0xb4, 0x7c, 0xff),
        }
    }
}

/// Metadata stored per version inside `<place_folder>/manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub version: u32,
    pub file_name: String,
    pub created_at_utc: String,
    pub created_at_local: String,
    pub place_name: String,
    #[serde(default)]
    pub place_id: Option<u64>,
    #[serde(default)]
    pub universe_id: Option<u64>,
    pub source: SnapshotSource,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub duplicate_of: Option<u32>,
}

/// Per-place manifest stored in `<history_root>/<place_folder>/manifest.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceManifest {
    pub folder: String,
    pub place_name: String,
    #[serde(default)]
    pub place_id: Option<u64>,
    #[serde(default)]
    pub universe_id: Option<u64>,
    pub next_version: u32,
    pub snapshots: Vec<SnapshotMeta>,
}

impl PlaceManifest {
    pub fn latest_timestamp(&self) -> Option<&str> {
        self.snapshots.iter().map(|s| s.created_at_local.as_str()).max()
    }
}

/// Runtime UI state for `Tab::History` (owned by `Editor`).
pub struct HistoryState {
    pub root_override: Option<PathBuf>,
    pub selected_folder: Option<String>,
    pub manual_note: String,
    pub editing_note_for: Option<(String, u32)>,
    pub note_draft: String,
    pub confirm_restore: Option<(String, u32)>,
    pub confirm_delete: Option<(String, u32)>,
    pub status_msg: Option<(String, bool)>,
    pub manifests: Vec<PlaceManifest>,
    pub needs_refresh: bool,
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            root_override: None,
            selected_folder: None,
            manual_note: String::new(),
            editing_note_for: None,
            note_draft: String::new(),
            confirm_restore: None,
            confirm_delete: None,
            status_msg: None,
            manifests: Vec::new(),
            needs_refresh: true,
        }
    }
}

impl HistoryState {
    pub fn root(&self) -> PathBuf {
        if let Some(ov) = &self.root_override {
            return ov.clone();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(env_dir) = std::env::var_os("RUSTUDIO_HISTORY_DIR") {
            if !env_dir.is_empty() {
                return PathBuf::from(env_dir);
            }
        }
        rustudio_core::paths::data().join("rustudio").join("history")
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_err: bool) {
        self.status_msg = Some((msg.into(), is_err));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn refresh(&mut self) {
        let root = self.root();
        match load_all_manifests(&root) {
            Ok(list) => {
                if self.selected_folder.is_none()
                    || !list.iter().any(|m| Some(&m.folder) == self.selected_folder.as_ref())
                {
                    self.selected_folder = list.first().map(|m| m.folder.clone());
                }
                self.manifests = list;
            }
            Err(e) => {
                self.set_status(format!("Failed loading history: {e}"), true);
            }
        }
        self.needs_refresh = false;
    }
}

// ------------------------------------------------------ Path sanitization

/// Sanitizes a place name or identifier into a single safe directory name.
/// Guarantees zero separators, traversal tokens, or OS-reserved characters.
pub fn sanitize_place_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_us = false;
    for ch in raw.trim().chars() {
        let ok = ch.is_ascii_alphanumeric() || ch == '-' || ch == '_';
        if ok {
            out.push(ch);
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches(['_', '-', '.']).to_string();
    if trimmed.is_empty() {
        "untitled_place".into()
    } else {
        trimmed
    }
}

/// Computes the deterministic folder name for a place so different places never mix.
pub fn place_folder_name(place_name: &str, place_id: Option<u64>) -> String {
    let clean = sanitize_place_component(place_name);
    match place_id.filter(|&id| id > 0) {
        Some(id) => {
            if clean == "untitled_place" {
                format!("place_{id}")
            } else {
                format!("{clean}_{id}")
            }
        }
        None => clean,
    }
}

/// Rejects traversal or multi-segment folder/file names.
pub fn validate_single_segment(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('\0') || name == "." || name == ".." {
        return Err(format!("Invalid history path segment: \"{name}\""));
    }
    if name.contains('/') || name.contains('\\') || name.contains(':') {
        return Err(format!("Invalid separator in history segment: \"{name}\""));
    }
    Ok(())
}

/// Safely resolves `<root>/<folder>` (and optional `<file_name>`), blocking escapes.
pub fn resolve_history_path(root: &Path, folder: &str, file_name: Option<&str>) -> Result<PathBuf, String> {
    validate_single_segment(folder)?;
    let mut full = root.join(folder);
    if let Some(f) = file_name {
        validate_single_segment(f)?;
        full.push(f);
    }
    if full
        .strip_prefix(root)
        .map_err(|_| "History path escaped root".to_string())?
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err("History path escaped root".into());
    }
    Ok(full)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

// ------------------------------------------------------ Disk operations

#[cfg(not(target_arch = "wasm32"))]
fn write_atomic_bytes(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = dest.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", dest.display())
    })?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_manifest(root: &Path, folder: &str) -> Result<PlaceManifest, String> {
    let manifest_path = resolve_history_path(root, folder, Some(MANIFEST_FILE))?;
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let mut m: PlaceManifest = serde_json::from_str(&text)
        .map_err(|e| format!("Invalid manifest {}: {e}", manifest_path.display()))?;
    m.folder = folder.to_string();
    Ok(m)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_manifest(root: &Path, manifest: &PlaceManifest) -> Result<(), String> {
    let manifest_path = resolve_history_path(root, &manifest.folder, Some(MANIFEST_FILE))?;
    let json = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    write_atomic_bytes(&manifest_path, json.as_bytes())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_all_manifests(root: &Path) -> Result<Vec<PlaceManifest>, String> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut list = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().into_owned();
        if validate_single_segment(&folder).is_err() {
            continue;
        }
        if let Ok(m) = load_manifest(root, &folder) {
            list.push(m);
        }
    }
    list.sort_by(|a, b| {
        b.latest_timestamp()
            .unwrap_or("")
            .cmp(a.latest_timestamp().unwrap_or(""))
            .then_with(|| a.place_name.to_ascii_lowercase().cmp(&b.place_name.to_ascii_lowercase()))
    });
    Ok(list)
}

/// Saves a snapshot into `<root>/<place_folder>/` and appends metadata to `manifest.json`.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_snapshot(
    root: &Path,
    place_name: &str,
    place_id: Option<u64>,
    universe_id: Option<u64>,
    source: SnapshotSource,
    bytes: &[u8],
    note: &str,
) -> Result<(PlaceManifest, SnapshotMeta), String> {
    let folder = place_folder_name(place_name, place_id);
    let place_dir = resolve_history_path(root, &folder, None)?;
    std::fs::create_dir_all(&place_dir).map_err(|e| format!("{}: {e}", place_dir.display()))?;

    let mut manifest = load_manifest(root, &folder).unwrap_or_else(|_| PlaceManifest {
        folder: folder.clone(),
        place_name: place_name.to_string(),
        place_id,
        universe_id,
        next_version: 1,
        snapshots: Vec::new(),
    });
    if !place_name.trim().is_empty() {
        manifest.place_name = place_name.to_string();
    }
    if place_id.is_some() {
        manifest.place_id = place_id;
    }
    if universe_id.is_some() {
        manifest.universe_id = universe_id;
    }

    let version = manifest.next_version.max(
        manifest.snapshots.iter().map(|s| s.version).max().unwrap_or(0) + 1,
    );
    let now_utc = chrono::Utc::now();
    let now_local = chrono::Local::now();
    let file_name = format!(
        "v{version:04}_{}_{}.rbxl",
        now_utc.format("%Y%m%dT%H%M%SZ"),
        source.label()
    );
    let file_path = resolve_history_path(root, &folder, Some(&file_name))?;
    let sha256 = sha256_hex(bytes);
    let duplicate_of = manifest
        .snapshots
        .iter()
        .rev()
        .find(|s| s.sha256 == sha256)
        .map(|s| s.version);

    write_atomic_bytes(&file_path, bytes)?;

    let meta = SnapshotMeta {
        version,
        file_name,
        created_at_utc: now_utc.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        created_at_local: now_local.format("%Y-%m-%d %H:%M:%S").to_string(),
        place_name: manifest.place_name.clone(),
        place_id: manifest.place_id,
        universe_id: manifest.universe_id,
        source,
        size_bytes: bytes.len() as u64,
        sha256,
        note: note.trim().to_string(),
        duplicate_of,
    };
    manifest.next_version = version + 1;
    manifest.snapshots.push(meta.clone());
    save_manifest(root, &manifest)?;
    Ok((manifest, meta))
}

/// Reads and SHA-256-verifies a snapshot file before restoring it.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_verified_snapshot(root: &Path, folder: &str, version: u32) -> Result<(SnapshotMeta, PathBuf, Vec<u8>), String> {
    let manifest = load_manifest(root, folder)?;
    let meta = manifest
        .snapshots
        .into_iter()
        .find(|s| s.version == version)
        .ok_or_else(|| format!("Snapshot v{version} not found in \"{folder}\""))?;
    let path = resolve_history_path(root, folder, Some(&meta.file_name))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read snapshot: {e}"))?;
    let actual_sha = sha256_hex(&bytes);
    if !meta.sha256.is_empty() && actual_sha != meta.sha256 {
        return Err(format!(
            "Snapshot v{version} checksum mismatch (expected {}, got {})",
            &meta.sha256[..meta.sha256.len().min(12)],
            &actual_sha[..actual_sha.len().min(12)]
        ));
    }
    Ok((meta, path, bytes))
}

/// Safe restore helper on disk: backs up `current_bytes` as a `pre-restore`
/// snapshot first, then reads & verifies the target version bytes.
#[cfg(not(target_arch = "wasm32"))]
pub fn prepare_safe_restore(
    root: &Path,
    folder: &str,
    target_version: u32,
    current_place_name: &str,
    current_place_id: Option<u64>,
    current_universe_id: Option<u64>,
    current_bytes: &[u8],
) -> Result<(SnapshotMeta, SnapshotMeta, PathBuf), String> {
    // 1. Verify target snapshot exists and is uncorrupted BEFORE mutating anything.
    let (target_meta, target_path, _) = read_verified_snapshot(root, folder, target_version)?;
    // 2. Auto-save current place state as `pre-restore` snapshot.
    let (_, backup_meta) = save_snapshot(
        root,
        current_place_name,
        current_place_id,
        current_universe_id,
        SnapshotSource::PreRestore,
        current_bytes,
        &format!("Auto-backup before restoring v{target_version}"),
    )?;
    Ok((backup_meta, target_meta, target_path))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn update_snapshot_note(root: &Path, folder: &str, version: u32, note: &str) -> Result<(), String> {
    let mut manifest = load_manifest(root, folder)?;
    let entry = manifest
        .snapshots
        .iter_mut()
        .find(|s| s.version == version)
        .ok_or_else(|| format!("Snapshot v{version} not found"))?;
    entry.note = note.trim().to_string();
    save_manifest(root, &manifest)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn delete_snapshot(root: &Path, folder: &str, version: u32) -> Result<(), String> {
    let mut manifest = load_manifest(root, folder)?;
    let idx = manifest
        .snapshots
        .iter()
        .position(|s| s.version == version)
        .ok_or_else(|| format!("Snapshot v{version} not found"))?;
    let removed = manifest.snapshots.remove(idx);
    if let Ok(path) = resolve_history_path(root, folder, Some(&removed.file_name)) {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
    save_manifest(root, &manifest)
}

// ------------------------------------------------------ Editor hooks

impl Editor {
    /// Captures a snapshot of the currently open place into its per-place history folder.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn record_place_history(
        &mut self,
        place_name: &str,
        place_id: Option<u64>,
        universe_id: Option<u64>,
        source: SnapshotSource,
        note: &str,
    ) {
        let root = self.history.root();
        match self.game.doc.encode_all(false) {
            Ok(bytes) => {
                match save_snapshot(&root, place_name, place_id, universe_id, source, &bytes, note) {
                    Ok((_, meta)) => {
                        self.history.needs_refresh = true;
                        let dup = meta
                            .duplicate_of
                            .map(|v| format!(" (matches v{v})"))
                            .unwrap_or_default();
                        self.history.set_status(
                            format!("Saved snapshot v{} ({}){dup}", meta.version, source.label()),
                            false,
                        );
                    }
                    Err(e) => {
                        self.history.set_status(format!("History snapshot failed: {e}"), true);
                    }
                }
            }
            Err(e) => {
                self.history.set_status(format!("Could not encode place for history: {e}"), true);
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn record_place_history(
        &mut self,
        _place_name: &str,
        _place_id: Option<u64>,
        _universe_id: Option<u64>,
        _source: SnapshotSource,
        _note: &str,
    ) {
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn restore_history_snapshot(&mut self, folder: &str, version: u32) {
        if self.refuse_during_play("restore a version snapshot") {
            return;
        }
        let root = self.history.root();
        let orig_path = self.game.doc.path.clone();
        let orig_cloud = self.game.doc.cloud.clone();
        let cur_name = orig_cloud
            .as_ref()
            .map(|c| c.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(self.game.doc.title.as_str())
            .to_string();
        let cur_pid = orig_cloud.as_ref().map(|c| c.place_id);
        let cur_uid = orig_cloud.as_ref().map(|c| c.universe_id);

        let cur_bytes = match self.game.doc.encode_all(false) {
            Ok(b) => b,
            Err(e) => {
                self.history.set_status(format!("Failed backing up current place: {e}"), true);
                return;
            }
        };

        let (backup_meta, target_meta, target_path) = match prepare_safe_restore(
            &root,
            folder,
            version,
            &cur_name,
            cur_pid,
            cur_uid,
            &cur_bytes,
        ) {
            Ok(v) => v,
            Err(e) => {
                self.history.set_status(format!("Restore aborted: {e}"), true);
                return;
            }
        };

        let opened = rustudio_core::doc::Document::open(&target_path);
        match opened {
            Ok(mut doc) => {
                // Keep the user's original place file / cloud link instead of pointing
                // Save/Publish at the read-only snapshot inside history/.
                doc.path = orig_path.clone();
                doc.cloud = orig_cloud;
                self.set_document(doc);
                self.history.needs_refresh = true;
                let msg = format!(
                    "Restored v{} (auto-backed up current state as v{} pre-restore). Save or re-publish to update Roblox/file.",
                    target_meta.version, backup_meta.version
                );
                self.history.set_status(msg.clone(), false);
                self.system(msg);
            }
            Err(e) => {
                self.history.set_status(format!("Could not load snapshot v{version}: {e}"), true);
            }
        }
    }

    /// Dockable Place Version History panel (`Tab::History`).
    pub fn history_panel_ui(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_arch = "wasm32")]
        {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Place Version History requires native filesystem access.").color(theme::text_dim()));
            });
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.history.needs_refresh {
                self.history.refresh();
            }
            let root = self.history.root();

            // Header bar.
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Place Version History").strong().size(14.5).color(theme::text()));
                ui.separator();
                if ui.button("Save Snapshot").clicked() {
                    let pname = self
                        .game
                        .doc
                        .cloud
                        .as_ref()
                        .map(|c| c.name.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(self.game.doc.title.as_str())
                        .to_string();
                    let pid = self.game.doc.cloud.as_ref().map(|c| c.place_id);
                    let uid = self.game.doc.cloud.as_ref().map(|c| c.universe_id);
                    let note = self.history.manual_note.clone();
                    self.record_place_history(&pname, pid, uid, SnapshotSource::Manual, &note);
                    self.history.manual_note.clear();
                    self.history.refresh();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.history.manual_note)
                        .hint_text("Optional note…")
                        .desired_width(140.0),
                );
                if ui.button("Open Root").clicked() {
                    let _ = crate::autosave::open_folder(&root);
                }
                #[cfg(target_os = "android")]
                if ui.button("Docs").on_hover_text("Use /storage/emulated/0/Documents/Rularped/history").clicked() {
                    self.history.root_override = Some(PathBuf::from("/storage/emulated/0/Documents/Rularped/history"));
                    self.history.needs_refresh = true;
                }
                if ui.button("Refresh").clicked() {
                    self.history.refresh();
                }
            });

            if let Some((msg, is_err)) = &self.history.status_msg {
                ui.add_space(4.0);
                let col = if *is_err { theme::error() } else { theme::success() };
                ui.label(RichText::new(msg).size(11.5).color(col));
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("Folder: {}", root.display()))
                    .size(10.5)
                    .color(theme::text_dim()),
            );
            ui.separator();

            if self.history.manifests.is_empty() {
                ui.add_space(16.0);
                ui.label(
                    RichText::new("No snapshots yet. Upload/Publish a place or click Save Snapshot above.")
                        .color(theme::text_dim()),
                );
                return;
            }

            // Place folder list + version timeline.
            let mut open_folder_path: Option<PathBuf> = None;
            let mut do_restore: Option<(String, u32)> = None;
            let mut do_delete: Option<(String, u32)> = None;
            let mut save_note: Option<(String, u32, String)> = None;

            let mut folder_rows: Vec<(String, String, Option<u64>, usize, String)> = self
                .history
                .manifests
                .iter()
                .map(|m| {
                    (
                        m.folder.clone(),
                        m.place_name.clone(),
                        m.place_id,
                        m.snapshots.len(),
                        m.latest_timestamp().unwrap_or("-").to_string(),
                    )
                })
                .collect();
            let _ = &mut folder_rows;

            ui.columns(2, |cols| {
                // Left column: one folder per place.
                cols[0].label(RichText::new("Places (one folder each)").strong().size(12.0));
                cols[0].add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("history_places_scroll")
                    .max_width(cols[0].available_width())
                    .show(&mut cols[0], |ui| {
                        for (folder, name, pid, count, latest) in &folder_rows {
                            let selected = self.history.selected_folder.as_deref() == Some(folder.as_str());
                            let label = match pid {
                                Some(id) => format!("{name} (#{id})"),
                                None => name.clone(),
                            };
                            let resp = ui.selectable_label(
                                selected,
                                format!("{label}\n{count} snapshot(s) · {latest}"),
                            );
                            if resp.clicked() {
                                self.history.selected_folder = Some(folder.clone());
                                self.history.confirm_restore = None;
                                self.history.confirm_delete = None;
                            }
                        }
                    });

                // Right column: chronological timeline for the selected place folder.
                let selected_folder = self.history.selected_folder.clone();
                let manifest = selected_folder
                    .as_deref()
                    .and_then(|f| self.history.manifests.iter().find(|m| m.folder == f))
                    .cloned();

                let ui = &mut cols[1];
                let Some(manifest) = manifest else {
                    ui.label(RichText::new("Select a place folder.").color(theme::text_dim()));
                    return;
                };

                ui.horizontal(|ui| {
                    ui.label(RichText::new(&manifest.place_name).strong().size(13.0));
                    if let Some(pid) = manifest.place_id {
                        ui.label(RichText::new(format!("ID: {pid}")).size(11.0).color(theme::text_dim()));
                    }
                    if ui.small_button("Open Folder").clicked() {
                        if let Ok(p) = resolve_history_path(&root, &manifest.folder, None) {
                            open_folder_path = Some(p);
                        }
                    }
                });
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .id_salt("history_timeline_scroll")
                    .show(ui, |ui| {
                        for snap in manifest.snapshots.iter().rev() {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!("v{}", snap.version))
                                            .strong()
                                            .color(theme::text()),
                                    );
                                    ui.label(
                                        RichText::new(snap.source.label().to_uppercase())
                                            .size(10.5)
                                            .strong()
                                            .color(snap.source.color()),
                                    );
                                    ui.label(
                                        RichText::new(&snap.created_at_local)
                                            .size(11.5)
                                            .color(theme::text()),
                                    )
                                    .on_hover_text(format!("UTC: {}", snap.created_at_utc));
                                    ui.label(
                                        RichText::new(format_size(snap.size_bytes))
                                            .size(11.0)
                                            .color(theme::text_dim()),
                                    );
                                    let short_sha = &snap.sha256[..snap.sha256.len().min(8)];
                                    let sha_txt = match snap.duplicate_of {
                                        Some(dup_v) => format!("sha256:{short_sha} (same as v{dup_v})"),
                                        None => format!("sha256:{short_sha}"),
                                    };
                                    ui.label(RichText::new(sha_txt).size(10.0).color(theme::text_dim()))
                                        .on_hover_text(&snap.sha256);
                                });

                                // Note display / inline edit.
                                let editing_this = self.history.editing_note_for.as_ref()
                                    == Some(&(manifest.folder.clone(), snap.version));
                                if editing_this {
                                    ui.horizontal(|ui| {
                                        ui.add(egui::TextEdit::singleline(&mut self.history.note_draft).desired_width(180.0));
                                        if ui.small_button("Save").clicked() {
                                            save_note = Some((
                                                manifest.folder.clone(),
                                                snap.version,
                                                self.history.note_draft.clone(),
                                            ));
                                        }
                                        if ui.small_button("Cancel").clicked() {
                                            self.history.editing_note_for = None;
                                        }
                                    });
                                } else if !snap.note.is_empty() {
                                    ui.label(RichText::new(&snap.note).size(11.5).italics().color(theme::text_dim()));
                                }

                                ui.horizontal_wrapped(|ui| {
                                    let confirming_restore = self.history.confirm_restore.as_ref()
                                        == Some(&(manifest.folder.clone(), snap.version));
                                    if confirming_restore {
                                        ui.label(RichText::new("Auto-backup current & restore?").size(11.0).color(theme::warn()));
                                        if ui.small_button("Confirm Restore").clicked() {
                                            do_restore = Some((manifest.folder.clone(), snap.version));
                                        }
                                        if ui.small_button("Cancel").clicked() {
                                            self.history.confirm_restore = None;
                                        }
                                    } else if ui.small_button("Restore").clicked() {
                                        self.history.confirm_restore = Some((manifest.folder.clone(), snap.version));
                                        self.history.confirm_delete = None;
                                    }

                                    if ui.small_button("Note").clicked() {
                                        self.history.editing_note_for = Some((manifest.folder.clone(), snap.version));
                                        self.history.note_draft = snap.note.clone();
                                    }

                                    if ui.small_button("Open Folder").clicked() {
                                        if let Ok(p) = resolve_history_path(&root, &manifest.folder, None) {
                                            open_folder_path = Some(p);
                                        }
                                    }

                                    let confirming_del = self.history.confirm_delete.as_ref()
                                        == Some(&(manifest.folder.clone(), snap.version));
                                    if confirming_del {
                                        if ui.small_button("Confirm Delete").clicked() {
                                            do_delete = Some((manifest.folder.clone(), snap.version));
                                        }
                                        if ui.small_button("Cancel").clicked() {
                                            self.history.confirm_delete = None;
                                        }
                                    } else if ui.small_button("Delete").clicked() {
                                        self.history.confirm_delete = Some((manifest.folder.clone(), snap.version));
                                        self.history.confirm_restore = None;
                                    }
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
            });

            if let Some(p) = open_folder_path {
                if let Err(e) = crate::autosave::open_folder(&p) {
                    self.history.set_status(format!("Could not open folder: {e}"), true);
                }
            }
            if let Some((folder, ver, note)) = save_note {
                self.history.editing_note_for = None;
                match update_snapshot_note(&root, &folder, ver, &note) {
                    Ok(()) => {
                        self.history.set_status(format!("Updated note for v{ver}"), false);
                        self.history.refresh();
                    }
                    Err(e) => self.history.set_status(format!("Note update failed: {e}"), true),
                }
            }
            if let Some((folder, ver)) = do_delete {
                self.history.confirm_delete = None;
                match delete_snapshot(&root, &folder, ver) {
                    Ok(()) => {
                        self.history.set_status(format!("Deleted snapshot v{ver}"), false);
                        self.history.refresh();
                    }
                    Err(e) => self.history.set_status(format!("Delete failed: {e}"), true),
                }
            }
            if let Some((folder, ver)) = do_restore {
                self.history.confirm_restore = None;
                self.restore_history_snapshot(&folder, ver);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_place_folders_and_blocks_traversal() {
        assert_eq!(place_folder_name("My Cool Game!", Some(12345)), "My_Cool_Game_12345");
        assert_eq!(place_folder_name("../../evil/path", Some(99)), "evil_path_99");
        assert_eq!(place_folder_name("...", None), "untitled_place");
        assert_eq!(place_folder_name("", Some(42)), "place_42");

        let root = std::env::temp_dir().join("rustudio-hist-sec-test");
        assert!(resolve_history_path(&root, "../escape", None).is_err());
        assert!(resolve_history_path(&root, "place_1", Some("../bad.rbxl")).is_err());
        assert!(resolve_history_path(&root, "a/b", None).is_err());
        assert!(resolve_history_path(&root, "place_1", Some("v0001.rbxl")).is_ok());
    }

    #[test]
    fn isolates_places_increments_versions_and_backs_up_before_restore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let (m1, s1) = save_snapshot(root, "Game Alpha", Some(101), Some(1), SnapshotSource::Publish, b"alpha-v1", "initial").unwrap();
        let (_, s2) = save_snapshot(root, "Game Alpha", Some(101), Some(1), SnapshotSource::Upload, b"alpha-v1", "dup test").unwrap();
        let (mb, sb1) = save_snapshot(root, "Game Beta", Some(202), Some(2), SnapshotSource::Publish, b"beta-v1", "").unwrap();

        assert_ne!(m1.folder, mb.folder);
        assert_eq!(s1.version, 1);
        assert_eq!(s2.version, 2);
        assert_eq!(s2.duplicate_of, Some(1));
        assert_eq!(sb1.version, 1);
        assert_eq!(s1.sha256.len(), 64);

        // Update note & verify manifest round-trip.
        update_snapshot_note(root, &m1.folder, 1, "renamed note").unwrap();
        let reloaded = load_manifest(root, &m1.folder).unwrap();
        assert_eq!(reloaded.snapshots[0].note, "renamed note");

        // Safe restore backs up current bytes as pre-restore (v3) before returning v1.
        let (backup, target, target_path) = prepare_safe_restore(
            root,
            &m1.folder,
            1,
            "Game Alpha",
            Some(101),
            Some(1),
            b"alpha-current-dirty",
        )
        .unwrap();
        assert_eq!(backup.source, SnapshotSource::PreRestore);
        assert_eq!(backup.version, 3);
        assert_eq!(target.version, 1);
        assert_eq!(std::fs::read(&target_path).unwrap(), b"alpha-v1");

        // Verify backup actually saved the dirty current bytes.
        let (_, _, bk_bytes) = read_verified_snapshot(root, &m1.folder, backup.version).unwrap();
        assert_eq!(bk_bytes, b"alpha-current-dirty");

        // Delete removes v2 cleanly.
        delete_snapshot(root, &m1.folder, 2).unwrap();
        let after_del = load_manifest(root, &m1.folder).unwrap();
        assert_eq!(after_del.snapshots.len(), 2);
        assert!(read_verified_snapshot(root, &m1.folder, 2).is_err());
    }
}

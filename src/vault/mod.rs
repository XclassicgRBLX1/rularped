//! Built-in Obsidian-style Markdown Vault (plain `.md` files compatible with
//! Obsidian and Git) with YAML frontmatter, `#tags`, `[[wikilinks]]`,
//! backlinks, full-text search, Daily Notes, `.trash/` + `.trash/history/`
//! backups, and an interactive graph view.
//!
//! Exposed to AI clients through the exact same `/__mcp/...` server via
//! `vault_*` tools in `src/mcp/`.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod ui;

pub const TRASH_DIR: &str = ".trash";
pub const HISTORY_SUBDIR: &str = "history";

/// Parsed metadata for one Markdown note.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMeta {
    pub frontmatter: HashMap<String, String>,
    pub tags: Vec<String>,
    pub wikilinks: Vec<String>,
    pub created_by: Option<String>,
    pub updated_at: Option<String>,
}

impl NoteMeta {
    /// Returns true if frontmatter marks this note as authored by an AI agent.
    pub fn is_ai_authored(&self) -> bool {
        self.created_by
            .as_deref()
            .is_some_and(|v| {
                let l = v.trim().to_ascii_lowercase();
                l == "ai" || l.contains("claude") || l.contains("mcp") || l.contains("assistant") || l.contains("agent")
            })
    }
}

/// Summary row for listings, search results, and UI sidebar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteSummary {
    /// Vault-relative POSIX path, e.g. `Daily/2026-12-29.md`.
    pub path: String,
    pub title: String,
    pub folder: String,
    pub tags: Vec<String>,
    pub outgoing_links: Vec<String>,
    pub created_by: Option<String>,
    pub updated_at: Option<String>,
    pub is_ai: bool,
    pub size_bytes: u64,
}

/// Full note payload returned by `vault_read_note`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteDetail {
    pub path: String,
    pub title: String,
    pub content: String,
    pub frontmatter: HashMap<String, String>,
    pub tags: Vec<String>,
    pub wikilinks: Vec<String>,
    pub backlinks: Vec<String>,
    pub created_by: Option<String>,
    pub updated_at: Option<String>,
    pub is_ai: bool,
}

/// Search match with a short excerpt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub snippet: String,
    pub match_line: Option<usize>,
}

/// Graph node for `vault_get_graph` and the interactive Graph View.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub tags: Vec<String>,
    pub created_by: Option<String>,
    pub is_ai: bool,
    pub link_count: usize,
}

/// Graph edge linking two notes via `[[wikilink]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
}

/// Full graph JSON returned by `vault_get_graph`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Runtime UI state for `Tab::Vault` (owned by `Editor`).
pub struct VaultState {
    pub root_override: Option<PathBuf>,
    pub path_input: String,
    pub search: String,
    pub folder_filter: Option<String>,
    pub tag_filter: Option<String>,
    pub selected_path: Option<String>,
    pub editor_text: String,
    pub dirty: bool,
    pub view_mode: VaultViewMode,
    pub new_note_name: String,
    pub confirm_delete: bool,
    pub status_msg: Option<(String, bool)>,
    pub notes: Vec<NoteSummary>,
    pub tags: Vec<(String, usize)>,
    pub backlinks: Vec<String>,
    pub graph: VaultGraph,
    pub graph_positions: HashMap<String, egui::Vec2>,
    pub graph_drag_node: Option<String>,
    pub needs_refresh: bool,
    #[cfg(not(target_arch = "wasm32"))]
    last_known_root: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VaultViewMode {
    Edit,
    #[default]
    Split,
    Preview,
    Graph,
}

impl Default for VaultState {
    fn default() -> Self {
        Self {
            root_override: None,
            path_input: String::new(),
            search: String::new(),
            folder_filter: None,
            tag_filter: None,
            selected_path: None,
            editor_text: String::new(),
            dirty: false,
            view_mode: VaultViewMode::Split,
            new_note_name: String::new(),
            confirm_delete: false,
            status_msg: None,
            notes: Vec::new(),
            tags: Vec::new(),
            backlinks: Vec::new(),
            graph: VaultGraph::default(),
            graph_positions: HashMap::new(),
            graph_drag_node: None,
            needs_refresh: true,
            #[cfg(not(target_arch = "wasm32"))]
            last_known_root: None,
        }
    }
}

impl VaultState {
    /// Resolves the active vault root directory for the current document/project.
    pub fn resolve_root(&self, doc_path: Option<&Path>, project_root: Option<&Path>) -> PathBuf {
        if let Some(ov) = &self.root_override {
            return ov.clone();
        }
        if let Some(proj) = project_root {
            return proj.join("vault");
        }
        if let Some(dp) = doc_path {
            if let Some(parent) = dp.parent() {
                if !parent.as_os_str().is_empty() {
                    return parent.join("vault");
                }
            }
        }
        rustudio_core::paths::data().join("rustudio").join("vault")
    }

    pub fn set_root(&mut self, dir: PathBuf) {
        self.root_override = Some(dir.clone());
        self.path_input = dir.display().to_string();
        self.selected_path = None;
        self.editor_text.clear();
        self.dirty = false;
        self.confirm_delete = false;
        self.graph_positions.clear();
        self.needs_refresh = true;
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_err: bool) {
        self.status_msg = Some((msg.into(), is_err));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn refresh_for_root(&mut self, root: &Path) {
        if self.last_known_root.as_deref() != Some(root) {
            self.last_known_root = Some(root.to_path_buf());
            self.path_input = root.display().to_string();
            self.graph_positions.clear();
        }
        match list_notes(root, None, None) {
            Ok(all) => {
                self.tags = compute_tags(&all);
                self.graph = build_graph_from_notes(&all);
                self.notes = all;
                if let Some(sel) = self.selected_path.clone() {
                    if let Ok(detail) = read_note(root, &sel) {
                        self.backlinks = detail.backlinks;
                    } else {
                        self.backlinks.clear();
                    }
                } else {
                    self.backlinks.clear();
                }
            }
            Err(e) => {
                self.set_status(format!("Vault scan failed: {e}"), true);
            }
        }
        self.needs_refresh = false;
    }
}

// ------------------------------------------------------------ Path safety

/// Validates and normalizes a vault-relative note path into POSIX form (`Folder/Note.md`).
/// Rejects empty strings, null bytes, absolute paths, drive letters, `.` / `..`,
/// and any attempt to address `.trash` directly.
pub fn sanitize_rel_path(raw: &str, ensure_md: bool) -> Result<String, String> {
    if raw.contains('\0') {
        return Err("Invalid note path: contains null byte".into());
    }
    let replaced = raw.trim().replace('\\', "/");
    let stripped = replaced.trim_matches('/');
    if stripped.is_empty() {
        return Err("Invalid note path: path is empty".into());
    }
    // Reject Windows drive prefixes like "C:/..."
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err("Invalid note path: absolute drive path is not allowed".into());
    }
    if replaced.starts_with('/') {
        return Err("Invalid note path: absolute paths are not allowed".into());
    }

    let mut clean_parts: Vec<&str> = Vec::new();
    for seg in stripped.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            return Err(format!("Invalid note path segment in \"{raw}\""));
        }
        if s == ".." {
            return Err("Invalid note path: path traversal (\"..\") is not allowed".into());
        }
        if s.eq_ignore_ascii_case(TRASH_DIR) && clean_parts.is_empty() {
            return Err("Invalid note path: .trash is reserved for deleted notes and backups".into());
        }
        if s.contains(':') || s.contains('*') || s.contains('?') || s.contains('"') || s.contains('<') || s.contains('>') || s.contains('|') {
            return Err(format!("Invalid character in note path \"{raw}\""));
        }
        clean_parts.push(s);
    }

    let mut joined = clean_parts.join("/");
    if ensure_md && !joined.to_ascii_lowercase().ends_with(".md") {
        joined.push_str(".md");
    }
    Ok(joined)
}

/// Validates a folder filter path (optional, allows empty meaning root).
pub fn sanitize_folder_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    sanitize_rel_path(trimmed, false)
}

/// Resolves `rel_path` strictly inside `root`, rejecting any escape via `..`
/// or symlinks pointing outside the canonical vault root.
pub fn resolve_vault_path(root: &Path, raw: &str, ensure_md: bool) -> Result<(String, PathBuf), String> {
    let rel = sanitize_rel_path(raw, ensure_md)?;
    let mut full = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err("Invalid note path: traversal blocked".into());
        }
        full.push(part);
    }

    // Double-check lexical components never climb above root.
    if full
        .strip_prefix(root)
        .map_err(|_| "Resolved note path escaped vault root".to_string())?
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err("Resolved note path escaped vault root".into());
    }

    // Canonical symlink guard when root exists on disk.
    if let Ok(canon_root) = root.canonicalize() {
        let mut check = full.as_path();
        while !check.exists() {
            match check.parent() {
                Some(p) if p != check => check = p,
                _ => break,
            }
        }
        if let Ok(canon_check) = check.canonicalize() {
            if !canon_check.starts_with(&canon_root) {
                return Err("Refused symlink escape outside vault root".into());
            }
        }
    }

    Ok((rel, full))
}

/// Converts a vault-relative path into its human title (file stem).
pub fn note_title(rel_path: &str) -> String {
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    name.strip_suffix(".md")
        .or_else(|| name.strip_suffix(".MD"))
        .unwrap_or(name)
        .to_string()
}

/// Returns parent folder of a vault-relative POSIX path (`""` for root).
pub fn note_folder(rel_path: &str) -> String {
    match rel_path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

/// Returns today's Daily Note path: `Daily/YYYY-MM-DD.md`.
pub fn daily_note_path() -> String {
    let date = chrono::Local::now().format("%Y-%m-%d");
    format!("Daily/{date}.md")
}

// ------------------------------------------------------- Markdown parsing

/// Splits optional YAML frontmatter (`---\n...\n---\n`) from the body.
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let src = text.strip_prefix('\u{feff}').unwrap_or(text);
    let after_open = if let Some(r) = src.strip_prefix("---\r\n") {
        r
    } else if let Some(r) = src.strip_prefix("---\n") {
        r
    } else {
        return (None, src);
    };

    let mut offset = 0usize;
    for line in after_open.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            let fm = &after_open[..offset];
            let body = &after_open[offset + line.len()..];
            return (Some(fm), body);
        }
        offset += line.len();
    }
    (None, src)
}

/// Parses frontmatter key/value pairs, YAML tags, inline `#tags`, and `[[wikilinks]]`.
pub fn parse_note_meta(text: &str) -> NoteMeta {
    let mut meta = NoteMeta::default();
    let mut tag_set: BTreeSet<String> = BTreeSet::new();
    let mut link_set: Vec<String> = Vec::new();
    let mut seen_links: HashSet<String> = HashSet::new();

    let (fm_opt, body) = split_frontmatter(text);
    if let Some(fm) = fm_opt {
        let mut in_tags_list = false;
        for raw_line in fm.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if in_tags_list {
                if let Some(item) = line.strip_prefix("- ") {
                    let t = normalize_tag(item.trim().trim_matches(['"', '\'']));
                    if !t.is_empty() {
                        tag_set.insert(t);
                    }
                    continue;
                } else {
                    in_tags_list = false;
                }
            }
            let Some((k, v_raw)) = line.split_once(':') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v_raw.trim().trim_matches(['"', '\'']).to_string();
            if key == "tags" || key == "tag" {
                let inner = val.trim();
                if inner.is_empty() {
                    in_tags_list = true;
                } else if let Some(list) = inner.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    for part in list.split(',') {
                        let t = normalize_tag(part.trim().trim_matches(['"', '\'']));
                        if !t.is_empty() {
                            tag_set.insert(t);
                        }
                    }
                } else {
                    for part in inner.split([',', ' ']) {
                        let t = normalize_tag(part);
                        if !t.is_empty() {
                            tag_set.insert(t);
                        }
                    }
                }
            }
            if key == "created_by" && !val.is_empty() {
                meta.created_by = Some(val.clone());
            } else if key == "updated_at" && !val.is_empty() {
                meta.updated_at = Some(val.clone());
            }
            meta.frontmatter.insert(key, val);
        }
    }

    // Parse inline #tags and [[wikilinks]] outside fenced and inline code.
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = strip_inline_code(line);
        extract_wikilinks(&cleaned, &mut link_set, &mut seen_links);
        extract_inline_tags(&cleaned, &mut tag_set);
    }

    meta.tags = tag_set.into_iter().collect();
    meta.wikilinks = link_set;
    meta
}

fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if !in_code {
            out.push(ch);
        } else {
            out.push(' ');
        }
    }
    out
}

fn extract_wikilinks(line: &str, out: &mut Vec<String>, seen: &mut HashSet<String>) {
    let mut rest = line;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let raw_inner = after[..end].trim();
        let target = raw_inner
            .split('|')
            .next()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or("")
            .trim();
        if !target.is_empty() {
            let key = target.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(target.to_string());
            }
        }
        rest = &after[end + 2..];
    }
}

pub fn normalize_tag_public(raw: &str) -> String {
    normalize_tag(raw)
}

fn normalize_tag(raw: &str) -> String {
    let t = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if t.is_empty() {
        return String::new();
    }
    if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '/')
        && t.chars().any(|c| c.is_ascii_alphabetic())
    {
        t
    } else {
        String::new()
    }
}

fn extract_inline_tags(line: &str, out: &mut BTreeSet<String>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let prev_ok = i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || matches!(bytes[i - 1], b'(' | b'[' | b',' | b';' | b':');
            if prev_ok {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'_' | b'-' | b'/'))
                {
                    end += 1;
                }
                if end > start {
                    // Skip markdown headings like "# Title" (next char is space) and pure numbers "#123".
                    let candidate = &line[start..end];
                    let norm = normalize_tag(candidate);
                    if !norm.is_empty() {
                        out.insert(norm);
                    }
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

/// Inserts or updates keys inside YAML frontmatter, preserving existing fields.
pub fn upsert_frontmatter(text: &str, updates: &[(&str, &str)], preserve_existing: &[&str]) -> String {
    let (fm_opt, body) = split_frontmatter(text);
    let mut lines: Vec<String> = fm_opt
        .map(|fm| fm.lines().map(|l| l.trim_end_matches('\r').to_string()).collect())
        .unwrap_or_default();

    for (key, val) in updates {
        let prefix = format!("{key}:");
        let existing_idx = lines.iter().position(|l| {
            let t = l.trim_start();
            t.len() >= prefix.len() && t[..prefix.len()].eq_ignore_ascii_case(&prefix)
        });
        if let Some(idx) = existing_idx {
            if !preserve_existing.iter().any(|k| k.eq_ignore_ascii_case(key)) {
                lines[idx] = format!("{key}: {val}");
            }
        } else {
            lines.push(format!("{key}: {val}"));
        }
    }

    let mut out = String::new();
    out.push_str("---\n");
    for l in lines {
        if !l.trim().is_empty() {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out.push_str("---\n");
    if !body.is_empty() && !body.starts_with('\n') {
        out.push('\n');
    }
    out.push_str(body);
    out
}

pub fn utc_now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

// ------------------------------------------------------ Disk operations

#[cfg(not(target_arch = "wasm32"))]
fn collect_md_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            // Skip reserved trash and hidden git/obsidian metadata dirs.
            if name == TRASH_DIR || name == ".git" || name == ".obsidian" {
                continue;
            }
            collect_md_files(root, &p, out)?;
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            if p.starts_with(root) {
                out.push(p);
            }
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn rel_posix(root: &Path, full: &Path) -> Option<String> {
    let rel = full.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

#[cfg(not(target_arch = "wasm32"))]
fn timestamp_slug() -> String {
    chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string()
}

#[cfg(not(target_arch = "wasm32"))]
fn backup_to_history(root: &Path, rel_path: &str, full: &Path) -> Result<Option<PathBuf>, String> {
    if !full.exists() {
        return Ok(None);
    }
    let safe_dir_name = rel_path.replace('/', "__").replace('\\', "__");
    let backup_dir = root.join(TRASH_DIR).join(HISTORY_SUBDIR).join(safe_dir_name);
    std::fs::create_dir_all(&backup_dir).map_err(|e| format!("{}: {e}", backup_dir.display()))?;
    let mut dest = backup_dir.join(format!("{}.md", timestamp_slug()));
    let mut seq = 1u32;
    while dest.exists() {
        dest = backup_dir.join(format!("{}_{seq}.md", timestamp_slug()));
        seq += 1;
    }
    std::fs::copy(full, &dest).map_err(|e| format!("Backup failed: {e}"))?;
    Ok(Some(dest))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_atomic(dest: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = dest.with_extension("md.tmp");
    std::fs::write(&tmp, content.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", dest.display())
    })?;
    Ok(())
}

/// Lists Markdown notes inside `root`, optionally filtered by `folder` prefix and `#tag`.
#[cfg(not(target_arch = "wasm32"))]
pub fn list_notes(
    root: &Path,
    folder: Option<&str>,
    tag: Option<&str>,
) -> Result<Vec<NoteSummary>, String> {
    let folder_norm = match folder {
        Some(f) if !f.trim().is_empty() => Some(sanitize_folder_path(f)?.to_ascii_lowercase()),
        _ => None,
    };
    let tag_norm = tag
        .map(normalize_tag)
        .filter(|t| !t.is_empty());

    let mut files = Vec::new();
    collect_md_files(root, root, &mut files)?;
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let Some(rel) = rel_posix(root, &file) else { continue };
        let note_dir = note_folder(&rel);
        if let Some(ref f) = folder_norm {
            let dir_l = note_dir.to_ascii_lowercase();
            if dir_l != *f && !dir_l.starts_with(&format!("{f}/")) {
                continue;
            }
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let meta = parse_note_meta(&text);
        if let Some(ref t) = tag_norm {
            if !meta.tags.iter().any(|nt| nt == t || nt.starts_with(&format!("{t}/"))) {
                continue;
            }
        }
        let size_bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(text.len() as u64);
        let is_ai = meta.is_ai_authored();
        out.push(NoteSummary {
            title: note_title(&rel),
            folder: note_dir,
            path: rel,
            tags: meta.tags,
            outgoing_links: meta.wikilinks,
            created_by: meta.created_by,
            updated_at: meta.updated_at,
            is_ai,
            size_bytes,
        });
    }
    out.sort_by(|a, b| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()));
    Ok(out)
}

/// Counts notes per `#tag`, sorted by descending count then tag name.
pub fn compute_tags(notes: &[NoteSummary]) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for n in notes {
        for t in &n.tags {
            *counts.entry(t.clone()).or_insert(0) += 1;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

#[cfg(not(target_arch = "wasm32"))]
pub fn list_tags(root: &Path) -> Result<Vec<(String, usize)>, String> {
    Ok(compute_tags(&list_notes(root, None, None)?))
}

fn resolve_link_target(target: &str, notes: &[NoteSummary]) -> Option<String> {
    let t = target.trim().replace('\\', "/");
    let t_low = t.to_ascii_lowercase();
    let t_md = if t_low.ends_with(".md") { t_low.clone() } else { format!("{t_low}.md") };

    // Exact relative path match first.
    if let Some(n) = notes.iter().find(|n| n.path.to_ascii_lowercase() == t_md) {
        return Some(n.path.clone());
    }
    // Exact title / stem match.
    notes
        .iter()
        .find(|n| n.title.to_ascii_lowercase() == t_low)
        .map(|n| n.path.clone())
}

/// Builds a graph of notes and resolved `[[wikilink]]` edges.
pub fn build_graph_from_notes(notes: &[NoteSummary]) -> VaultGraph {
    let mut degree: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut seen_edges: HashSet<(String, String)> = HashSet::new();

    for n in notes {
        for link in &n.outgoing_links {
            if let Some(target_path) = resolve_link_target(link, notes) {
                if target_path != n.path && seen_edges.insert((n.path.clone(), target_path.clone())) {
                    *degree.entry(n.path.clone()).or_insert(0) += 1;
                    *degree.entry(target_path.clone()).or_insert(0) += 1;
                    edges.push(GraphEdge {
                        source: n.path.clone(),
                        target: target_path,
                    });
                }
            }
        }
    }

    let nodes = notes
        .iter()
        .map(|n| GraphNode {
            id: n.path.clone(),
            title: n.title.clone(),
            folder: n.folder.clone(),
            tags: n.tags.clone(),
            created_by: n.created_by.clone(),
            is_ai: n.is_ai,
            link_count: degree.get(&n.path).copied().unwrap_or(0),
        })
        .collect();

    VaultGraph { nodes, edges }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn get_graph(root: &Path) -> Result<VaultGraph, String> {
    Ok(build_graph_from_notes(&list_notes(root, None, None)?))
}

/// Resolves a note by vault-relative path OR note title, returning content,
/// outgoing `[[wikilinks]]`, and backlinks.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_note(root: &Path, path_or_title: &str) -> Result<NoteDetail, String> {
    let all = list_notes(root, None, None)?;
    let trimmed = path_or_title.trim();
    if trimmed.is_empty() {
        return Err("Missing note path or title".into());
    }
    // Always reject traversal attempts even for read lookups.
    if trimmed.contains("..") || trimmed.contains('\0') {
        return Err("Invalid note path: path traversal is not allowed".into());
    }

    let matched_rel = if let Ok((rel, full)) = resolve_vault_path(root, trimmed, true) {
        if full.is_file() {
            rel
        } else {
            resolve_link_target(trimmed, &all)
                .ok_or_else(|| format!("Note not found: \"{trimmed}\""))?
        }
    } else {
        return Err(format!("Invalid note path: \"{trimmed}\""));
    };

    let (rel, full) = resolve_vault_path(root, &matched_rel, true)?;
    let content = std::fs::read_to_string(&full)
        .map_err(|e| format!("Could not read \"{rel}\": {e}"))?;
    let meta = parse_note_meta(&content);
    let backlinks: Vec<String> = all
        .iter()
        .filter(|n| {
            n.path != rel
                && n.outgoing_links
                    .iter()
                    .any(|lnk| resolve_link_target(lnk, &all).as_deref() == Some(rel.as_str()))
        })
        .map(|n| n.path.clone())
        .collect();

    Ok(NoteDetail {
        title: note_title(&rel),
        is_ai: meta.is_ai_authored(),
        path: rel,
        content,
        frontmatter: meta.frontmatter,
        tags: meta.tags,
        wikilinks: meta.wikilinks,
        backlinks,
        created_by: meta.created_by,
        updated_at: meta.updated_at,
    })
}

/// Full-text and `#tag` search across all vault notes.
#[cfg(not(target_arch = "wasm32"))]
pub fn search_notes(root: &Path, query: &str) -> Result<Vec<SearchHit>, String> {
    let mut tag_terms = Vec::new();
    let mut text_terms = Vec::new();
    for tok in query.split_whitespace() {
        if let Some(t) = tok.strip_prefix('#') {
            let norm = normalize_tag(t);
            if !norm.is_empty() {
                tag_terms.push(norm);
            }
        } else {
            text_terms.push(tok.to_ascii_lowercase());
        }
    }

    let all = list_notes(root, None, None)?;
    let mut hits = Vec::new();
    for n in all {
        if !tag_terms.iter().all(|req_t| n.tags.iter().any(|nt| nt == req_t || nt.starts_with(&format!("{req_t}/")))) {
            continue;
        }
        let Ok((_, full)) = resolve_vault_path(root, &n.path, true) else { continue };
        let Ok(content) = std::fs::read_to_string(&full) else { continue };
        let content_low = content.to_ascii_lowercase();
        let title_low = n.title.to_ascii_lowercase();
        let path_low = n.path.to_ascii_lowercase();
        if !text_terms
            .iter()
            .all(|term| content_low.contains(term) || title_low.contains(term) || path_low.contains(term))
        {
            continue;
        }
        let (match_line, snippet) = if let Some(first) = text_terms.first() {
            content
                .lines()
                .enumerate()
                .find(|(_, line)| line.to_ascii_lowercase().contains(first))
                .map(|(i, line)| (Some(i + 1), truncate_chars(line.trim(), 160)))
                .unwrap_or_else(|| (None, first_excerpt(&content)))
        } else {
            (None, first_excerpt(&content))
        };
        hits.push(SearchHit {
            path: n.path,
            title: n.title,
            tags: n.tags,
            snippet,
            match_line,
        });
    }
    Ok(hits)
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn first_excerpt(content: &str) -> String {
    let (_, body) = split_frontmatter(content);
    let line = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    truncate_chars(line, 160)
}

/// Creates a new note in the vault, setting `created_by` and `updated_at` frontmatter.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_note(
    root: &Path,
    raw_path: &str,
    content: &str,
    created_by: &str,
) -> Result<String, String> {
    let (rel, full) = resolve_vault_path(root, raw_path, true)?;
    if full.exists() {
        return Err(format!("Note already exists: \"{rel}\" (use vault_update_note to overwrite)"));
    }
    let now = utc_now_iso();
    let final_text = upsert_frontmatter(
        content,
        &[("created_by", created_by), ("updated_at", &now)],
        &["created_by"],
    );
    write_atomic(&full, &final_text)?;
    Ok(rel)
}

/// Overwrites an existing note (or creates it if missing), backing up the previous
/// version into `.trash/history/` first.
#[cfg(not(target_arch = "wasm32"))]
pub fn update_note(
    root: &Path,
    raw_path: &str,
    content: &str,
    updated_by: Option<&str>,
) -> Result<(String, Option<PathBuf>), String> {
    let (rel, full) = resolve_vault_path(root, raw_path, true)?;
    let backup = backup_to_history(root, &rel, &full)?;
    let now = utc_now_iso();
    let final_text = if let Some(author) = updated_by {
        upsert_frontmatter(
            content,
            &[("created_by", author), ("updated_at", &now)],
            &["created_by"],
        )
    } else {
        content.to_string()
    };
    write_atomic(&full, &final_text)?;
    Ok((rel, backup))
}

/// Appends text to an existing note (backing up previous version to `.trash/history/`),
/// or creates the note if it does not exist yet.
#[cfg(not(target_arch = "wasm32"))]
pub fn append_note(
    root: &Path,
    raw_path: &str,
    addition: &str,
    author: &str,
) -> Result<(String, Option<PathBuf>), String> {
    let (rel, full) = resolve_vault_path(root, raw_path, true)?;
    let backup = backup_to_history(root, &rel, &full)?;
    let now = utc_now_iso();
    let base = if full.exists() {
        std::fs::read_to_string(&full).map_err(|e| format!("{}: {e}", full.display()))?
    } else {
        String::new()
    };
    let mut combined = base;
    if !combined.is_empty() && !combined.ends_with('\n') {
        combined.push('\n');
    }
    combined.push_str(addition);
    if !combined.ends_with('\n') {
        combined.push('\n');
    }
    let final_text = upsert_frontmatter(
        &combined,
        &[("created_by", author), ("updated_at", &now)],
        &["created_by"],
    );
    write_atomic(&full, &final_text)?;
    Ok((rel, backup))
}

/// Moves a note safely into `.trash/` (never permanently deletes).
#[cfg(not(target_arch = "wasm32"))]
pub fn delete_note(root: &Path, raw_path: &str) -> Result<(String, PathBuf), String> {
    let (rel, full) = resolve_vault_path(root, raw_path, true)?;
    if !full.is_file() {
        return Err(format!("Note not found: \"{rel}\""));
    }
    let trash_dir = root.join(TRASH_DIR);
    std::fs::create_dir_all(&trash_dir).map_err(|e| format!("{}: {e}", trash_dir.display()))?;
    let safe_name = rel.replace('/', "__").replace('\\', "__");
    let mut dest = trash_dir.join(format!("{}_{safe_name}", timestamp_slug()));
    let mut seq = 1u32;
    while dest.exists() {
        dest = trash_dir.join(format!("{}_{seq}_{safe_name}", timestamp_slug()));
        seq += 1;
    }
    if std::fs::rename(&full, &dest).is_err() {
        std::fs::copy(&full, &dest).map_err(|e| format!("Failed moving to .trash: {e}"))?;
        std::fs::remove_file(&full).map_err(|e| format!("Failed removing original after trash copy: {e}"))?;
    }
    Ok((rel, dest))
}

/// Ensures today's Daily Note (`Daily/YYYY-MM-DD.md`) exists and returns its relative path.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_or_create_daily(root: &Path) -> Result<String, String> {
    let rel = daily_note_path();
    let (_, full) = resolve_vault_path(root, &rel, true)?;
    if !full.exists() {
        let date = chrono::Local::now().format("%Y-%m-%d");
        let template = format!("# {date}\n\n#daily\n\n## Notes\n\n");
        let _ = create_note(root, &rel, &template, "user")?;
    }
    Ok(rel)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn folder_tree(notes: &[NoteSummary]) -> BTreeMap<String, Vec<usize>> {
    let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, n) in notes.iter().enumerate() {
        map.entry(n.folder.clone()).or_default().push(idx);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_tags_and_wikilinks_skipping_code() {
        let md = r#"---
created_by: ai
updated_at: 2026-12-29T00:00:00Z
tags: [combat, systems/weapons]
---
# Main Heading

Working on [[Combat System|combat]] and [[Daily/2026-12-29#Notes]].
Tags: #gameplay #Balance/v2 #123

```md
#notatag
[[IgnoredLink]]
```

Inline `#also_ignored` and `[[IgnoredInline]]`.
"#;
        let meta = parse_note_meta(md);
        assert!(meta.is_ai_authored());
        assert_eq!(meta.created_by.as_deref(), Some("ai"));
        assert_eq!(meta.updated_at.as_deref(), Some("2026-12-29T00:00:00Z"));
        assert!(meta.tags.contains(&"combat".to_string()));
        assert!(meta.tags.contains(&"systems/weapons".to_string()));
        assert!(meta.tags.contains(&"gameplay".to_string()));
        assert!(meta.tags.contains(&"balance/v2".to_string()));
        assert!(!meta.tags.contains(&"notatag".to_string()));
        assert!(!meta.tags.contains(&"also_ignored".to_string()));
        assert!(!meta.tags.contains(&"123".to_string()));
        assert_eq!(meta.wikilinks, vec!["Combat System", "Daily/2026-12-29"]);
    }

    #[test]
    fn blocks_path_traversal_and_trash_writes() {
        let root = std::env::temp_dir().join(format!("rustudio-vault-sec-{}", std::process::id()));
        assert!(resolve_vault_path(&root, "../secret.md", true).is_err());
        assert!(resolve_vault_path(&root, "Notes/../../etc/passwd", true).is_err());
        assert!(resolve_vault_path(&root, "/etc/passwd", true).is_err());
        assert!(resolve_vault_path(&root, "C:/Windows/win.ini", true).is_err());
        assert!(resolve_vault_path(&root, ".trash/hack.md", true).is_err());
        assert!(resolve_vault_path(&root, "bad\0name.md", true).is_err());
        let (rel, full) = resolve_vault_path(&root, "Design/Weapons", true).unwrap();
        assert_eq!(rel, "Design/Weapons.md");
        assert!(full.starts_with(&root));
    }

    #[test]
    fn create_update_append_delete_keep_backups_and_graph() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let p1 = create_note(root, "Design/Core Loop", "See [[Weapons]] #design", "user").unwrap();
        let p2 = create_note(root, "Design/Weapons", "Sword stats #combat", "ai").unwrap();
        assert_eq!(p1, "Design/Core Loop.md");
        assert_eq!(p2, "Design/Weapons.md");

        // Duplicate create refused.
        assert!(create_note(root, "Design/Weapons", "oops", "ai").is_err());

        // Update backs up previous version to .trash/history/.
        let (_, backup) = update_note(root, "Design/Weapons", "Sword + Bow #combat #items", Some("ai")).unwrap();
        let backup = backup.expect("backup must be created on update");
        assert!(backup.starts_with(root.join(TRASH_DIR).join(HISTORY_SUBDIR)));
        assert!(std::fs::read_to_string(&backup).unwrap().contains("Sword stats"));

        // Append updates content and preserves created_by.
        let (_, append_bk) = append_note(root, "Design/Weapons", "\nAdded [[Core Loop]]", "user").unwrap();
        assert!(append_bk.is_some());

        let detail = read_note(root, "Weapons").unwrap();
        assert!(detail.is_ai);
        assert!(detail.content.contains("Sword + Bow"));
        assert!(detail.backlinks.contains(&"Design/Core Loop.md".to_string()));

        // Search and tag list.
        let hits = search_notes(root, "#combat Bow").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "Design/Weapons.md");
        let tags = list_tags(root).unwrap();
        assert!(tags.iter().any(|(t, c)| t == "combat" && *c == 1));

        // Graph links both ways.
        let graph = get_graph(root).unwrap();
        assert_eq!(graph.nodes.len(), 2);
        assert_eq!(graph.edges.len(), 2);

        // Delete moves to .trash/ instead of destroying.
        let (_, trashed) = delete_note(root, "Design/Core Loop").unwrap();
        assert!(trashed.starts_with(root.join(TRASH_DIR)));
        assert!(trashed.exists());
        assert!(read_note(root, "Design/Core Loop").is_err());
    }
}

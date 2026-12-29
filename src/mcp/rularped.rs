//! Rularped Expanded MCP Capabilities, Scene-State Cache, and Usage Tracking.
//!
//! Merged directly into Rustudio's existing `/__mcp/...` server (preserving the
//! existing Android self-hosted HTTPS relay, auth, and tool groups).
//! Every tool executes real deterministic scene operations and returns compact
//! structured JSON results.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use glam::{Mat3, Vec3};
use rbx_dom_weak::types::{CFrame, Ref, Variant};
use rbx_dom_weak::{ustr, InstanceBuilder};
use rustudio_core::time::Duration;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use super::exec::{req, s};
use super::server::ToolResult;
use super::{tree, Op, Step};
use crate::app::Editor;

pub const MAX_BATCH_EDITS: usize = 4096;
pub const MAX_INSPECT_OBJECTS: usize = 128;

/// Live measured MCP usage counters (never invents provider token counts).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct McpUsageStats {
    pub mcp_calls: u64,
    pub cache_hits: u64,
    pub transactions: u64,
    pub batched_edits: u64,
    pub visual_inspections: u64,
    pub screenshots: u64,
    pub failed_ops: u64,
    pub per_tool: BTreeMap<String, u64>,
}

impl McpUsageStats {
    pub fn record_call(&mut self, tool: &str, ok: bool) {
        self.mcp_calls = self.mcp_calls.saturating_add(1);
        *self.per_tool.entry(tool.to_string()).or_insert(0) += 1;
        if !ok {
            self.failed_ops = self.failed_ops.saturating_add(1);
        }
        if tool == "screenshot" || tool == "frame_shot" || tool == "shot_path" {
            self.screenshots = self.screenshots.saturating_add(1);
        }
        if tool == "inspect_four_angles" {
            self.visual_inspections = self.visual_inspections.saturating_add(1);
        }
    }

    pub fn record_tx(&mut self, applied_edits: usize) {
        self.transactions = self.transactions.saturating_add(1);
        self.batched_edits = self.batched_edits.saturating_add(applied_edits as u64);
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn to_json(&self, doc_id: u64, doc_rev: u64, cached_entries: usize) -> J {
        json!({
            "mcp_calls": self.mcp_calls,
            "cache_hits": self.cache_hits,
            "transactions": self.transactions,
            "batched_edits": self.batched_edits,
            "visual_inspections": self.visual_inspections,
            "screenshots": self.screenshots,
            "failed_ops": self.failed_ops,
            "scene_doc_id": doc_id,
            "scene_revision": doc_rev,
            "cached_entries": cached_entries,
            "per_tool": self.per_tool,
            "token_note": "Model token counts are only available from your external AI provider; Rularped never fabricates token or quota numbers.",
        })
    }
}

/// Revision-keyed cache for expensive read-only inspections and 4-angle captures.
#[derive(Clone, Debug, Default)]
pub struct SceneInspectionCache {
    pub doc_id: u64,
    pub revision: u64,
    pub json_cache: HashMap<String, J>,
    pub four_angle_meta: HashMap<String, J>,
}

impl SceneInspectionCache {
    pub fn ensure_fresh(&mut self, doc_id: u64, revision: u64) {
        if self.doc_id != doc_id || self.revision != revision {
            self.doc_id = doc_id;
            self.revision = revision;
            self.json_cache.clear();
            self.four_angle_meta.clear();
        }
    }

    pub fn len(&self) -> usize {
        self.json_cache.len() + self.four_angle_meta.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Saved editor camera state restored after temporary 4-angle inspection.
#[derive(Clone, Copy, Debug)]
pub struct SavedCamera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub focus: Vec3,
}

fn parse_vec3(v: Option<&J>) -> Option<Vec3> {
    let arr = v?.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    let x = arr[0].as_f64()? as f32;
    let y = arr[1].as_f64()? as f32;
    let z = arr[2].as_f64()? as f32;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    Some(Vec3::new(x, y, z))
}

fn cframe_to_mat3(cf: &CFrame) -> Mat3 {
    let o = cf.orientation;
    Mat3::from_cols(
        Vec3::new(o.x.x, o.y.x, o.z.x),
        Vec3::new(o.x.y, o.y.y, o.z.y),
        Vec3::new(o.x.z, o.y.z, o.z.z),
    )
}

fn mat3_to_cframe(pos: Vec3, m: Mat3) -> CFrame {
    use rbx_dom_weak::types::{Matrix3, Vector3};
    let c0 = m.col(0);
    let c1 = m.col(1);
    let c2 = m.col(2);
    CFrame {
        position: Vector3::new(pos.x, pos.y, pos.z),
        orientation: Matrix3::new(
            Vector3::new(c0.x, c1.x, c2.x),
            Vector3::new(c0.y, c1.y, c2.y),
            Vector3::new(c0.z, c1.z, c2.z),
        ),
    }
}

fn mat3_to_euler_deg(m: Mat3) -> [f32; 3] {
    let (y, x, z) = m.to_euler(glam::EulerRot::YXZ);
    [round3(x.to_degrees()), round3(y.to_degrees()), round3(z.to_degrees())]
}

fn round3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

fn vec3_json(v: Vec3) -> J {
    json!([round3(v.x), round3(v.y), round3(v.z)])
}

/// Computes exact AABB overlap depth (`> 0`) or separation gap (`< 0` as positive gap).
pub fn aabb_gap_and_overlap(a_min: Vec3, a_max: Vec3, b_min: Vec3, b_max: Vec3) -> (bool, f32, Vec3, f32) {
    let overlap_axis = Vec3::new(
        (a_max.x.min(b_max.x) - a_min.x.max(b_min.x)).max(0.0),
        (a_max.y.min(b_max.y) - a_min.y.max(b_min.y)).max(0.0),
        (a_max.z.min(b_max.z) - a_min.z.max(b_min.z)).max(0.0),
    );
    let intersects = overlap_axis.x > 0.0 && overlap_axis.y > 0.0 && overlap_axis.z > 0.0;
    let sep = Vec3::new(
        (b_min.x - a_max.x).max(a_min.x - b_max.x).max(0.0),
        (b_min.y - a_max.y).max(a_min.y - b_max.y).max(0.0),
        (b_min.z - a_max.z).max(a_min.z - b_max.z).max(0.0),
    );
    let gap = sep.length();
    let volume = overlap_axis.x * overlap_axis.y * overlap_axis.z;
    (intersects, round3(gap), overlap_axis, round3(volume))
}

impl Editor {
    fn save_editor_camera(&self) -> SavedCamera {
        let cam = &self.game.cam;
        SavedCamera {
            pos: cam.pos,
            yaw: cam.yaw,
            pitch: cam.pitch,
            focus: cam.focus,
        }
    }

    pub(crate) fn restore_editor_camera(&mut self, saved: SavedCamera) {
        let cam = &mut self.game.cam;
        cam.pos = saved.pos;
        cam.yaw = saved.yaw;
        cam.pitch = saved.pitch;
        cam.focus = saved.focus;
    }

    /// Dispatches Rularped's expanded MCP tools.
    pub(crate) fn rularped_mcp_call(&mut self, tool: &str, a: &J) -> Result<Step, String> {
        let doc_id = self.game.doc.id;
        let doc_rev = self.game.doc.revision;
        self.mcp.scene_cache.ensure_fresh(doc_id, doc_rev);

        match tool {
            "inspect_objects" => self.mcp_inspect_objects(a).map(Into::into),
            "measure_scene" => self.mcp_measure_scene(a).map(Into::into),
            "inspect_hierarchy" => self.mcp_inspect_hierarchy(a).map(Into::into),
            "batch_edit" => self.mcp_writable().and_then(|_| self.mcp_batch_edit(a)).map(Into::into),
            "group_transform" => self.mcp_writable().and_then(|_| self.mcp_group_transform(a)).map(Into::into),
            "lighting_control" => self.mcp_lighting_control(a).map(Into::into),
            "material_batch" => self.mcp_writable().and_then(|_| self.mcp_material_batch(a)).map(Into::into),
            #[cfg(not(target_arch = "wasm32"))]
            "inspect_four_angles" => self.mcp_inspect_four_angles(a),
            "mcp_usage_stats" => {
                let reset = a.get("reset").and_then(|v| v.as_bool()).unwrap_or(false);
                let out = self.mcp.usage.to_json(doc_id, doc_rev, self.mcp.scene_cache.len());
                if reset {
                    self.mcp.usage.reset();
                }
                Ok(ToolResult::json(&out).into())
            }
            _ => Err(format!("Unknown Rularped MCP tool: {tool}")),
        }
    }

    /// Compact exact object inspection for 1..=128 objects (cached by scene revision).
    fn mcp_inspect_objects(&mut self, a: &J) -> Result<ToolResult, String> {
        let paths: Vec<String> = if let Some(arr) = a.get("paths").and_then(|v| v.as_array()) {
            arr.iter().filter_map(|x| x.as_str().map(String::from)).collect()
        } else if let Some(one) = s(a, "path") {
            vec![one.to_string()]
        } else {
            return Err("provide \"paths\" (array of strings) or \"path\"".into());
        };
        if paths.is_empty() || paths.len() > MAX_INSPECT_OBJECTS {
            return Err(format!("provide 1..={MAX_INSPECT_OBJECTS} object paths"));
        }

        let cache_key = format!("inspect_objects:{}", paths.join("\x1f"));
        if let Some(hit) = self.mcp.scene_cache.json_cache.get(&cache_key).cloned() {
            self.mcp.usage.cache_hits = self.mcp.usage.cache_hits.saturating_add(1);
            return Ok(ToolResult::json(&hit));
        }

        let doc = &self.game.doc;
        let mut objects = Vec::with_capacity(paths.len());
        let mut errors = Vec::new();
        for p in &paths {
            let r = match self.mcp_resolve(p) {
                Ok(r) => r,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            let Some(inst) = doc.dom.get_by_ref(r) else { continue };
            let mut obj = json!({
                "name": inst.name,
                "class": inst.class.as_str(),
                "path": tree::path(doc, r),
                "id": tree::id(r),
                "parent": doc.dom.get_by_ref(inst.parent()).map(|par| tree::path(doc, par.referent())),
                "child_count": inst.children().len(),
            });
            if let Some(Variant::CFrame(cf)) = doc.prop(r, "CFrame") {
                let pos = Vec3::new(cf.position.x, cf.position.y, cf.position.z);
                let rot = mat3_to_euler_deg(cframe_to_mat3(&cf));
                obj["position"] = vec3_json(pos);
                obj["rotation_deg"] = json!(rot);
            }
            if let Some(Variant::Vector3(sz)) = doc.prop(r, "Size") {
                obj["dimensions"] = vec3_json(Vec3::new(sz.x, sz.y, sz.z));
            }
            if let Some((lo, hi)) = crate::toolbox::insert::aabb(&doc.dom, &[r]) {
                obj["bounds"] = json!({
                    "min": vec3_json(lo),
                    "max": vec3_json(hi),
                    "center": vec3_json((lo + hi) * 0.5),
                    "size": vec3_json(hi - lo),
                });
            }
            if let Some(v) = doc.prop(r, "Material") {
                obj["material"] = json!(format!("{v:?}"));
            }
            if let Some(Variant::Color3(c)) = doc.prop(r, "Color") {
                obj["color"] = json!([round3(c.r), round3(c.g), round3(c.b)]);
            }
            if let Some(Variant::Float32(t)) = doc.prop(r, "Transparency") {
                obj["transparency"] = json!(round3(t));
            }
            if let Some(Variant::Bool(anc)) = doc.prop(r, "Anchored") {
                obj["anchored"] = json!(anc);
            }
            if let Some(Variant::Bool(cc)) = doc.prop(r, "CanCollide") {
                obj["can_collide"] = json!(cc);
            }
            if let Some(Variant::Bool(en)) = doc.prop(r, "Enabled") {
                obj["visible_or_enabled"] = json!(en);
            }
            if let Some(Variant::Bool(vis)) = doc.prop(r, "Visible") {
                obj["visible_or_enabled"] = json!(vis);
            }
            if let Some(Variant::Tags(t)) = doc.prop(r, "Tags") {
                let tags: Vec<&str> = t.iter().collect();
                if !tags.is_empty() {
                    obj["tags"] = json!(tags);
                }
            }
            if let Some(Variant::Attributes(at)) = doc.prop(r, "Attributes") {
                obj["attribute_count"] = json!(at.len());
            }
            objects.push(obj);
        }

        let payload = json!({
            "status": if errors.is_empty() { "ok" } else { "partial" },
            "scene_revision": doc.revision,
            "count": objects.len(),
            "objects": objects,
            "errors": errors,
        });
        if errors.is_empty() {
            self.mcp.scene_cache.json_cache.insert(cache_key, payload.clone());
        }
        Ok(ToolResult::json(&payload))
    }

    /// Exact scene measurements in studs: distance, bounds, gap, overlap, alignment.
    fn mcp_measure_scene(&self, a: &J) -> Result<ToolResult, String> {
        let op = s(a, "op").unwrap_or("distance");
        let doc = &self.game.doc;
        let bounds_of = |path: &str| -> Result<(Vec3, Vec3, String), String> {
            let r = self.mcp_resolve(path)?;
            let (lo, hi) = crate::toolbox::insert::aabb(&doc.dom, &[r])
                .ok_or_else(|| format!("{path}: has no measurable 3D geometry"))?;
            Ok((lo, hi, tree::path(doc, r)))
        };

        let out = match op {
            "bounds" => {
                let path = req(a, "a")?;
                let (lo, hi, resolved) = bounds_of(path)?;
                json!({
                    "op": "bounds",
                    "unit": "studs",
                    "object": resolved,
                    "min": vec3_json(lo),
                    "max": vec3_json(hi),
                    "center": vec3_json((lo + hi) * 0.5),
                    "size": vec3_json(hi - lo),
                })
            }
            "distance" => {
                let (pa, label_a) = if let Some(pt) = parse_vec3(a.get("point_a")) {
                    (pt, "point_a".to_string())
                } else {
                    let (lo, hi, p) = bounds_of(req(a, "a")?)?;
                    ((lo + hi) * 0.5, p)
                };
                let (pb, label_b) = if let Some(pt) = parse_vec3(a.get("point_b")) {
                    (pt, "point_b".to_string())
                } else {
                    let (lo, hi, p) = bounds_of(req(a, "b")?)?;
                    ((lo + hi) * 0.5, p)
                };
                let d = pb - pa;
                json!({
                    "op": "distance",
                    "unit": "studs",
                    "a": label_a,
                    "b": label_b,
                    "distance": round3(d.length()),
                    "delta": vec3_json(d),
                })
            }
            "gap" | "overlap" | "alignment" => {
                let (a_lo, a_hi, pa) = bounds_of(req(a, "a")?)?;
                let (b_lo, b_hi, pb) = bounds_of(req(a, "b")?)?;
                let (intersects, gap, ov_axis, ov_vol) = aabb_gap_and_overlap(a_lo, a_hi, b_lo, b_hi);
                let ca = (a_lo + a_hi) * 0.5;
                let cb = (b_lo + b_hi) * 0.5;
                json!({
                    "op": op,
                    "unit": "studs",
                    "a": pa,
                    "b": pb,
                    "intersects": intersects,
                    "gap": gap,
                    "overlap_extents": vec3_json(ov_axis),
                    "overlap_volume": ov_vol,
                    "center_delta": vec3_json(cb - ca),
                    "min_delta": vec3_json(b_lo - a_lo),
                    "max_delta": vec3_json(b_hi - a_hi),
                })
            }
            _ => return Err("op must be one of: distance, bounds, gap, overlap, alignment".into()),
        };
        Ok(ToolResult::json(&out))
    }

    /// Compact hierarchy summary with class counts (cached by scene revision).
    fn mcp_inspect_hierarchy(&mut self, a: &J) -> Result<ToolResult, String> {
        let start_path = s(a, "path").unwrap_or("game");
        let max_depth = a.get("max_depth").and_then(|v| v.as_u64()).unwrap_or(3).clamp(1, 16) as usize;
        let cache_key = format!("hierarchy:{start_path}:{max_depth}");
        if let Some(hit) = self.mcp.scene_cache.json_cache.get(&cache_key).cloned() {
            self.mcp.usage.cache_hits = self.mcp.usage.cache_hits.saturating_add(1);
            return Ok(ToolResult::json(&hit));
        }

        let start = if start_path == "game" || start_path.is_empty() {
            self.game.doc.dom.root_ref()
        } else {
            self.mcp_resolve(start_path)?
        };
        let doc = &self.game.doc;
        let mut class_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut total = 0usize;
        let mut scripts = 0usize;
        let mut parts = 0usize;
        let mut lights = 0usize;

        fn walk(
            doc: &rustudio_core::doc::Document,
            r: Ref,
            depth: usize,
            max_depth: usize,
            class_counts: &mut BTreeMap<String, usize>,
            total: &mut usize,
            scripts: &mut usize,
            parts: &mut usize,
            lights: &mut usize,
        ) -> J {
            let Some(inst) = doc.dom.get_by_ref(r) else { return J::Null };
            let cls = inst.class.as_str();
            *total += 1;
            *class_counts.entry(cls.to_string()).or_insert(0) += 1;
            if rustudio_core::doc::is_a(cls, "LuaSourceContainer") {
                *scripts += 1;
            }
            if rustudio_core::doc::is_a(cls, "BasePart") {
                *parts += 1;
            }
            if rustudio_core::doc::is_a(cls, "Light") {
                *lights += 1;
            }
            let mut node = json!({
                "name": inst.name,
                "class": cls,
                "children_count": inst.children().len(),
            });
            if depth < max_depth && !inst.children().is_empty() {
                let kids: Vec<J> = inst
                    .children()
                    .iter()
                    .take(64)
                    .map(|&c| walk(doc, c, depth + 1, max_depth, class_counts, total, scripts, parts, lights))
                    .collect();
                node["children"] = json!(kids);
            }
            node
        }

        let tree_json = walk(
            doc,
            start,
            0,
            max_depth,
            &mut class_counts,
            &mut total,
            &mut scripts,
            &mut parts,
            &mut lights,
        );
        let payload = json!({
            "status": "ok",
            "scene_revision": doc.revision,
            "root": start_path,
            "stats": {
                "instances_visited": total,
                "parts": parts,
                "scripts": scripts,
                "lights": lights,
                "classes": class_counts,
            },
            "tree": tree_json,
        });
        self.mcp.scene_cache.json_cache.insert(cache_key, payload.clone());
        Ok(ToolResult::json(&payload))
    }

    /// Up to 4,096 deterministic edits in a single validated transaction.
    fn mcp_batch_edit(&mut self, a: &J) -> Result<ToolResult, String> {
        let rev_before = self.game.doc.revision;
        if let Some(exp) = a.get("expected_revision").and_then(|v| v.as_u64()) {
            if exp != rev_before {
                return Err(format!(
                    "Stale scene revision: expected {exp}, current is {rev_before}. Re-inspect before retrying."
                ));
            }
        }
        let edits = a
            .get("edits")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "missing \"edits\" array".to_string())?;
        if edits.is_empty() || edits.len() > MAX_BATCH_EDITS {
            return Err(format!("edits must contain 1..={MAX_BATCH_EDITS} operations"));
        }
        let atomic = a.get("atomic").and_then(|v| v.as_bool()).unwrap_or(true);
        let tx_label = s(a, "label").unwrap_or("Batch edit (Rularped MCP)");
        let tx_id = self.mcp.next_eval_id();

        // Pre-validate ops before executing when atomic = true.
        let mut errors = Vec::new();
        for (i, e) in edits.iter().enumerate() {
            let Some(op) = s(e, "op") else {
                errors.push(format!("edit[{i}]: missing \"op\""));
                continue;
            };
            if !matches!(
                op,
                "create" | "set_properties" | "move" | "rename" | "clone" | "delete" | "set_lighting" | "set_material"
            ) {
                errors.push(format!("edit[{i}]: unsupported op \"{op}\""));
            }
        }
        if atomic && !errors.is_empty() {
            return Ok(ToolResult::json(&json!({
                "tx_id": tx_id,
                "status": "rolled_back",
                "applied": 0,
                "failed": errors.len(),
                "revision_before": rev_before,
                "revision_after": self.game.doc.revision,
                "errors": errors,
                "rollback_available": false,
            })));
        }

        let mut applied = 0usize;
        let mut affected = Vec::new();
        let mut warnings = Vec::new();
        let mut prop_batch: Vec<(Ref, _, Variant)> = Vec::new();

        for (i, e) in edits.iter().enumerate() {
            let op = s(e, "op").unwrap_or("");
            let res: Result<Option<String>, String> = match op {
                "create" => (|| {
                    let parent = self.mcp_resolve(req(e, "parent")?)?;
                    let class = req(e, "class")?;
                    let empty = serde_json::Map::new();
                    let props_map = e.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
                    let mut b = InstanceBuilder::new(class);
                    if let Some(n) = s(e, "name") {
                        b = b.with_name(n);
                    }
                    for (k, v) in props_map {
                        if let Ok((pk, pv)) = rustudio_core::project_values::resolve(class, k, &json!({ k.clone(): v })) {
                            b.add_property(ustr(&pk), pv);
                        } else {
                            return Err(format!("invalid property {class}.{k}"));
                        }
                    }
                    let r = self.game.doc.insert(parent, b);
                    Ok(Some(tree::path(&self.game.doc, r)))
                })(),
                "set_properties" | "set_material" | "set_lighting" => (|| {
                    let target = if op == "set_lighting" && e.get("path").is_none() {
                        "Lighting"
                    } else {
                        req(e, "path")?
                    };
                    let r = self.mcp_resolve(target)?;
                    let class = self.game.doc.class_of(r).ok_or("gone")?.to_string();
                    let empty = serde_json::Map::new();
                    let props_map = e.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
                    for (k, v) in props_map {
                        if k == "Name" {
                            if let Some(name) = v.as_str() {
                                self.game.doc.rename(r, name);
                            }
                            continue;
                        }
                        let (pk, pv) = rustudio_core::project_values::resolve(&class, k, &json!({ k.clone(): v }))
                            .map_err(|err| format!("{class}.{k}: {err}"))?;
                        prop_batch.push((r, ustr(&pk), pv));
                    }
                    Ok(Some(tree::path(&self.game.doc, r)))
                })(),
                "move" => (|| {
                    let r = self.mcp_resolve(req(e, "path")?)?;
                    let parent = self.mcp_resolve(req(e, "parent")?)?;
                    if parent == r || self.game.doc.is_ancestor(r, parent) {
                        return Err("cannot reparent an instance into itself or a descendant".into());
                    }
                    if !self.game.doc.can_edit_structure(r) {
                        return Err("service/DataModel cannot be reparented".into());
                    }
                    self.game.doc.reparent(&[r], parent);
                    if let Some(n) = s(e, "name") {
                        self.game.doc.rename(r, n);
                    }
                    Ok(Some(tree::path(&self.game.doc, r)))
                })(),
                "rename" => (|| {
                    let r = self.mcp_resolve(req(e, "path")?)?;
                    let name = req(e, "name")?;
                    self.game.doc.rename(r, name);
                    Ok(Some(tree::path(&self.game.doc, r)))
                })(),
                "clone" => (|| {
                    let r = self.mcp_resolve(req(e, "path")?)?;
                    let parent = match s(e, "parent") {
                        Some(p) => self.mcp_resolve(p)?,
                        None => self.game.doc.dom.get_by_ref(r).map(|x| x.parent()).ok_or("gone")?,
                    };
                    let bytes = self.game.doc.copy(&[r]).ok_or("cannot clone service")?;
                    let refs = self.game.doc.paste(&bytes, parent, tx_label);
                    let c = *refs.first().ok_or("clone paste failed")?;
                    Ok(Some(tree::path(&self.game.doc, c)))
                })(),
                "delete" => (|| {
                    let r = self.mcp_resolve(req(e, "path")?)?;
                    if !self.game.doc.can_edit_structure(r) {
                        return Err("cannot delete service or DataModel".into());
                    }
                    let path_str = tree::path(&self.game.doc, r);
                    self.game.doc.remove(&[r]);
                    Ok(Some(path_str))
                })(),
                _ => Err(format!("unsupported op \"{op}\"")),
            };
            match res {
                Ok(path_opt) => {
                    applied += 1;
                    if let Some(p) = path_opt {
                        if affected.len() < 64 {
                            affected.push(p);
                        }
                    }
                }
                Err(err) => {
                    errors.push(format!("edit[{i}] ({op}): {err}"));
                    if atomic {
                        warnings.push("Stopped batch early due to atomic=true; partial structural edits can be undone with undo.".into());
                        break;
                    }
                }
            }
        }

        // Flush property changes in one single undo step.
        if !prop_batch.is_empty() && !(atomic && !errors.is_empty()) {
            self.game.doc.set_props(tx_label, prop_batch, None);
        }
        self.mcp.usage.record_tx(applied);
        let rev_after = self.game.doc.revision;
        let status = if errors.is_empty() {
            "ok"
        } else if applied > 0 {
            "partial"
        } else {
            "failed"
        };
        Ok(ToolResult::json(&json!({
            "tx_id": tx_id,
            "label": tx_label,
            "status": status,
            "applied": applied,
            "failed": errors.len(),
            "affected_sample": affected,
            "revision_before": rev_before,
            "revision_after": rev_after,
            "warnings": warnings,
            "errors": errors,
            "rollback_available": self.game.doc.can_undo().is_some(),
        })))
    }

    /// Direct group transformation: translate, rotate, scale, align, duplicate, group.
    fn mcp_group_transform(&mut self, a: &J) -> Result<ToolResult, String> {
        let paths: Vec<String> = a
            .get("paths")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if paths.is_empty() {
            return Err("missing \"paths\" (non-empty array)".into());
        }

        let mut refs = Vec::with_capacity(paths.len());
        for p in &paths {
            refs.push(self.mcp_resolve(p)?);
        }

        let translate = parse_vec3(a.get("translate"));
        let rotate_deg = parse_vec3(a.get("rotate_deg"));
        let scale_vec = if let Some(s_num) = a.get("scale").and_then(|v| v.as_f64()) {
            let f = s_num as f32;
            (f.is_finite() && f > 0.0).then_some(Vec3::splat(f))
        } else {
            parse_vec3(a.get("scale"))
        };
        let align_axis = s(a, "align_axis");
        let align_mode = s(a, "align_mode").unwrap_or("min");
        let duplicate = a.get("duplicate").and_then(|v| v.as_bool()).unwrap_or(false);
        let group_name = s(a, "group_name");

        if duplicate {
            let mut new_refs = Vec::new();
            for &r in &refs {
                if let Some(bytes) = self.game.doc.copy(&[r]) {
                    let parent = self.game.doc.dom.get_by_ref(r).map(|i| i.parent()).unwrap_or(self.game.doc.dom.root_ref());
                    let pasted = self.game.doc.paste(&bytes, parent, "Group duplicate (MCP)");
                    new_refs.extend(pasted);
                }
            }
            if !new_refs.is_empty() {
                refs = new_refs;
            }
        }

        // Compute alignment anchor across group AABB if requested.
        let group_bounds = crate::toolbox::insert::aabb(&self.game.doc.dom, &refs);
        let mut updates: Vec<(Ref, _, Variant)> = Vec::new();
        let rot_mat = rotate_deg.map(|d| {
            Mat3::from_euler(glam::EulerRot::YXZ, d.y.to_radians(), d.x.to_radians(), d.z.to_radians())
        });

        for &r in &refs {
            if let Some(Variant::CFrame(cf)) = self.game.doc.prop(r, "CFrame") {
                let mut pos = Vec3::new(cf.position.x, cf.position.y, cf.position.z);
                let mut mat = cframe_to_mat3(&cf);
                if let Some(t) = translate {
                    pos += t;
                }
                if let Some(rm) = rot_mat {
                    mat = rm * mat;
                }
                if let (Some(axis), Some((glo, ghi))) = (align_axis, group_bounds) {
                    if let Some((olo, ohi)) = crate::toolbox::insert::aabb(&self.game.doc.dom, &[r]) {
                        let target_v = match align_mode {
                            "center" => (glo + ghi) * 0.5,
                            "max" => ghi,
                            _ => glo,
                        };
                        let obj_v = match align_mode {
                            "center" => (olo + ohi) * 0.5,
                            "max" => ohi,
                            _ => olo,
                        };
                        match axis {
                            "x" => pos.x += target_v.x - obj_v.x,
                            "y" => pos.y += target_v.y - obj_v.y,
                            "z" => pos.z += target_v.z - obj_v.z,
                            _ => {}
                        }
                    }
                }
                if translate.is_some() || rot_mat.is_some() || align_axis.is_some() {
                    updates.push((r, ustr("CFrame"), Variant::CFrame(mat3_to_cframe(pos, mat))));
                }
            }
            if let Some(sc) = scale_vec {
                if let Some(Variant::Vector3(sz)) = self.game.doc.prop(r, "Size") {
                    use rbx_dom_weak::types::Vector3;
                    updates.push((r, ustr("Size"), Variant::Vector3(Vector3::new(sz.x * sc.x, sz.y * sc.y, sz.z * sc.z))));
                }
            }
        }
        let changed = updates.len();
        if !updates.is_empty() {
            self.game.doc.set_props("Group transform (MCP)", updates, None);
        }

        let mut grouped_into = None;
        if let Some(gname) = group_name.filter(|n| !n.trim().is_empty()) {
            let parent = self
                .game
                .doc
                .dom
                .get_by_ref(refs[0])
                .map(|i| i.parent())
                .unwrap_or_else(|| self.game.doc.workspace().unwrap_or(self.game.doc.dom.root_ref()));
            let model = self.game.doc.insert(parent, InstanceBuilder::new("Model").with_name(gname));
            let movable: Vec<Ref> = refs.iter().copied().filter(|&r| self.game.doc.can_edit_structure(r)).collect();
            self.game.doc.reparent(&movable, model);
            grouped_into = Some(tree::path(&self.game.doc, model));
        }

        self.mcp.usage.record_tx(changed);
        Ok(ToolResult::json(&json!({
            "status": "ok",
            "objects_count": refs.len(),
            "property_updates": changed,
            "duplicated": duplicate,
            "grouped_into": grouped_into,
            "scene_revision": self.game.doc.revision,
        })))
    }

    /// Inspect/modify global Lighting service or create/edit individual lights.
    fn mcp_lighting_control(&mut self, a: &J) -> Result<ToolResult, String> {
        let action = s(a, "action").unwrap_or("inspect");
        match action {
            "inspect" => {
                let target = s(a, "path").unwrap_or("Lighting");
                let r = self.mcp_resolve(target)?;
                let class = self.game.doc.class_of(r).ok_or("gone")?.to_string();
                let mut props = json!({});
                for key in [
                    "Brightness", "ClockTime", "ExposureCompensation", "GlobalShadows",
                    "Ambient", "OutdoorAmbient", "ColorShift_Top", "ColorShift_Bottom",
                    "EnvironmentDiffuseScale", "EnvironmentSpecularScale", "FogStart", "FogEnd",
                    "FogColor", "Color", "Range", "Shadows", "Angle", "Face", "Enabled",
                ] {
                    if let Some(v) = self.game.doc.prop(r, key) {
                        props[key] = json!(format!("{v:?}"));
                    }
                }
                Ok(ToolResult::json(&json!({
                    "status": "ok",
                    "path": tree::path(&self.game.doc, r),
                    "class": class,
                    "properties": props,
                })))
            }
            "set" => {
                self.mcp_writable()?;
                let target = s(a, "path").unwrap_or("Lighting");
                let r = self.mcp_resolve(target)?;
                let class = self.game.doc.class_of(r).ok_or("gone")?.to_string();
                let props_map = a.get("properties").and_then(|v| v.as_object()).ok_or("missing \"properties\" object")?;
                let mut sets = Vec::new();
                for (k, v) in props_map {
                    let (pk, pv) = rustudio_core::project_values::resolve(&class, k, &json!({ k.clone(): v }))
                        .map_err(|e| format!("{class}.{k}: {e}"))?;
                    sets.push((r, ustr(&pk), pv));
                }
                let n = sets.len();
                self.game.doc.set_props("Lighting control (MCP)", sets, None);
                Ok(ToolResult::json(&json!({
                    "status": "ok",
                    "path": tree::path(&self.game.doc, r),
                    "updated_properties": n,
                    "scene_revision": self.game.doc.revision,
                })))
            }
            "create_light" => {
                self.mcp_writable()?;
                let parent = self.mcp_resolve(req(a, "path")?)?;
                let ltype = s(a, "light_type").unwrap_or("PointLight");
                if !matches!(ltype, "PointLight" | "SpotLight" | "SurfaceLight") {
                    return Err("light_type must be PointLight, SpotLight, or SurfaceLight".into());
                }
                let mut b = InstanceBuilder::new(ltype).with_name(s(a, "name").unwrap_or(ltype));
                if let Some(props_map) = a.get("properties").and_then(|v| v.as_object()) {
                    for (k, v) in props_map {
                        let (pk, pv) = rustudio_core::project_values::resolve(ltype, k, &json!({ k.clone(): v }))
                            .map_err(|e| format!("{ltype}.{k}: {e}"))?;
                        b.add_property(ustr(&pk), pv);
                    }
                }
                let r = self.game.doc.insert(parent, b);
                Ok(ToolResult::json(&json!({
                    "status": "ok",
                    "path": tree::path(&self.game.doc, r),
                    "id": tree::id(r),
                    "light_type": ltype,
                })))
            }
            _ => Err("action must be inspect, set, or create_light".into()),
        }
    }

    /// Batch material & PBR-compatible property editing with validation.
    fn mcp_material_batch(&mut self, a: &J) -> Result<ToolResult, String> {
        let paths: Vec<String> = a
            .get("paths")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if paths.is_empty() {
            return Err("missing \"paths\" (non-empty array)".into());
        }
        let mut updates = Vec::new();
        let mut warnings = Vec::new();
        // Honestly report unsupported standalone PBR fields when passed directly on BasePart.
        for unsupported in ["roughness", "metallic", "emission"] {
            if a.get(unsupported).is_some() {
                warnings.push(format!("\"{unsupported}\" requires a SurfaceAppearance texture map on Roblox BasePart and was skipped."));
            }
        }
        let mut kv: Vec<(&str, &J)> = Vec::new();
        for (arg_k, prop_k) in [
            ("material", "Material"),
            ("color", "Color"),
            ("transparency", "Transparency"),
            ("reflectance", "Reflectance"),
            ("cast_shadow", "CastShadow"),
            ("use_part_color", "UsePartColor"),
        ] {
            if let Some(v) = a.get(arg_k) {
                kv.push((prop_k, v));
            }
        }
        let mut affected = 0usize;
        for p in &paths {
            let r = self.mcp_resolve(p)?;
            let class = self.game.doc.class_of(r).ok_or("gone")?.to_string();
            for &(prop_k, val) in &kv {
                match rustudio_core::project_values::resolve(&class, prop_k, &json!({ prop_k: val })) {
                    Ok((pk, pv)) => updates.push((r, ustr(&pk), pv)),
                    Err(e) => warnings.push(format!("{p}.{prop_k}: {e}")),
                }
            }
            affected += 1;
        }
        let n = updates.len();
        if !updates.is_empty() {
            self.game.doc.set_props("Material batch (MCP)", updates, None);
        }
        self.mcp.usage.record_tx(n);
        Ok(ToolResult::json(&json!({
            "status": if n > 0 || warnings.is_empty() { "ok" } else { "partial" },
            "objects_count": affected,
            "property_updates": n,
            "warnings": warnings,
            "scene_revision": self.game.doc.revision,
        })))
    }

    /// Four-angle scene inspection (Front, Side, Back, Perspective) that saves and
    /// restores the user's exact camera and reuses cached results if scene revision
    /// is unchanged.
    #[cfg(not(target_arch = "wasm32"))]
    fn mcp_inspect_four_angles(&mut self, a: &J) -> Result<Step, String> {
        let force = a.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
        let (lo, hi, target_key) = match (s(a, "target"), parse_vec3(a.get("point"))) {
            (Some(path), _) => {
                let r = self.mcp_resolve(path)?;
                let (lo, hi) = crate::toolbox::insert::aabb(&self.game.doc.dom, &[r])
                    .ok_or("target has no measurable 3D parts")?;
                (lo, hi, format!("target:{path}"))
            }
            (None, Some(pt)) => {
                let rad = a.get("radius").and_then(|v| v.as_f64()).unwrap_or(10.0).max(1.0) as f32;
                (pt - rad, pt + rad, format!("point:{},{},{}:{}", pt.x, pt.y, pt.z, rad))
            }
            (None, None) => {
                let ws = self.game.doc.workspace().ok_or("no Workspace")?;
                let (lo, hi) = crate::toolbox::insert::aabb(&self.game.doc.dom, &[ws])
                    .unwrap_or((Vec3::splat(-12.0), Vec3::splat(12.0)));
                (lo, hi, "workspace".to_string())
            }
        };

        if !force {
            if let Some(cached) = self.mcp.scene_cache.four_angle_meta.get(&target_key).cloned() {
                self.mcp.usage.cache_hits = self.mcp.usage.cache_hits.saturating_add(1);
                let mut out = cached;
                out["cached"] = json!(true);
                return Ok(ToolResult::json(&out).into());
            }
        }

        let centre = (lo + hi) * 0.5;
        let radius = ((hi - lo) * 0.5).length().max(2.0);
        let dist = (radius * 2.4 + 8.0).clamp(12.0, 600.0);
        let poses = vec![
            (centre + Vec3::new(0.0, radius * 0.25, dist), centre),
            (centre + Vec3::new(dist, radius * 0.25, 0.0), centre),
            (centre + Vec3::new(0.0, radius * 0.25, -dist), centre),
            (centre + Vec3::new(dist * 0.72, radius * 0.65 + 4.0, dist * 0.72), centre),
        ];

        let dir: PathBuf = rustudio_core::paths::cache()
            .join("rustudio")
            .join("inspections")
            .join(format!("rev_{}", self.game.doc.revision));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

        let saved_cam = self.save_editor_camera();
        let (eye, at) = poses[0];
        let look = (at - eye).normalize_or(Vec3::NEG_Z);
        self.game.cam.pos = eye;
        self.game.cam.yaw = (-look.x).atan2(-look.z);
        self.game.cam.pitch = look.y.clamp(-1.0, 1.0).asin();
        self.game.cam.focus = at;

        Ok(Step::Wait(
            Op::FourAngles {
                poses,
                dir,
                target_key,
                saved_cam,
                next: 0,
                after: self.mcp_views_asked(),
            },
            rustudio_core::time::Duration::from_secs(60),
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn mcp_poll_four_angles(
        &mut self,
        ctx: &egui::Context,
        poses: &[(Vec3, Vec3)],
        dir: &std::path::Path,
        target_key: &str,
        saved_cam: SavedCamera,
        next: &mut usize,
        after: &mut u64,
    ) -> Option<ToolResult> {
        const LABELS: [&str; 4] = ["front", "side", "back", "perspective"];
        if self.app_suspended || !self.mcp_new_view(*after + 2) {
            if !self.app_suspended && self.mcp.views.at.elapsed() > rustudio_core::time::Duration::from_secs(20) {
                self.restore_editor_camera(saved_cam);
                return Some(ToolResult::error(format!(
                    "Four-angle inspection stopped after {next}/4 views; camera restored."
                )));
            }
            ctx.request_repaint();
            return None;
        }
        let frame = self.mcp_read_view(|r, rs| r.read_frame(rs));
        let Some((w, h, mut rgba)) = frame else {
            self.restore_editor_camera(saved_cam);
            return Some(ToolResult::error("Viewport readback failed; camera restored."));
        };
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let label = LABELS.get(*next).copied().unwrap_or("view");
        let file = dir.join(format!("{label}.png"));
        if let Some(img) = image::RgbaImage::from_raw(w, h, rgba) {
            if let Err(e) = img.save(&file) {
                self.restore_editor_camera(saved_cam);
                return Some(ToolResult::error(format!("Failed saving {label}: {e}")));
            }
        }
        *next += 1;
        if *next >= poses.len() {
            self.restore_editor_camera(saved_cam);
            let files: Vec<J> = LABELS
                .iter()
                .map(|l| json!({ "angle": l, "path": dir.join(format!("{l}.png")).display().to_string() }))
                .collect();
            let meta = json!({
                "status": "ok",
                "cached": false,
                "scene_revision": self.game.doc.revision,
                "target": target_key,
                "size": [w, h],
                "camera_restored": true,
                "views": files,
            });
            self.mcp.scene_cache.four_angle_meta.insert(target_key.to_string(), meta.clone());
            return Some(ToolResult::json(&meta));
        }
        let (eye, at) = poses[*next];
        let look = (at - eye).normalize_or(Vec3::NEG_Z);
        self.game.cam.pos = eye;
        self.game.cam.yaw = (-look.x).atan2(-look.z);
        self.game.cam.pitch = look.y.clamp(-1.0, 1.0).asin();
        self.game.cam.focus = at;
        *after = self.mcp_views_asked();
        ctx.request_repaint();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aabb_gap_overlap_math_is_exact() {
        let (hit, gap, ov, vol) = aabb_gap_and_overlap(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(4.0, 4.0, 4.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(6.0, 4.0, 4.0),
        );
        assert!(hit);
        assert_eq!(gap, 0.0);
        assert_eq!(ov, Vec3::new(2.0, 4.0, 4.0));
        assert_eq!(vol, 32.0);

        let (hit2, gap2, _, vol2) = aabb_gap_and_overlap(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 2.0, 2.0),
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(7.0, 2.0, 2.0),
        );
        assert!(!hit2);
        assert_eq!(gap2, 3.0);
        assert_eq!(vol2, 0.0);
    }

    #[test]
    fn usage_stats_and_revision_cache_track_accurately() {
        let mut stats = McpUsageStats::default();
        stats.record_call("inspect_objects", true);
        stats.record_call("screenshot", true);
        stats.record_call("batch_edit", false);
        stats.record_tx(12);
        assert_eq!(stats.mcp_calls, 3);
        assert_eq!(stats.screenshots, 1);
        assert_eq!(stats.failed_ops, 1);
        assert_eq!(stats.transactions, 1);
        assert_eq!(stats.batched_edits, 12);

        let mut cache = SceneInspectionCache::default();
        cache.ensure_fresh(1, 5);
        cache.json_cache.insert("k".into(), json!({"ok": true}));
        assert_eq!(cache.len(), 1);
        cache.ensure_fresh(1, 5);
        assert_eq!(cache.len(), 1);
        cache.ensure_fresh(1, 6);
        assert!(cache.is_empty());
    }

    #[test]
    fn batch_edit_supports_large_batches_and_rejects_stale_revision() {
        let ctx = egui::Context::default();
        let mut app = crate::app::RustudioApp::new_in(
            &ctx, None, None, None, crate::app::Harness::test_empty(), false,
        );
        let ed = &mut app.ed;

        // Stale revision must be refused.
        let stale = ed.rularped_mcp_call("batch_edit", &json!({
            "expected_revision": 999999,
            "edits": [{"op": "create", "parent": "Workspace", "class": "Part", "name": "Nope"}],
        }));
        assert!(stale.is_err());

        // Atomic invalid batch rolls back cleanly without modifying scene.
        let Step::Done(bad) = ed.rularped_mcp_call("batch_edit", &json!({
            "atomic": true,
            "edits": [
                {"op": "create", "parent": "Workspace", "class": "Part", "name": "Good"},
                {"op": "not_an_op"},
            ],
        })).unwrap() else { panic!() };
        assert!(bad.summary().contains("rolled_back"));

        // Batch of 50 deterministic creates + rename.
        let mut edits = Vec::new();
        for i in 0..50 {
            edits.push(json!({"op": "create", "parent": "Workspace", "class": "Part", "name": format!("Tile_{i}")}));
        }
        let Step::Done(ok) = ed.rularped_mcp_call("batch_edit", &json!({
            "edits": edits,
            "label": "Create 50 tiles",
        })).unwrap() else { panic!() };
        assert!(ok.summary().contains("\"applied\":50") || ok.summary().contains("\"applied\": 50"), "{ok:?}");

        // Inspect hierarchy hits cache on second call.
        let _ = ed.rularped_mcp_call("inspect_hierarchy", &json!({"path": "Workspace", "max_depth": 2})).unwrap();
        let before_hits = ed.mcp.usage.cache_hits;
        let _ = ed.rularped_mcp_call("inspect_hierarchy", &json!({"path": "Workspace", "max_depth": 2})).unwrap();
        assert_eq!(ed.mcp.usage.cache_hits, before_hits + 1);
    }
}

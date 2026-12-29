<p align="center">
  <img src="assets/icons/rularped-512.png" width="128" alt="Rularped logo">
</p>

<h1 align="center">Rularped</h1>

<p align="center">
  <strong>A modern, high-performance 3D Roblox development studio in Rust — with built-in Obsidian-style Markdown Vault, Per-Place Version History, Smart Performance Profiles, and expanded MCP tools.</strong>
</p>

> **Fork notice:** Rularped is a transformed GPL-3.0 fork of the open-source Rust Roblox Studio project. Internal crate names, package identifiers (`io.github.rippelz.rustudio`), and existing HTTPS MCP relay compatibility are intentionally preserved so upgrades, existing project files, and remote AI connections continue to work cleanly.

## Highlights

- **Original Rularped Brand & Icons:** New isometric 3D-prism `"R"` identity with dark, light, monochrome, sidebar, desktop `.ico`, SVG, and Android launcher icons (`assets/icons/`).
- **Rularped Hub (`Window → Rularped Hub`, Mobile `Hub` tab/drawer):**
  - **Smart Performance Profiles:** `Automatic`, `Low`, `Balanced`, `High`, and `Custom` — directly wired to rendering resolution, shadows, mesh/LOD detail, SSAO, grass, and FPS cap settings.
  - **Live Telemetry:** Real measured FPS, frame time (`ms/frame`), instance count, and scene revision.
  - **AI & MCP Usage Dashboard:** Real measured MCP tool calls, revision cache hits, transactions, batched edits, visual inspections, screenshots, and failures (never invents provider token counts).
- **Built-in Obsidian-style Markdown Vault (`Window → Vault`, Mobile `Vault` tab/drawer):**
  - Plain `.md` files with YAML frontmatter, `#tags`, `[[wikilinks]]`, backlinks, full-text + `#tag` search, Daily Notes (`Daily/YYYY-MM-DD.md`), `.trash/` + `.trash/history/` backups, interactive Graph View (user vs AI nodes), and responsive portrait layout.
  - All 9 `vault_*` tools are **merged directly into the existing `/__mcp/...` endpoint** with Read & Write / Read-Only toggle, optional write-approval queue, and activity log.
- **Per-Place Version History (`Window → History`, Mobile `History` tab/drawer):**
  - One folder per place (`<history_root>/<sanitized_place_folder>/manifest.json`), auto-saved on cloud upload/publish (and manually via **Save Snapshot**), SHA-256 checksums, duplicate detection, and safe **Restore** with automatic `pre-restore` backup.
- **Expanded MCP Toolset (same `/__mcp/...` server & existing Android HTTPS relay):**
  - `inspect_objects`, `measure_scene`, `inspect_hierarchy`, `batch_edit` (up to **4,096 deterministic edits** per transaction with stale-revision guard & atomic pre-validation), `group_transform`, `lighting_control`, `material_batch`, `inspect_four_angles` (saves & restores exact user camera, cached per revision), and `mcp_usage_stats`.
- **Custom Public Relay URL (Mobile MCP Settings):**
  - Connect AI clients like Claude to your own public HTTPS relay (e.g. Render via `render.yaml` + `Dockerfile.mcp-relay`) when the default relay is unavailable.

## Building

Android builds in this fork's GitHub Actions CI target **`arm64-v8a` (`rustudio-android-arm64-v8a`)** only on pushes to `main`.

See `docs/DEVELOPING.md` for desktop build instructions and `AGENTS.md` for contributor conventions.

## License

GPL-3.0-only — see [LICENSE](LICENSE).

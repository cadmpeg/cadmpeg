<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Upgrading from CADIR 10 to CADIR 11

This guide lists the changes from CADIR version 10 to version 11. Releases through `0.6.12` wrote version 10. cadmpeg now reads and writes version 12: also apply [Upgrading from CADIR 11](cad-ir.md#upgrading-from-cadir-11). See [`cadir-v11.md`](cadir-v11.md) for the full wire contract, [`cad-ir.md`](cad-ir.md) for the document overview, and [`cadir-v11-migration.md`](cadir-v11-migration.md) for the Rust type and field-level migration map.

## Stored files

cadmpeg reads the current CADIR version only. Version 10 `.cadir.json` files, command reports, and `<stem>.fidelity.json` sidecars are incompatible, and no migration tool converts them. Re-decode from the original CAD files:

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

Keep `<stem>.fidelity.json` beside `.cadir.json` so native writers can verify baselines and patch retained records. If the baseline sidecar is missing, the FreeCAD writer reports `export:edit.unverified`. Unreadable or digest-mismatched sidecars are ignored with `sidecar.stale`.

## Document behavior changes

A saved `.cadir.json` stores neutral layers (`geometry`, `model`, `design`, and optionally `process`) alongside `native` format records.

### Geometry, appearance, and PMI

- `Color` channels use sRGB-encoded `f64` fractions; USD linear-RGB colors convert on decode.
- Texture, bump, sector, and mapping transform fields (`u_offset`, `v_offset`, `u_scale`, `v_scale`, counterclockwise `rotation`, `repeat_u`, `repeat_v`) are omitted when unstated by the source.
- Geometric tolerance `magnitude` is optional, and datum references drop `common_group` (shared `precedence` groups compartments instead).
- Tolerance and datum `modifiers` and `defined_area_unit` use typed tagged enums (`{"kind": "maximum_material_requirement"}`, `{"kind": "projected", "length": 12.0}`, `{"kind": "circular"}`).
- Unmodeled PMI and tolerance variants replace `other` with `native`, carrying codec and name (`{"kind": "native", "codec": "step", "value": {"kind": "text", "value": "average"}}`).
- Theoretically exact dimensions carrying a tolerance include `theoretically_exact`.
- `model.semantic_annotations` is removed; dimensions, notes, balloons, leaders, symbols, and pictures now live in `model.pmi`. Legacy `semantic_annotations` members report `read/member.ignored`. STEP `pmi.semantic-annotation-omitted` and `semantic_annotations.*` checks are removed.
- Drawings use typed `definition` arms (`sheet set`, `sheet`, `template`, `view`, `projection group`, `clip`, `native`) and `assets`, dropping `object`, `kind`, `runtime_type`, `relationships`, and `parameters`.
- Rhino page views and details move to `model.drawings` (`rhino:detail_view` is removed). FreeCAD and Rhino annotations move to `model.pmi`; unstated fields report `drawing.fact-unstated` in place of older per-field drop codes.
- SolidWorks history notes move to `model.pmi` (`sldprt:history:note#<key>`) with `native_ref` pointing to the history record.

### Design and native references

- Feature history moves from `model` to `design`. Unmapped operations appear as `Unresolved` with their `OperationFamily`.
- Joint drive `max_force`, sheet-metal bend radius, and flat-hem gap may be `0`.
- `Combine` drops `union_trim` (CATIA union trim maps to `Native` `catia:union_trim`); composite segments add `transition`.
- NX `TEXT` operations map to `Curve` features with `text.content` and `text.font` (`unstated: members`).
- `kind` on design parameters is optional; untyped parameters retain raw source numbers and source expression text.
- `document_local_sha256` and `*_local_sha256` source attributes move to the decode sidecar.
- **Fusion source-image-backed native arenas:** On decode, whenever a Fusion scope retains its `source_image` (`f3d:file:source-image#0` for standalone `.f3d`, or `f3d:<key>@file:source-image#0` for `.f3z` members), `native.f3d` omits non-synthesis source-backed arenas (and unlinked rows of `native_ref`-targetable arenas outside sidecarless synthesis) along with their separate `annotations.provenance` entries. It retains every record targeted by a neutral `native_ref`, the arenas read directly by sidecarless `writer/generate`, `asm_histories` and `asm_delta_states` headers (without per-state `transition` payloads), `design_intent_failures` when non-empty, and `unknowns`. Keeping the matching `<stem>.fidelity.json` sidecar lets the Fusion writer restore omitted source-backed arenas and ASM history children from `source_image` during patch and synthesis (and lets validation distinguish a compacted document from one missing arenas). When generating without `source_image`, default-decoded IR synthesizes directly for the retained arenas; ASM history is synthesized only from complete, explicitly supplied rows (if only headers are present without `source_image`, it omits the history and reports `export/native.records-omitted`).
- `native_ref` must match `format:scope:kind#key` and resolve to a native record in the document. Geometry, appearance, physics, and process records omit `native_ref` and use record IDs, `source_object`, and sidecar provenance instead. `source_entity_id` on appearance bindings retains the source's own object key.

### Writing back from edited `.cadir.json`

Unedited documents with a matching sidecar replay unchanged in SolidWorks and Fusion. For edited documents:

- **Fusion (with valid sidecar):** Diffs `design` against the decoded retained source. It patches parameter expressions, cached values, and configuration tables in place—preserving the stored active row and reporting requested active-row changes as `export:value.unwritable`—and synthesizes for other design edits, falling back to patching with `export:edit.dropped` if synthesis fails.
- **SolidWorks (with valid sidecar):** Diffs `design` against the decoded retained source, patches supported edits in place, and reports unsupported edits as `export:edit.dropped`. If patching declines, it synthesizes without history or falls back to the stored part with `export:edit.dropped`.
- **Without a valid sidecar (including hand-edited `.cadir.json` whose sidecar goes stale):** Both writers synthesize directly from the document—SolidWorks from neutral layers and Fusion from neutral layers plus native records.

## Wire layout summary

High-level JSON changes between CADIR 10 and CADIR 11 appear below. See [`cadir-v11-migration.md`](cadir-v11-migration.md) for the complete Rust type and field-level mapping.

| Version 10 JSON | Version 11 JSON |
| --- | --- |
| `decode_depth` | `scope`: `{ "model": bool, "design": bool, "process": bool }` |
| `units`: `{ "length": ... }` | `units` with `length`, `angle`, `mass`, and `time` |
| (absent) | `fragment`, always written |
| `model` geometry arenas (`bodies`, `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `points`, `surfaces`, `curves`, `subds`, `pcurves`, `procedural_surfaces`, `procedural_curves`) | Moved under `geometry` |
| `model.semantic_annotations` | Moved to `model.pmi` |
| `model.features`, `parameters`, `configurations`, `spreadsheets`, sketch arenas, topology histories | Moved under `design` (`design.scopes`, `design.containers`, `design.evaluations`) |
| `model.assembly_joints` | Replaced by `Joint` and `Place` features in `design.features` |
| `model.presentation_documents`, `view_presentations` | Removed; FreeCAD GUI state moves to `native.fcstd.gui_*`, while visibility and color stay neutral |
| Remaining `model` arenas (`product_definitions`, `occurrences`, `tessellations`, `appearances`, `attributes`, `pmi`, `drawings`, `presentation_layers`, physics) | Stay under `model` with updated shapes |

Canonical JSON wire rules ([`cadir-v11.md` §2.5](cadir-v11.md#25-wire-form)):

- Data enums tag variants under `kind` and non-record payloads under `value`.
- Unset optional fields (`None`) are omitted instead of writing `null` placeholders.
- All lists, maps, and sets are written even when empty.
- Negative zero normalizes to `0.0`.

## CLI and Rust API changes

- **Arena paths:** `cadmpeg query` and `jq` paths qualify by layer (`geometry.faces`, `design.features`, `model.occurrences`). See [`jq-recipes.md`](jq-recipes.md).
- **`check`:** Adds `design`, `process`, and `topology_partial` checks, plus `rule` (`<area>.<detail>`) and `related` fields on findings (`query` JSON omits `related`).
- **`convert`:**
  - Writes output even when checks find errors (`--allow-errors` is removed); `--reject-errors` refuses with `strict_export_rejected`.
  - `--reject-lossy` refuses with `strict_decode_rejected` or `strict_export_rejected`; adds `--reject-lossy-floor` and `--missing-states`.
  - `--container-only` writes available content and charges `export:output.empty` (`--reject-empty` refuses it).
  - Removed `convert` error codes: `decode_loss_rejected`, `export_loss_rejected`, and `check_failed`.
- **`measure`:** Exits `0` with `measure:output.empty` on an empty model scope unless `--reject-empty` (`strict_measure_rejected`) is set; adds repeatable `--occurrence`.
- **Rust reader:** Replace `CadIr::from_json(&text)?` with `CadIr::read(text.as_bytes(), &ReadOptions::default())?.without_sidecar()` (or `.with_sidecar(sidecar)`).
- **Report wire:** Loss codes use `{"kind":"namespaced","value":{"namespace":...,"code":...,"kind":...}}`; decode `classification`, export `payload`, and `transfer.transfer` rename to `kind`; deepest depth renames from `full` to `design`; `check_report.losses` is removed in favor of `decode_report.losses`, `read_report.losses`, and `sidecar_stale`.
- **Reproduction bundles:** Wrap CADIR under `document` and bundle metadata under `metadata`; older root `repro` members are ignored and reported. See [`repro-bundles.md`](repro-bundles.md).

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Upgrading from CADIR 10 to CADIR 11

cadmpeg reads and writes CADIR version 11 (`"ir_version": "11"`). Releases through `0.6.12` wrote version 10. See [`cadir-v11.md`](cadir-v11.md) for the full wire contract and [`cad-ir.md`](cad-ir.md) for the document overview.

## Stored files

cadmpeg reads CADIR version 11 only. Version 10 `.cadir.json` files, version 10 command reports, and version 10 `<stem>.fidelity.json` sidecars are incompatible, and no migration tool converts them. Re-decode from the original CAD files:

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

Keep `<stem>.fidelity.json` beside `.cadir.json` so native writers can verify baselines and patch retained records. Missing baselines cause the FreeCAD writer to report `export:edit.unverified`. Unreadable or digest-mismatched sidecars are ignored with `sidecar.stale`.

## Document changes

A saved `.cadir.json` stores neutral layers (`geometry`, `model`, `design`, and optionally `process`) alongside `native` format records.

### Geometry, appearance, and PMI

- `Color` channels are sRGB-encoded `f64` fractions; USD linear-RGB colors convert on decode.
- Texture, bump, sector, and mapping transform fields (`u_offset`, `v_offset`, `u_scale`, `v_scale`, `rotation` counterclockwise, `repeat_u`, `repeat_v`) are omitted when unstated by the source.
- Geometric tolerance `magnitude` is optional; datum references drop `common_group` (shared `precedence` groups compartments).
- Tolerance and datum `modifiers` and `defined_area_unit` use typed tagged enums (`{"kind": "maximum_material_requirement"}`, `{"kind": "projected", "length": 12.0}`, `{"kind": "circular"}`).
- Unmodeled PMI/tolerance variants replace `other` with `native` carrying codec and name (`{"kind": "native", "codec": "step", "value": {"kind": "text", "value": "average"}}`).
- Theoretically exact dimensions carrying a tolerance include `theoretically_exact`.
- `model.semantic_annotations` is removed; dimensions, notes, balloons, leaders, symbols, and pictures live in `model.pmi`. Legacy `semantic_annotations` members report `read/member.ignored`. STEP `pmi.semantic-annotation-omitted` and `semantic_annotations.*` checks are removed.
- Drawings use typed `definition` arms (sheet set, sheet, template, view, projection group, clip, native) and `assets`, dropping `object`, `kind`, `runtime_type`, `relationships`, and `parameters`.
- Rhino page views and details move to `model.drawings` (`rhino:detail_view` removed). FreeCAD and Rhino annotations live in `model.pmi`; unstated fields report `drawing.fact-unstated` (replacing older per-field drop codes).
- SolidWorks history notes live in `model.pmi` (`sldprt:history:note#<key>`) with `native_ref` pointing to the history record.

### Design and native references

- Feature history moves from `model` to `design`. Unmapped operations appear as `Unresolved` with their family.
- Joint drive `max_force`, sheet-metal bend radius, and flat-hem gap may be `0`.
- `Combine` drops `union_trim` (CATIA union trim maps to `Native` `catia:union_trim`); composite segments add `transition`.
- NX `TEXT` operations map to `Curve` features with `text.content` and `text.font` (`unstated: members`).
- `kind` on design parameters is optional; untyped parameters keep raw source numbers and source expression text.
- `document_local_sha256` and `*_local_sha256` source attributes move to the decode sidecar.
- For Fusion, read ASM state headers and transitions from `native.f3d.asm_histories` and `asm_delta_states`. Keep the matching fidelity sidecar to recover the raw history from `source_image`. Decodes leave `asm_bulletin_boards`, `asm_entity_changes`, and `asm_history_records` empty and omit their per-row provenance. The Fusion writer can synthesize a single history from complete, explicitly supplied rows. With only the headers and no source image, it omits the history and reports `export/native.records-omitted`.
- `native_ref` must match `format:scope:kind#key` and resolve to a native record in the document. Geometry, appearance, physics, and process records omit `native_ref` (use record IDs, `source_object`, and sidecar provenance). `source_entity_id` on appearance bindings keeps the source's own object key.

### Writing back from edited `.cadir.json`

Unedited documents with a matching sidecar replay unchanged in SolidWorks and Fusion. For edited documents with a valid sidecar:

- **Fusion:** diffs `design` against the decoded retained source, patches parameter expressions, cached values, and configuration tables (keeping the stored active row and reporting requested changes as `export:value.unwritable`), and synthesizes for other design edits (falling back to patching with `export:edit.dropped` if synthesis fails).
- **SolidWorks:** diffs `design` against the decoded retained source, patches supported edits in place, and reports unsupported edits as `export:edit.dropped`. If patching declines, it synthesizes without history, falling back to the stored part with `export:edit.dropped`.
- **Without a sidecar** (including hand-edited `.cadir.json` whose sidecar goes stale): both writers synthesize from the document (SolidWorks from neutral layers; Fusion from neutral layers plus native records).

## Document layout map

| Version 10 | Version 11 |
| --- | --- |
| `decode_depth` | `scope`: `{ "model": bool, "design": bool, "process": bool }` |
| `units`: `{ "length": ... }` | `units` with `length`, `angle`, `mass`, and `time` |
| (absent) | `fragment`, always written |
| `model.bodies`, `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `points`, `surfaces`, `curves`, `subds`, `pcurves`, `procedural_surfaces`, `procedural_curves` | Arenas under `geometry` |
| `body.regions` | Derived from `geometry.regions` by `body` |
| `edge.start`, `edge.end` | `edge.ends.start`, `edge.ends.end` (`ends` omitted on closed vertex-less edges) |
| `occurrence.parent`, `ordinal` | Parent definition's ordered `occurrences` list |
| `occurrence.linked_prototype`, `scale`, `link` | Removed (FreeCAD link state lives in `native`) |
| `product_definition.sketches` | Owned by feature in `design` |
| `model.semantic_annotations` | `model.pmi` |
| `model.features`, `parameters`, `configurations`, `spreadsheets`, sketch arenas | Moved under `design` (`design.scopes`, `design.containers`, `design.evaluations`) |
| `model.presentation_documents`, `view_presentations` | Removed (FreeCAD GUI state moves to `native.fcstd.gui_*`; visibility/color stay neutral) |
| `model.assembly_joints` | `Joint` and `Place` features in `design.features` |
| `model.feature_input_topologies`, `feature_result_topologies` | `design.evaluations` where stored |

Remaining `model` arenas (`product_definitions`, `occurrences`, `tessellations`, `appearances`, `attributes`, `pmi`, `drawings`, `presentation_layers`, physics) stay in `model` with updated shapes mapped in [`cadir-v11-migration.md`](cadir-v11-migration.md).

Canonical JSON rules (`cadir-v11.md` section 2.5):

- Data enums tag variants under `kind` and non-record payloads under `value`.
- Unset optional fields are omitted (no `null` placeholders).
- All lists, maps, and sets are written even when empty.
- Negative zero normalizes to `0.0`.

## CLI and Rust API changes

- **Arena paths:** `cadmpeg query` and `jq` paths qualify by layer (`geometry.faces`, `design.features`, `model.occurrences`). See [`jq-recipes.md`](jq-recipes.md).
- **`check`:** adds `design`, `process`, and `topology_partial` checks, plus `rule` (`<area>.<detail>`) and `related` fields on findings (`query` JSON omits `related`).
- **`convert`:** writes output even when checks find errors (`--allow-errors` removed). `--reject-errors` refuses with `strict_export_rejected`; `--reject-lossy` refuses with `strict_decode_rejected` or `strict_export_rejected`; adds `--reject-lossy-floor` and `--missing-states`. `--container-only` writes available content and charges `export:output.empty` (`--reject-empty` refuses it). Removed codes: `decode_loss_rejected`, `export_loss_rejected`, and `check_failed` on `convert`.
- **`measure`:** exits `0` with `measure:output.empty` on empty model scope unless `--reject-empty` (`strict_measure_rejected`) is set; adds repeatable `--occurrence`.
- **Rust reader:** replace `CadIr::from_json(&text)?` with `CadIr::read(text.as_bytes(), &ReadOptions::default())?.without_sidecar()` (or `.with_sidecar(sidecar)`).
- **Report wire:** loss codes use `{"kind":"namespaced","value":{"namespace":...,"code":...,"kind":...}}`; decode `classification`, export `payload`, and `transfer.transfer` rename to `kind`; deepest depth renames from `full` to `design`; `check_report.losses` is removed in favor of `decode_report.losses`, `read_report.losses`, and `sidecar_stale`.
- **Reproduction bundles:** wrap CADIR under `document` and bundle metadata under `metadata` (older root `repro` members are ignored and reported).

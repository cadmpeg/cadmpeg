<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Upgrading from CADIR 10 to CADIR 11

cadmpeg reads and writes CADIR version 11 (`"ir_version": "11"`). Releases up to 0.6.12 wrote version 10. [`cadir-v11.md`](cadir-v11.md) states the version 11 wire, and [`cad-ir.md`](cad-ir.md) gives the document layout.

## Stored files

cadmpeg does not read a CADIR document or a JSON command report of version 10. A version 10 decode sidecar (`<stem>.fidelity.json`) is not used with a version 11 document. No tool converts a version 10 file to version 11. Keep the source CAD files and decode them again:

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

Keep the decode sidecar beside its `.cadir.json`. Writers use its retained source and baseline to assess edits. The FreeCAD writer charges `export:edit.unverified` when no baseline is recorded. Where the sidecar cannot be read or its digest differs from its document, the document loads without it and the load reports `sidecar.stale`.

## What a saved document holds

- `Color` values are sRGB-encoded. USD color values change when decoded from linear RGB.
- Texture and bump controls and sector coefficients may be absent. So may a texture mapping's `u_offset`, `v_offset`, `u_scale`, `v_scale`, `rotation`, `repeat_u`, and `repeat_v`: an absent member is one that the source does not state. `rotation` is the counterclockwise rotation of the coordinates.
- A geometric tolerance's `magnitude` may be absent, with its other members stated.
- A datum reference has no `common_group`. References with one `precedence` form one compartment, a common datum where there are several.
- A joint drive's `max_force` may be 0.
- A sheet-metal bend radius and the gap of a flat hem may be 0.
- A `Combine` has no `union_trim` operation. A CATIA union trim is `Native` with the name `catia:union_trim`.
- A composite segment's `transition` describes the joint to the next segment.
- The `modifiers` of a geometric tolerance and of a datum reference are lists of typed modifiers: `{"kind": "maximum_material_requirement"}`. A value is typed: `{"kind": "projected", "length": 12.0}`.
- A geometric tolerance's `defined_area_unit` is an enum: `{"kind": "circular"}`.
- The `other` arm of a PMI dimension kind, a dimension modifier, a datum target form, a geometric tolerance kind, and a tolerance zone form is `native`, and holds the codec and the name. The same holds for a modifier, a `defined_area_unit`, and the `source` of a fit that have no arm. The members of an arm stand beside `kind`: `{"kind": "line", "length": 5.0}`, `{"kind": "native", "codec": "step", "value": {"kind": "text", "value": "average"}}`.
- A theoretically exact dimension that also states a tolerance has the modifier `theoretically_exact`.

A saved `.cadir.json` holds the neutral layers `geometry`, `model`, and `design`, and the `native` records of the source format.

- The feature history is in `design`. The history arenas that version 10 wrote under `model` are gone: a decoder does not hold them in memory, and a conversion from the source file reads `design`.
- An unedited `.cadir.json` with matching retained source can replay it when written back to SolidWorks or Fusion. Given the decode sidecar of an edited `.cadir.json`, the two writers differ:
  - Fusion compares `design` with the decode of the retained source, and patches edited parameter expressions, cached values, and configuration tables. A patch keeps the stored active row and reports a requested change of it as `export:value.unwritable`. For any other `design` edit it synthesizes the file; where synthesis fails, it writes the patch, keeps the stored state of that edit, and reports `export:edit.dropped`. It also synthesizes the file where it cannot patch the retained source, for example where the source does not decode. The report's synthesis cause names the reason.
  - SolidWorks compares `design` with the decode of the retained source and patches the edits it can state. It keeps the stored state of each other `design` edit and reports `export:edit.dropped`. Where the patch declines the document, for example because the retained source does not decode, SolidWorks synthesizes the part without its SolidWorks history; where synthesis also fails, it writes the stored part and names the edits with `export:edit.dropped`, or names the file where the retained source does not decode.

  Without the sidecar (including a CLI conversion of a hand-edited `.cadir.json`, whose sidecar is ignored with `sidecar.stale`), both writers synthesize the file, with the synthesis cause that the encode holds no source fidelity. SolidWorks synthesizes it from the neutral layers alone, and Fusion from the neutral layers and its native records. A write of a document that the library decodes from the source file and edits in the same process reads `design` as a write from `.cadir.json` does.
- A document holds no `document_local_sha256` and no `*_local_sha256` source attribute. The decode sidecar records the content digest and the per-format digests.
- A `native_ref` is the id of the native record that the record projects, and must name a native record of the document. A `native_ref` that does not have the form of an id, `format:scope:kind#key`, is refused: a read gives up the record that holds it.
- A physical material, mass properties, a rigid body, an articulation, a collider, a physics scene, solver settings, a representation, a parameter program, a machining feature, a process group, a process parameter, and a machine have no `native_ref`. The key of the record's id is the source's persistent key where it has one.
- `kind` of a design parameter is optional. A parameter with no `kind` is one whose quantity the source does not say or the decoder has not read: its `value` is the source's number without conversion, and its expression is source text. Do not read it as a real number or as a length.
- `source_entity_id` of an appearance binding is the source's own identity of the object that the appearance is assigned to. It is not the id of a native record.
- A drawing states its structure in `definition`: a set of sheets, a sheet, a template, a view, a projection group, a clip, or a native record. A sheet, a group, and a clip list the records they place, with the position and rotation of each, in place of the members `views`, `position`, and `rotation` of a drawing. `object`, `kind`, `runtime_type`, `relationships`, and `parameters` are gone: a view states the model objects it `shows`, `assets` names records of `model.assets`, which hold the files, and a source fact with no member is in `native_options` or `source_settings`. A dimension, note, balloon, leader, symbol, or picture is no drawing, and a STEP draughting model or callout is none either.
- A SolidWorks history note is a `model.pmi` presentation of form `note`, with the note's name and text. It states no placement. Its id is `sldprt:history:note#` with the key that the semantic annotation had, and `native_ref` names the same history record. A write onto the retained source keeps the notes; it names an edited or removed note in `export:edit.dropped`, and the PMI of the SWIFT block only where that PMI is edited.
- A body, region, shell, face, loop, coedge, edge, vertex, point, surface, curve, pcurve, procedural surface, procedural curve, subdivision cage, tessellation, point cloud, appearance, and source attribute have no `native_ref`. Read the source key from the record's id, the source object from `source_object` where the record has one, and the location from the sidecar's provenance where it states one.
- An NX `TEXT` operation is a `Curve` feature of `design.features` whose definition is a text curve, with the characters in `text.content` and the font family in `text.font`. The curve states no placement, and the feature is marked `unstated: members`. The parameter `font_family` and the id that ends in `:semantic-text` are absent; `native_ref` names the same operation label.
- A document has no `model.semantic_annotations`, and an attribute has no `semantic_annotation` target. A dimension, note, balloon, leader, symbol, or picture is in `model.pmi`. A reader of version 11 that meets the member, which version 10 and earlier builds of version 11 wrote, leaves it out and reports `read/member.ignored`; decode the source file again to have its records in `model.pmi`.
- The STEP loss code `pmi.semantic-annotation-omitted` and the checks `semantic_annotations.*` are gone.
- A FreeCAD or Rhino dimension, note, balloon, leader, symbol, or picture is in `model.pmi`. A dimension is two records: the dimension, with its kind, nominal, tolerance, and targets, and a presentation that names it in `semantics`, with its text, number format, anchors, and placement. Every other annotation is one presentation. A presentation's `placement` states the sheet, view, plane, or point that its coordinates are in, and `rotation` the turn from that frame's x axis; a dimension's `measured` states the model, the view, or the sheet it measures; a source fact with no member is in `native_options` or `source_settings` and not in `parameters`. `native_ref` names the source record of both.
- A Rhino page view is a sheet of `model.drawings` and a Rhino detail object a view that the sheet lists. The native feature `rhino:detail_view` is gone.
- These loss codes are gone: `rhino` `detail.view-not-transferred`, and `fcstd` `annotation.dimension-anchors-not-transferred`, `drawing.caption-not-transferred`, `drawing.dimension-kind-not-transferred`, and `drawing.dimension-tolerance-not-transferred`. What a Rhino or FreeCAD drawing or annotation leaves out is named in `drawing.fact-unstated`.

Some feature operands have no version 11 operation yet. A saved document states these operations as `Unresolved` with their family and reports the omitted definition. The format profiles in [`format-support.md`](format-support.md) list them.

## Document layout

| Version 10 | Version 11 |
|---|---|
| `decode_depth` | `scope`: `{ "model": bool, "design": bool, "process": bool }` |
| `units`: `{ "length": … }` | `units` with `length`, `angle`, `mass`, and `time` |
| — | `fragment`, always written |
| `model.bodies`, `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `points`, `surfaces`, `curves`, `subds`, `pcurves`, `procedural_surfaces`, `procedural_curves` | arenas under `geometry`, with changed record fields |
| `body.regions` | not stored; select `geometry.regions` by `body` |
| `edge.start`, `edge.end` | `edge.ends.start`, `edge.ends.end`; `ends` is absent on a closed edge without a vertex |
| `occurrence.parent`, `ordinal` | the parent definition's ordered `occurrences` list |
| `occurrence.linked_prototype`, `scale`, `link` | not present; FreeCAD link state is native |
| `product_definition.sketches` | a sketch belongs to its owner feature in `design` |
| `model.semantic_annotations` | `model.pmi` |
| `model.features` | `design.features`; the feature tree is `design.containers`, each part's or assembly's design is a `design.scopes` record, and stored states are `design.evaluations` |
| `model.parameters`, `configurations`, `spreadsheets`, `sketches`, `sketch_entities`, `sketch_constraints`, `spatial_sketches`, `spatial_sketch_entities`, `spatial_sketch_constraints` | the same arenas under `design` |
| `model.presentation_documents`, `model.view_presentations` | Not present in version 11. FreeCAD camera, tree, and view-provider values are in the `fcstd` native arenas `gui_documents`, `gui_view_providers`, and `gui_properties`. Visibility and colour stay neutral. |
| `model.assembly_joints` | `Joint` and `Place` features in `design.features` |
| `model.feature_input_topologies`, `feature_result_topologies` | `design.evaluations` where the source stores the state |

The other `model` arenas (`product_definitions`, `occurrences`, `tessellations`, `appearances`, `attributes`, `pmi`, `drawings`, `presentation_layers`, and the physics arenas) stay in `model`. Their records change shape: [`cadir-v11-migration.md`](cadir-v11-migration.md) maps the record types to their version 11 form.

Every value follows one spelling rule (`cadir-v11.md` §2.5):

- An enum with data writes its variant under `kind`, and a payload that is not a record under `value`.
- A member with no value is omitted. The canonical form does not use `null` for an omitted value.
- Every list, map, and set is written, also when it is empty.
- A document holds one zero: a reader reads `-0` as `0`, and a writer writes `0.0`.

## Command line

- `cadmpeg query` names arenas by layer: `geometry.faces`, `design.features`, `model.occurrences`. Change `jq` paths the same way: `.model.faces` is `.geometry.faces`. [`jq-recipes.md`](jq-recipes.md) has the version 11 paths.
- `cadmpeg check` applies the validation rules of `cadir-v11.md` part 10. It can report errors on a decode that an earlier release passed. Findings can have the new `check` values `design`, `process`, and `topology_partial`. In `check --json` and validation reports, each finding writes `rule` (the rule name `<area>.<detail>`) and `related` (also when empty); `cadmpeg check` text output and `cadmpeg query findings` also show `rule`; the query JSON projection omits `related`.
- `convert` writes the output when the check finds errors, and its report lists the findings. `--allow-errors` is removed. `--reject-errors` refuses the write (exit 1) with `strict_export_rejected` when the check finds an error in what the output writes, and `--reject-lossy` refusal codes are `strict_decode_rejected` and `strict_export_rejected`.
- `measure` on a document with no model class exits 0 with `measure:output.empty` unless `--reject-empty` is passed.
- A writer produces a file and reports losses for many documents it refused before. A script that used a refusal as its signal reads the losses, or passes `--reject-lossy=export --reject-lossy-floor=error`.
- Commands that load a document (`dump`, `convert`, `check`, `diff`, `measure`, `repro`) use `CadIr::read` and report repairs as warnings. `query` projects the JSON as written; `check --fragment` reads the bundle strictly. In Rust, import `cadmpeg_ir::ReadOptions` and replace `CadIr::from_json(&text)?` with `CadIr::read(text.as_bytes(), &ReadOptions::default())?.without_sidecar()`; use `with_sidecar(sidecar)` for a matching decode sidecar. `CadIr::from_json` is a hidden test parser; `Deserialize` rejects non-canonical arena order and repeated IDs.
- Command reports also change: a loss code is `{"kind":"namespaced","value":{"namespace":…, "code":…, "kind":…}}`, so `.code.code` becomes `.code.value.code`. Decode identity `classification` and export identity `payload` become `kind`. `decode_report.transfer.transfer` becomes `transfer.kind`, and the deepest decode depth is `design` instead of `full`, including `measure.input.decode_depth` and refusal `depth`. `check_report.losses` is removed; read `decode_report.losses`, `read_report.losses`, and `sidecar_stale`. `query losses` reads the version 11 shape.
- `convert --container-only` writes what the document holds and reports `export:output.empty` for an empty output. `--reject-empty` refuses it. The refusal codes `decode_loss_rejected` and `export_loss_rejected` are removed; `convert` no longer emits `check_failed` (which `check` still uses); `insufficient_depth` remains for `diff --geometry`. `encode_failed` is a plan-stage operational failure. `measure --reject-empty` refuses an empty output with `strict_measure_rejected`. `convert` also adds `--reject-lossy-floor` and `--missing-states`; `measure` adds repeatable `--occurrence` for instance-space measurement.

Reproduction bundles carry CADIR in `document` and their metadata in `metadata`. A CADIR reader ignores and reports an older root `repro` member.

# Decode resource caps

This guide classifies every resource bound used during decoding and defines its behavior at exhaustion. Consult it before introducing a new bound, and keep codec-local limits out of `ResourceLimits`.

Exact profile numbers and proportional-allowance constants are defined by `ResourceLimits::desktop()` and `ResourceLimits::service()` in [`crates/cadmpeg-core/src/decode/policy.rs`](../crates/cadmpeg-core/src/decode/policy.rs), which is authoritative.

## Policy kinds

Classification follows the outcome at exhaustion:

1. **Format or reader invariant (`1`).** A fixed structural bound defined by the format or reader (field width, fixed record layout, framing window, admitted degree). Violations fail as malformed, unsupported, or non-matching independently of the policy profile.
2. **Per-input bound (`2`).** Bounds a file-declared count, size, or nesting depth before allocation, copy, or expansion (validated against remaining bytes with `bounded_len`, `View::counted`, `take`, or codec helpers). Excess refuses or skips the record or decode without tripping the session fuse.
3. **Session ceiling (`3`).** Exclusively `ResourceLimits` fields. `DecodeContext` enforces `max_input_bytes`, `max_decompressed_bytes_total`, `max_decompressed_bytes_per_expand`, `max_retained_bytes`, `max_entities`, and `max_recursion_depth`; excess refuses the session and sets the fuse. Document reads also enforce `max_state_chain_depth` on evaluation base chains, refusing cycles as malformed and deep chains with `CodecError::ResourceLimit` without setting a fuse. Document and expression depths (`MAX_DOCUMENT_DEPTH`, `MAX_EXPRESSION_DEPTH`) are CADIR wire bounds ([section 2.5](cadir-v11.md#25-wire-form)).
4. **Local work cap (`4`).** Bounds a search, solver iteration, derived walk, or derived output size via `WorkBudget` or a local counter. Exhaustion skips that item with a loss and leaves the session usable. Fixed caps apply only per item; shared cross-decode counters must scale with input size plus a fixed floor so larger models retain parity with smaller ones.

Constants outside decode bounding (numeric limits, encode/CLI bounds, and non-semantic cache sizes) use kind **`N`**.

## Exhaustion outcomes

- **Session ceiling:** `DecodeBudget::charge` records the refusal (`ResourceDimension`: `InputBytes`, `DecompressedBytes`, `RetainedBytes`, `Entities`, `RecursionDepth`; `ResourceFailure`: `BudgetExceeded`, `AllocationFailed`) and trips the fuse. Subsequent charges and `DecodeContext::finish_session` return that refusal even if intermediate code caught it. Allocation failures in `alloc_filled`, `concat_views`, `concat_retained`, and Zstd decoding fuse as `RetainedBytes` / `AllocationFailed`. Only `cadmpeg-core` sets the fuse.
- **Local work cap:** on `WorkBudget::exhausted`, drop the in-progress item and emit a loss naming the bound. For nested phases, use `WorkBudget::charging_slice`: the child caps at the lesser of its own limit and the parent's remainder, charging work upward as it runs without exhausting the parent if the child stops early. Use `WorkBudget::recursion_guard` for local recursion, and use detached `child_slice` plus `consume_child` only for isolated phases that must be consumed before the parent charges again.
- **Per-input bound:** refuses or skips one record or decode without fusing the session.

Always use checked arithmetic and treat overflow as excess.

## What a charge counts

A local work cap (`4`) stops work that runs too long. Charge it for the work that runs, when it runs.

- A result that the holder of the budget computed earlier charges nothing when it is used again. The same holds for a step that is skipped. Do not charge the cost of the work that the reuse avoided, and do not run code only to compute that cost.
- An evaluator charges its own steps, not the steps of a slower evaluator with the same result.
- A walk charges what it reads. A walk over the states of a history charges the changes of each state that it passes, and the records of a state only where it reads them.
- The total must not depend on the number of workers or on their timing. Speculative work on a fork charges a budget of the fork, and the commit in item order pays for it once. A fork whose cache reads give another answer in item order runs again.
- Where independent decodes share a store, such as the saved states of one site, thread timing decides which decode computes an entry. Each decode then pays the recorded work of an entry the first time that it uses the entry.
- A small bounded table that a thread keeps for speed is not charged, because thread timing decides which use fills it. To fill it must cost at most a fixed multiple of what each use charges.

A session ceiling (`3`) counts the size of the output, not work. Charge it for each record that the decode builds, also when the result comes from a store. Do not charge it for a record that the decode does not build. Records that a walk builds for one step and then drops must fit in what is left, and the session gets their charges back. Where the walk keeps such records for later steps, the records of the next state must fit beside them.

## Proportional allowances

`max_decompressed_bytes_total`, `max_decompressed_bytes_per_expand`, and `max_retained_bytes` apply an input-proportional allowance: `min(ceiling, base + per_input_byte * input_len)` (overflow clamps to `ceiling`). Input bytes, entities, and recursion depth apply their ceilings directly.

- `begin_expand` checks declared sizes against per-expand and remaining total allowances; `ExpandWriter::write` charges each chunk.
- `open_zstd` checks frame window sizes before allocating a decoder, treating oversized windows as kind-2 `NotImplemented` so callers skip that member with a loss.
- Codecs reading declared sizes compare against `DecodeContext::per_expand_allowance()` before calling `begin_expand`.
- Already-loaded inputs start with `DecodeContext::for_loaded_input`, passing physical byte length.

## Retained bytes and XML/JSON charging

Retained bytes are charged exclusively through `DecodeContext::retain_bytes` at three chokepoints:

- native record text (`NativeRecord` serialization and unknown-record attachment in `cadmpeg-ir`);
- arena buffers (`concat_views`, `concat_retained` in `cadmpeg-core`);
- retained codec copies (raw records, logical streams, mesh channels, embedded images, and Parasolid streams).

Decompression output charges decompressed bytes only. Working parse trees and caches are bounded by pre-parse estimates, per-input bounds, entity charges, and work caps.

- **`parse_xml` / `parse_input_xml`:** pre-scans XML depth (charging `enter_nested`) and estimates `roxmltree 0.21.1` allocation plus namespace-comparison work, charging `max_decompressed_bytes_total` directly without proportional scaling and fusing on refusal. `parse_input_xml` also charges attributes and distinct namespace prefixes as entities.
- **`parse_json_value` / `parse_json`:** pre-scans nesting depth and estimates `serde_json::Value` tree bytes from delimiter counts against `max_decompressed_bytes_total`.

## Retained-byte availability and scratch decodes

`DecodeContext::retained_bytes_available()` returns the remaining retained-byte allowance (or `0` once fused) without charging or fusing. Use it strictly to skip optional enrichment with a loss before building (for example, Fusion `admit_history_binding` skipping delta-state binding with `history.binding-budget-exceeded`, followed by `MAX_HISTORY_BINDING_WORK` / `history.binding-work-exceeded`). Built enrichment still charges `retain_bytes`.

`DecodeContext::scratch` isolates optional evidence work—such as Inventor history bodies, state views, profile wires, and Loft or key probes—in a separate arena whose allowance scales with carrier length. Kept results admit their bytes and entities together into the main session, whereas a refusal drops only that evidence without fusing the session. F3Z composition applies identical evidence allowances at every assembly position.

The SolidWorks replay of stored states reads each state in a `DecodeContext::try_transaction` that it rolls back. The read runs under what the session has left and gives its charges back, because its records leave with it. The replay loop admits the records of the delta that an evaluation keeps, before it reads the next state. A refusal inside a read refuses the session.

## Scan limits

`ScanLimits` in [`crates/cadmpeg-core/src/scan/mod.rs`](../crates/cadmpeg-core/src/scan/mod.rs) bounds feature-only design scans via a cumulative `ScanBudget`. Exhaustion halts the scan with `StopReason` while preserving already-admitted rows.

| Field | Default | `StopReason` |
| --- | --- | --- |
| `source_bytes` | 16 MiB | `SourceBytes` |
| `expanded_bytes` | 32 MiB | `ExpandedBytes` |
| `retained_bytes` | 64 MiB | `RetainedBytes` |
| `elapsed_time` | 5 s | `ElapsedTime` |
| `feature_count` | 100,000 | `FeatureCount` |
| `nesting_depth` | 32 | `NestingDepth` |

Parser and result storage charge `retained_bytes` before allocation and call `ScanBudget::release_retained` on drop.

## Production classifications

Every production `const MAX_*` requires a `// resource-cap: MAX_NAME = KIND` marker on the line immediately before its declaration. Run `python3 scripts/check-resource-caps.py` to verify all markers and print current counts.

### `WorkBudget::new` sites without a `MAX_*` constant

Sites forwarding a `MAX_*` parameter (CATIA mesh-quotient face slice, zero-entity candidate search, NX `GeometryWorkBudget::from_context`) classify with their constant.

| Crate | File | Limit | Value | Enforcement |
| --- | --- | --- | --- | --- |
| `cadmpeg-codec-f3d` | `src/design/decode/operands.rs` (4 sites) | `RECIPE_SIDE_SEARCH_WORK` | `1 << 22` | Edge/face recipe side search (`feature.recipe-search-budget-exceeded`). |
| `cadmpeg-codec-f3d` | `src/design/decode/scopes/pattern.rs` | `RECTANGULAR_PATTERN_RUN_WORK` | `1 << 20` | Rectangular pattern run search (`feature.pattern-instance-search-capped`). |
| `cadmpeg-codec-f3d` | `src/design/sketch_project.rs` | `SPATIAL_PROFILE_SEARCH_WORK` | `1 << 24` | Spatial sketch profile search (`sketch.profile-search-capped`). |
| `cadmpeg-parasolid` | `src/xt/driver.rs` | `transfer_limit` | 8/chart, `1_024..=65_536` | Opposite-chart transfer budget (`intersection.pcurve-completion-bounded`). |
| `cadmpeg-parasolid` | `src/xt/driver.rs` (3 sites) | `support_uv_limit` | 4/chart sample, `1_024..=1_048_576` | Support-UV validation and direct and coupled completion budgets (same loss). |
| `cadmpeg-codec-creo` | `src/container.rs` | `data.len()` | input length | `#UGC_TOC` header/row scan (`container.toc-scan-capped`). |
| `cadmpeg-codec-creo` | `src/decode/sweep/profiles.rs` | `PROFILE_VALIDATION_WORK_PER_PIECE` | `max(256 * pieces, 1 << 22)` | Extrusion profile validation (`topology.extrusion-body-rejected`). |
| `cadmpeg-parasolid` | `src/xt/emitted/evaluate.rs` (2 sites) | `SURFACE_SOLVER_LOCAL_WORK` | `1_000_000` | NURBS inversion and chord bound (`geometry.surface-solver-work-capped`). |
| `cadmpeg-codec-step` | `src/reader/geometry.rs` | `OFFSET_FIT_WORK_PER_RECORD` | `max(1 << 26, 1024 * records)` | Spline fits of the `OFFSET_CURVE_3D` curves of a file (`step/decode.warning`). |
| `cadmpeg-codec-nx` | `src/parasolid.rs` | `PROBE_WORK_PER_PAYLOAD_BYTE` | `16 * payload_len` | Failed zlib probe input bytes consumed (`source.scan-bounded`). |
| `cadmpeg-codec-sldprt` | `src/parasolid.rs` | `PROBE_WORK_PER_PAYLOAD_BYTE` | `16 * payload_len` | Zlib header candidate probes (`container.parasolid-probe-capped`). |
| `cadmpeg-codec-sldprt` | `src/tessellation.rs` | `TESSELLATION_OWNER_WORK` | `max(1 << 30, (1 << 17) * rows)` | Surface-owner trims/containment (`tessellation.owner-work-capped`). |
| `cadmpeg-codec-sldprt` | `src/pmi.rs`, `src/pmi/patch_slots.rs` | `PMI_PARSE_WORK_PER_PAYLOAD_BYTE` | `16 * payload_len` | MessagePack PMI parse (`pmi.semantic-parse-capped`). |
| `cadmpeg-codec-sldprt` | `src/swift.rs` | `SWIFT_FEATURE_WALK_WORK` | `max(1 << 24, 1024 * rows)` | SWIFT feature walks (`pmi.swift-feature-walk-capped`). |
| `cadmpeg-codec-sldprt` | `src/resolved_features/endpoints.rs` | `POINT_SOLVER_STEPS` | `1_000_000` | Placement of omitted sketch points from distances, per connected group (`sketch.point-solver-work-capped`). |
| `cadmpeg-codec-sldprt` | `src/history/configuration.rs` | `CONFIGURATION_PROJECTION_WORK` | `max(1 << 26, 64 * rows)` | Per-configuration history copy (`config.projection-work-capped`). |
| `cadmpeg-ir` | `src/eval.rs` (2 sites) | `DEFAULT_NURBS_SURFACE_INVERSION_WORK` | `1_000_000` | Unbudgeted surface inversion entry points. |
| `cadmpeg-ir` | `src/eval/admission.rs` | `parent.remaining()` | parent remainder | `within_work_slice` child (`consume_child` charges parent). |

## Routing new bounds and codec summary

### Routing rules

| Construct | Kind | Mechanism and exhaustion handling |
| --- | --- | --- |
| File-declared count or size | `2` | Validate against remaining bytes and allocate via `alloc_filled`. |
| Input recursion | `3` | Charge `enter_nested`; add a local depth constant only when the format defines one. |
| Decompression | `2` + `3` | Check kind-2 codec limits first, then expand through `begin_expand`. |
| Kept document bytes | `3` | Charge `retain_bytes`. |
| Emitted entities | `3` | Charge `admit_entities` or `charge_entities`. |
| Searches, solvers, derived walks | `4` | Bound with a named `WorkBudget` and `charging_slice`; skip the item with a loss at exhaustion. |
| Optional pre-sized enrichment | `3` / `4` | Check `retained_bytes_available()` before building and skip with a loss when exhausted. |

### Per-codec routing notes

| Codec | Routing summary |
| --- | --- |
| STEP | Nesting, anchor/`REFERENCE`, style, PMI, unit, and pcurve walks charge `enter_nested` with memoized visited sets; tessellation association caps at `MAX_ITEM_PLACEMENTS`; anchor/`REFERENCE` payload caps omit overflowing items as `decode/record.undecoded`; occurrence expansion caps at `MAX_OCCURRENCES` and `max_recursion_depth`. |
| Creo View (`.pvz`) | PVS child lists charge `enter_nested` and entities; PVS and OL GZIP streams expand through `begin_expand`; string-pool text entering the model charges `retain_bytes`; occurrences cap at `MAX_OCCURRENCES` and `max_recursion_depth`. |
| OpenUSD | Prim bodies, metadata, collections, time samples, variants, and composition arcs charge `enter_nested` (cycle detection emits a loss) and entities; prim names and tessellation arrays charge `retain_bytes`. |
| IGES | Occurrence expansion, Type 124 chains, and composite flattening charge `enter_nested` (clamped to `max_recursion_depth`); planar polyline checks share `PlanarPairBudget`; Bezier operations check `MAX_BEZIER_BLENDS`. |
| Onshape | Each stored compressed query of a feature expands once through `begin_expand` when the feature is admitted; one query expands to at most 1 MiB. |
| Rhino | Instance expansion uses `ExpansionBudget`; mesh inflation charges decompression ceilings, and `MeshBudget` skips individual meshes without fusing. |
| NX | `GeometryWorkBudget` slices emit `intersection.pcurve-completion-bounded` or `geometry.adaptive-work-bounded`; source scans, `MAX_STABLE_GRAPH_WORK`, and `MAX_ARITHMETIC_WORK` emit `source.scan-bounded`, `native.record-identity-bounded`, and `container.display-jt-arithmetic-lane-bounded` (unresolvable Display-JT meshes drop with `carrier.display-jt-tessellations-dropped`). |
| JT | Shared `cadmpeg-jt` bounds (`MAX_ARITHMETIC_VALUES`, `MAX_ARITHMETIC_WORK`, `MAX_TOPOLOGY_ITEMS`, `MAX_TOPOLOGY_SLOTS`, `MAX_LZMA_DICTIONARY_BYTES`) and scene traversal (`MAX_JT_SCENE_VISITS`) emit `geometry.arithmetic-lane-bounded` and `scene.walk-bounded`; segment ZLIB and LZMA decompression expand through `begin_expand`, and retained tessellation lanes charge `retain_bytes`. |
| Fusion (`.f3d`) | Recipe, pattern, spatial-profile, extrude-profile, and history-binding bounds emit losses naming their constant; history binding checks `retained_bytes_available()`. |
| FreeCAD | Link-array occurrences admit against `max_entities` before building; sketch profile chaining uses one `WorkBudget` per sketch. |
| BRep | Shared `cadmpeg-brep` bounds (`MAX_GEOMETRY_NESTING_DEPTH`, `MAX_LOCATION_WORK`, and `enter_nested`) cap recursive curves/surfaces and location identity expansion (`topology.location-identity-bounded`). |
| Creo | Relation evaluation bounds text with `curve-expression.text-capped`; spline, plane-support, and section-sign caps skip individual items with losses. |
| Inventor | Measures shared parameter expression nodes once, skipping past `MAX_EXPRESSION_TEXT_BYTES` (`parameter.expression-bounded`) and charging emitted text to `retain_bytes`. |
| SAT/ASM | Defines no production `MAX_*` constants. |
| CATIA | Zero-entity, object-stream, `7C02` catalog, planar-loop, and B5 caps emit bound-specific losses; standard-family evidence searches emit `topology.standard-search-bounded`; local topology-search exhaustion leaves the candidate unsolved as `TopologySearchExhausted` (recorded in coverage). |

### Solid Edge object reads

A PSM cluster uses one `WorkBudget` for candidate result-list positions and
identifiers, and bytes scanned in shared records. Indexed object lookups and
linear object iteration keep their structural bounds. The allowance is
`OBJECT_WORK_FLOOR + OBJECT_WORK_PER_BYTE * cluster_bytes`: `1 << 24` units
plus 64 units per input byte. Arithmetic
saturates. A refused charge stops that read or scan. The document reports
`storage.object-reads-capped` once for the cluster and keeps the records
already read. This is a kind-4 local work cap. It leaves the session fuse clear.

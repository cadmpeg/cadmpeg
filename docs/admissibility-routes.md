# Admissibility routes

Admissibility routes are internal decoder and encoder admission gates that run named rule subsets from [`validate/admit.rs`](../crates/cadmpeg-check/src/validate/admit.rs) on candidate or in-progress IR. Full validation runs at the application boundary (`cadmpeg check` and `convert`), combining `validate_neutral`, source-fidelity checks, registered native validators, and bounded measurement findings.

## Container metadata recovery

The [source-recovery policy](architecture.md#source-recovery) defines how codecs recover readable container data while isolating malformed metadata. The table below summarizes container and header metadata boundaries for the codecs with container-level recovery rules; entity-level rules are documented in each codec and format specification.

| Codec | Metadata and interpretation boundary |
| --- | --- |
| STEP | `parse::validate_header` matches records by name; malformed descriptive literals emit diagnostics without discarding `DATA`. Malformed entity names retain their parameter slot, and omitted-name recovery uses known shorter mappings. `DATA` numeric admission and unique schema resolution remain strict. ZIP members whose central directory does not read come from their local headers (`step/container.directory-recovered`). |
| IGES | `global::Resolution` validates Global fields individually with per-field fallbacks once delimiters resolve; unreadable suffixes past version field 23 remain source-only. Directory display fields are admitted independently of identity, Parameter Data, status, and transforms without substituting values. |
| Rhino | `container::scan` permits absent or short header comments while requiring valid chunk bounds. The first properties and settings tables supply writer version and metadata (even when ordered after objects), while duplicate copies remain opaque. |
| FreeCAD | `container::parse_document` accepts numeric `SchemaVersion` spellings (`02`, `+2`) and diagnoses conflicting version aliases. Invalid `FileVersion` affects only legacy inline element maps; independent B-rep shapes, self-framed maps, and valid appearance providers survive malformed optional ZIP payloads or GUI metadata. Members whose central directory does not read come from their local headers (`fcstd/container.directory-recovered`). |
| Inventor | `property_set::inventory` retains malformed property streams as `PropertySetState::Malformed`. Binary kernel product strings advance by byte length regardless of text encoding, and tolerances fall back independently with diagnostics. Compound storage and `RSeStorage` remain required. |
| Fusion | `container::scan` requires manifest asset selection, GUID anchors, layout markers, and byte bounds while recovering descriptive manifest payloads and unreadable previews, images, or OGS caches with diagnostics. Text SMT shares SAT header recovery, and tolerances are admitted independently. Members of the archive and of a Protein archive whose central directory does not read come from their local headers (`f3d/container.directory-recovered`). |
| SolidWorks | `container` skips unreadable optional expanded payloads while propagating resource errors, and selects body streams by stream name and Parasolid header. |
| CATIA | `container::scan_bytes` gates payload discovery on magic, directory fields, and segment bounds, while optional summary records are collected independently. |
| Creo | `container::scan_bytes` gates payloads on header and section framing; downstream semantic admission and model-name collection run separately. |
| NX | `container::scan_bytes` requires valid directory offsets, non-overlap, and file spans to locate payloads. |
| Creo View | `package::Package::open` recovers central directories from local headers (`pvz/container.directory-recovered`) and requires one `.pvs` member. Unknown structure generations run as `pvz:unknown` (`pvz/source.dialect-unverified`). Failed `.pvs`, property, or `.ol` exact streams drop their part while surviving metadata and tessellations are retained; session resource errors propagate. |
| OpenUSD | `detect::header` reads the text cookie or USDC bootstrap header (unknown text versions run as `usd:unknown` with `usd/source.dialect-unverified`; USDC 0.0.1 through 0.15.0 are supported). USDA grammar admits or refuses the whole layer; mismatched attribute types, transforms, or mesh/curve/patch counts report losses while preserving the rest of the layer. USDZ members whose central directory does not read come from their local headers (`usd/container.directory-recovered`). |
| eDrawings | `package::Package::open` recovers central directories (`edrawings/container.directory-recovered`) and requires `eModel` (`WrongFormat` otherwise). Other HSF versions run as `edrawings:unknown`. Broken zlib or model streams drop with `decode/record.unreadable` or `decode/record.undecoded` while package metadata survives; failed shells or instances preserve the remaining model. |
| Alibre | `container::AlibreContainer::open` requires `SAB_DATA` and `STEP_DATA` for a part, or `CONSTITUENTS` and `STEP_DATA` without `SAB_DATA` for an assembly (`.AD_ASM`, dialect `alibre:cfb-assembly`, no admission gate; each component is admitted by this row). Missing ACIS magic or stream bounds classify as `alibre:unknown` (`UnsupportedDialect`), and failed ACIS framing or decode refuses the part. |
| SAT/ASM | `sat::parse_header` recovers malformed product metadata, unused record counts, and optional tolerances while requiring unit scale, stream framing, and reference width. |

A successful decode does not by itself establish valid IR. Application validation computes input-proportional allowances from the physical input byte length measured by the loader, preserving configured absolute ceilings without copying the source again or inferring allowances from metadata.

## Shared IR fixtures

[`crates/cadmpeg-test-support/src/admissibility.rs`](../crates/cadmpeg-test-support/src/admissibility.rs) provides four shared fixtures:

| Fixture | Outcome | Driving check |
| --- | --- | --- |
| `accepted_empty` | Accept | (none) |
| `rejected_missing_point` | Reject | `ReferentialIntegrity` |
| `rejected_missing_region` | Reject | `ReferentialIntegrity` and topology |
| `rejected_outside_admission` | Full validation rejects; admission sets accept | `Counts` |

## Shared core (`DRAFT_CORE`)

Every finding carries `Finding.rule` (`[<codec>/]<area>.<detail>`). `DRAFT_CORE` lists the model-class rule names that a decoder may test candidates against (CADIR v11 [section 3.3](cadir-v11.md#33-partial-decode)): rules from `Identity`, `ReferentialIntegrity`, `NativeLinks`, `CoedgePairing`, `ShellTopology`, `WireTopology`, `CarrierReachability`, `ParameterDomain`, and `GeometricConsistency` outside the design layer. Unlisted rules and design-layer findings never refuse a candidate unless explicitly added in [`validate/admit.rs`](../crates/cadmpeg-check/src/validate/admit.rs). Run `python3 scripts/name-validation-rules.py --admission` to list current rule names.

API: `cadmpeg_check::validate::admit::{admit, admit_with_annotations, admit_with_additional_native_identities, Admission}`.

## Per-route subsets

| Route | Policy | Notes |
| --- | --- | --- |
| F3D result body | Core via `admit_closed_topology` | Single closed history-state body; failure emits `feature.history-body-undecoded`. |
| Rhino draft | `RHINO_DRAFT` (core + annotation rules) | Pre-finalize (arena order excluded). |
| Rhino instance | `RHINO_INSTANCE` (core) | Pre-finalize; no mid-expansion finalize. |
| CATIA admission | `CATIA_ADMISSION` (core) | Finalize first; pending native identities passed via helper. |
| Solid Edge partition | Core via `admit` | Finalize first; each partition alone, before it joins the document. A refused partition is a given-up part. |
| IGES projection check | Full `validate_neutral` | Non-refusing; each Error becomes `iges/projection.invalid`. |

Codecs outside this table run no internal decode or export admission gate and validate only at the application boundary.

## Routes and dialects

Routes are selected by pipeline stage and apply uniformly across all dialects of a format. Per-dialect fixture coverage is recorded in [`dialect-support.toml`](../crates/cadmpeg-registry/docs/dialect-support.toml):

- **Rhino draft and instance:** fixtures cover `rhino:archive-3`, `-4`, `-50`, `-60`, `-70`, and `-80`; `rhino:archive-1` has a reject fixture (`reject_v1.3dm`); `rhino:archive-2`, `-5`, and `-90` have no committed fixture; `rhino:unknown` runs the chunked route under `Admission::Residual`.
- **CATIA admission:** every declared `catia:` dialect row has fixture coverage.

## Native passthrough arenas

Semantic writers omit unsupported native arenas and report them. An untyped IGES record is a given-up part (CADIR v11 [section 3.3](cadir-v11.md#33-partial-decode)) stored in `unknowns` and retained bytes; the export wrapper skips emitting a loss for `unknowns` because decode already reported the part, and the semantic writer reports its Directory and Parameter cards dropped. Verbatim replay copies the retained source image with all quarantined cards intact. When recording entity counts in export reports, encoders count arena rows using `CadIr::census`.

## Application composition

`cadmpeg check` and `convert` compose validation from three stages:

1. `validate_neutral` (or `validate_neutral_with_source_fidelity`);
2. every registered native validator for present namespaces (with optional `SourceFidelity`);
3. `cadmpeg_measure::findings` (`RingOrder` and `Orientation` warnings; see [check findings](measurement.md#check-findings)).

Decoders and export admission routes never run measurement or refuse on `RingOrder` or `Orientation`.

### NX Deltas validation

NX native validation checks Deltas structure and compares all six Deltas arenas against projections derived from retained inflated stream bytes (exact identities, sets, fields, schemas, headers, prefixes, and residual spans). Stopped streams emit `NativeLinks` `Info` with the stop offset and reason; missing sidecars or digest-only retained streams emit structural-only `NativeLinks` `Info`; and a present sidecar missing a claimed stream emits `NativeLinks` `Error`. Empty Deltas arenas emit no source findings. Resource refusals propagate as check-stage errors.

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
| 3DXML (`cadmpeg-codec-3dxml`) | `container::open` reads `.3dxc`/`.3dxml` ZIP archives (`ArchiveSnapshot::new`) or standalone XML (`parse_xml`) under kind-1 probe/depth, kind-2 member-size, and kind-4 scan/rep limits; does not use `run_part`. |
| Open CASCADE BRep (`cadmpeg-codec-brep`) | `detect::confidence` and `decode::decode` delegate to `cadmpeg-brep` with no separate archive container layer. |
| BRL-CAD (`cadmpeg-codec-brlcad`) | `container::open` parses v4 and v5 framing; v5 GZIP payloads expand through `begin_expand` after `per_expand_allowance`; does not use `run_part`. |
| C3D (`cadmpeg-codec-c3d`) | `header::open` frames standalone streams or ZIP packages (`ArchiveSnapshot::new`) under kind-1 header/probe, kind-2 member/scan, and kind-4 container-work limits; does not use `run_part`. |
| CATIA V4 (`cadmpeg-codec-catiav4`) | `container::open` parses 80-byte-framed `.model` chunks under `MAX_DETECT_CHUNK0_LEN` and kind-2/kind-4 record and scan limits. |
| CATIA CGR (`cadmpeg-codec-cgr`) | `container::open` frames `V5_CFV2` containers and standalone `.cgr` streams under kind-2 directory/descriptor and kind-4 container-work limits. |
| KeyCreator / CADKEY (`cadmpeg-codec-ckd`) | `container::open` opens CFB containers (`CompoundSnapshot::new`) under kind-1 header/SAT-line, kind-2 stream/ACIS-scan, and kind-4 container-work limits; does not use `run_part`. |
| Creo Elements/Direct (`cadmpeg-codec-cocreate`) | `container::open` opens plain, GZIP, Unix `compress` LZW, or ZIP inputs (`ArchiveSnapshot::new`) and expands via `begin_expand`; does not use `run_part`. |
| MicroStation DGN (`cadmpeg-codec-dgn`) | `decode::detect`, `decode::inspect`, and `decode::decode` read v8 CFB (`CompoundSnapshot::new`) and v7 records under kind-1/2/4 limits; does not use `run_part`. |
| Autodesk DWF (`cadmpeg-codec-dwf`) | `container::open` opens ZIP/OPC packages (`ArchiveSnapshot::new`) and XML members (`parse_xml`) under kind-1/2/4 member, probe, and XML limits; does not use `run_part`. |
| AutoCAD DWG (`cadmpeg-codec-dwg`) | `container::open` parses header and section-directory framing and expands streams via `begin_expand` after `per_expand_allowance`; does not use `run_part`. |
| AutoCAD DXF (`cadmpeg-codec-dxf`) | `decode::summary` and `decode::decode` parse DXF streams (with embedded ACIS handled via `cadmpeg-asm`) under kind-1/2/4 limits; no archive container layer. |
| FBX (`cadmpeg-codec-fbx`) | `detect::detect` / `detect::detect_whole` and `decode::decode` read binary and ASCII streams using `per_expand_allowance` and `enter_nested`; no archive container layer. |
| IDF (`cadmpeg-codec-idf`) | `decode::summary` and `decode::decode` parse IDF text under `MAX_DETECT_BYTES`, `MAX_DETECT_LINES`, and kind-2/kind-4 parse limits. |
| IDX (`cadmpeg-codec-idx`) | `container::detect` / `container::detect_whole` and `decode::decode` parse EDMD XML (`parse_xml`) under kind-1 nesting/prologue, kind-2 XML-size, and kind-4 body limits. |
| IFC (`cadmpeg-codec-ifc`) | `container::open` reads `.ifc` and `.ifczip` (`ArchiveSnapshot::new`) under kind-1/2/4 depth, geometry, and entity-work limits; does not use `run_part`. |
| IronCAD (`cadmpeg-codec-ironcad`) | `container::open` reads CFB containers (`CompoundSnapshot::new`); isolates decode work with `run_part` and `give_up_part`, expands via `begin_expand`, checks `retained_bytes_available`, and marks unverified dialects with `dialect-unverified`. |
| JT (`cadmpeg-codec-jt`) | `detect::confidence` and `decode::decode` delegate framing and decompression to `cadmpeg-jt`; caps scene walks with `MAX_JT_SCENE_VISITS`. |
| KOMPAS-3D (`cadmpeg-codec-kompas`) | `container::open` reads ZIP (`ArchiveSnapshot::new`) or OLE2 CFBF (`CompoundSnapshot::new`) containers and XML (`parse_xml`) under kind-1/2/4 probe/member/ref limits; does not use `run_part`. |
| MJCF (`cadmpeg-codec-mjcf`) | `decode::decode` parses XML (`parse_xml`) under kind-4 depth/node/mesh caps, delegating model identity to `cadmpeg-mechanism`. |
| Navisworks (`cadmpeg-codec-nwd`) | `header::open` parses `.nwd`/`.nwc` framing and CFB storage (`CompoundSnapshot::new`) under kind-1 header, kind-2 stream/scan, and kind-4 container-work limits; does not use `run_part`. |
| Onshape (`cadmpeg-codec-onshape`) | `detect.rs` recognizes ZIP-prefix/bundle packages and reads JSON (`parse_json_value`); isolates parts with `run_part` and `give_up_part` and expands stored queries via `begin_expand` after `per_expand_allowance`. |
| OpenSCAD (`cadmpeg-codec-openscad`) | `decode::decode` parses text sources with no archive container layer under kind-2 lowering caps and `MAX_PARSE_WORK`. |
| Plasticity (`cadmpeg-codec-plasticity`) | `container::open` frames chunked binary containers under kind-1 chunk/depth/manifest caps and `per_expand_allowance`. |
| ArchiCAD (`cadmpeg-codec-pln`) | `container::open` reads `.pln`/`.pla` `ROF FDB ` blocks and expands via `begin_expand` after `per_expand_allowance`; does not use `run_part`. |
| PRC (`cadmpeg-codec-prc`) | `container::open` reads PRC and 3D PDF containers (via `cadmpeg-pdf`) under kind-1 schema/bit and kind-2 string/depth limits; does not use `run_part`. |
| QIF (`cadmpeg-codec-qif`) | `container::open` reads ISO 23952 XML (`parse_xml`) under kind-1 prologue/prefix, kind-2 XML/binary, and kind-4 mesh/work limits; marks unverified dialects with `dialect-unverified`. |
| Revit (`cadmpeg-codec-rvt`) | `container::open` reads CFB containers (`CompoundSnapshot::new`), embedded archives (`ArchiveSnapshot::new`), and XML (`parse_xml`) under `per_expand_allowance` and 61 kind-2 `MAX_*` caps; does not use `run_part`. |
| SpaceClaim / Discovery (`cadmpeg-codec-scdoc`) | `container::open` reads OPC ZIP archives (`ArchiveSnapshot::new`) and XML (`parse_xml`) under kind-1 probe/element and kind-2 XML-size limits; does not use `run_part`. |
| Shapr3D (`cadmpeg-codec-shapr3d`) | `container::open` reads ZIP archives (`ArchiveSnapshot::new`) or SQLite 3 workspaces with JSON (`parse_json_value`), checking `per_expand_allowance` and using `run_part`. |
| SketchUp (`cadmpeg-codec-skp`) | `container::open` reads `.skp` preambles, ZIP archives (`ArchiveSnapshot::new`), and XML (`parse_xml`); uses `try_transaction`, `per_expand_allowance`, and `retained_bytes_available`; does not use `run_part`. |
| SolveSpace (`cadmpeg-codec-slvs`) | `decode::decode` parses text sources with no archive container layer under kind-2 curve/line/record caps and `MAX_PARSE_WORK`. |
| SolidCraft (`cadmpeg-codec-solidcraft`) | `package::open` / `package::parse` opens ZIP packages (`ArchiveSnapshot::new`) and JSON (`parse_json_value`), recovers central directories (`directory-recovered`), and marks unverified dialects with `dialect-unverified`; does not use `run_part`. |
| Solid Edge (`cadmpeg-codec-solidedge`) | `container::open` opens CFB containers (`CompoundSnapshot::new`), isolates partition work with `run_part` and `admit` (see [Per-route subsets](#per-route-subsets)), and marks unverified dialects with `dialect-unverified`. |
| SVG (`cadmpeg-codec-svg`) | `decode::classify`, `decode::inspect`, and `decode::decode` parse XML (`parse_xml`) under kind-1 CSS, kind-2 style/loop, and kind-4 `MAX_PARSE_WORK` limits. |
| TopSolid (`cadmpeg-codec-topsolid`) | `container::open` opens TopSolid 7 ZIP (`ArchiveSnapshot::new`) and TopSolid 6 CFB (`CompoundSnapshot::new`) containers plus XML (`parse_xml`) under kind-1/2/4 probe/member limits; does not use `run_part`. |
| U3D (`cadmpeg-codec-u3d`) | `container::open` reads U3D and 3D PDF containers (via `cadmpeg-pdf`) under kind-2 arithmetic-coder/stream and kind-4 work/texture limits. |
| URDF (`cadmpeg-codec-urdf`) | `decode::decode` parses XML (`parse_xml`) under kind-4 graph/node/link/joint caps, delegating model identity to `cadmpeg-mechanism`. |
| VDA-FS (`cadmpeg-codec-vda`) | `detect::detect` / `detect::detect_whole` and `decode::decode` read DIN 66301 ASCII under kind-1 detection, kind-2 depth/line, and kind-4 `MAX_PARSE_WORK` limits. |
| Vectorworks (`cadmpeg-codec-vwx`) | `container::open` frames outer headers (delegating embedded bodies to `cadmpeg-parasolid`) and expands via `begin_expand` after `per_expand_allowance`; does not use `run_part`. |
| Alias WIRE (`cadmpeg-codec-wire`) | `container::open` scans version headers bounded by `MAX_VERSION_SCAN_LEN` and marks unverified dialects with `dialect-unverified`. |
| Parasolid (`cadmpeg-codec-xt`) | `detect::confidence` / `detect::inspect` and `decode::decode` delegate transmit framing to `cadmpeg-parasolid` and mark unverified dialects with `dialect-unverified`. |
| ZW3D (`cadmpeg-codec-zw3d`) | `container::open` scans ZW3D/VX preambles, markers, and previews under kind-1 detect/line, kind-2 preview/PNG, and kind-4 `MAX_BODY_SCAN_BYTES` limits. |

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
| Rhino draft | `ANNOTATED_DRAFT` (core + annotation rules) | Pre-finalize (arena order excluded). |
| Rhino instance | `DRAFT_CORE` (core) | Pre-finalize; no mid-expansion finalize. |
| CATIA admission | `DRAFT_CORE` (core) | Finalize first; pending native identities passed via helper. |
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

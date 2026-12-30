# cadmpeg-fuzz

`cadmpeg-fuzz` provides libFuzzer harnesses for cadmpeg codecs, intermediate representation (IR) operations, and STEP export. It is an unpublished, standalone Cargo workspace because `cargo-fuzz` requires nightly Rust and fuzz-specific build settings.

## Running a target

Run fuzz commands from the repository root:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container
```

A target runs until it hits a failure or a libFuzzer limit. Bound local checks by placing libFuzzer options after `--`:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container -- -max_total_time=60
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_writer -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_roundtrip -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz iges_writer -- -runs=1000
```

Pass one or more corpus directories between the target name and `--`. Checked-in seeds use one directory per target under [`seeds/`](seeds):

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_container crates/cadmpeg-fuzz/seeds/f3d_container
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_asm_header crates/cadmpeg-fuzz/seeds/f3d_asm_header
```

## Triaging failures

`cargo-fuzz` writes discovered failures under `crates/cadmpeg-fuzz/artifacts/<target>/`. Reproduce a failure by passing the artifact path as a corpus argument:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_container crates/cadmpeg-fuzz/artifacts/f3d_container/<artifact>
```

Reduce and classify crash artifacts before promoting them into [`seeds/<target>/`](seeds) or a codec unit test. Keep seed files small and targeted to distinct parser states inside the directory named for that target.

A reduced `crash-*` or `oom-*` input becomes a regression gate only when a codec unit test feeds those bytes through the same public entry point the harness used (`detect`, `inspect`, `decode`, or the `::fuzz` wrapper). The `artifacts/` directory remains gitignored.

## Limits and dictionaries

Container and end-to-end harnesses run with `DecodeOptions::default()` (desktop salvage ceilings). Any declared-count allocation exceeding the remaining input is a parser bug under that profile. The nightly smoke job passes `-rss_limit_mb=2048`; an OOM on a tens-of-bytes input violates policy.

Checked-in dictionaries live under [`dictionaries/`](dictionaries). `cargo-fuzz` does not load them automatically; pass `-dict=crates/cadmpeg-fuzz/dictionaries/<target>.dict` after `--` when a target-specific dictionary exists, or pass the format-prefix dictionary otherwise:

- Format dictionaries: `f3d.dict`, `inventor.dict`, `fcstd.dict`, `sldprt.dict`, `catia.dict`, `creo.dict`, `nx.dict`, `rhino.dict`, `iges.dict`, `sat.dict`, `pvz.dict`, `usd.dict`, `step.dict`.
- Shared harness dictionaries: `protein.dict`, `compound.dict`, `decode.dict`, `acis.dict`.

The nightly smoke job loads matching dictionaries automatically.

## Targets

### Container and end-to-end pipelines

These targets exercise format detection, container inspection, and full decoding:

| Format / Scope | Targets |
| --- | --- |
| Fusion 360 | `f3d_container` |
| FreeCAD | `fcstd_container`, `fcstd_decode`, `fcstd_write`, `fcstd_support` |
| SolidWorks | `sldprt_container`, `sldprt_pmi` |
| CATIA V5 | `catia_container` |
| Creo Parametric | `creo_container` |
| Siemens NX | `nx_container` |
| Rhino | `rhino_container` |
| IGES | `iges_container` |
| ACIS / ASM | `sat_container` |
| Creo View | `pvz_container` |
| OpenUSD | `usd_container`, `usd_crate`, `usd_package` |
| Other codecs | `solidedge_codec`, `ironcad_codec`, `xt_codec`, `jt_codec`, `dwg_codec`, `rvt_codec`, `zw3d_codec`, `plasticity_codec`, `onshape_codec`, `vwx_codec` |

### Native writing and round-trip

| Target | Behavior |
| --- | --- |
| `f3d_writer` | Parses IR, generates a source-less `.f3d` archive, inspects it, and decodes it. |
| `f3d_roundtrip` | Decodes an `.f3d` archive, replays it through the native writer, and decodes the result. |
| `iges_writer` | Selects IGES 5.1, 5.2, or 5.3 from its control byte and runs source-less planning, topology synthesis, unknown-stub omission, inspection, semantic re-decode, validation, and byte-exact replay. |
| `usd_roundtrip` | Decodes a USDA layer, writes it as USDA 1.0, and decodes the result. |
| `xt_roundtrip` | Decodes a Parasolid transmit file, writes it, and decodes the result. |

### Focused parser targets

Focused parser harnesses invoke their crate's `::fuzz` entry points, except the NX XT targets, which call shared `cadmpeg_fuzz::xt` wrappers with the host profile from `cadmpeg_codec_nx::fuzz`.

| Domain | Targets | Notes |
| --- | --- | --- |
| Kernel | `acis_header`, `sab_solved_records`, `parasolid_native` | Shared ACIS/ASM and Parasolid parsers. |
| F3D | `f3d_asm_header`, `f3d_sab_frame`, `f3d_nurbs_surfaces`, `f3d_nurbs_curves`, `f3d_nurbs_pcurves` | ASM header, SAB framing, and NURBS carriers. |
| SolidWorks | `sldprt_parasolid`, `sldprt_container_scan`, `sldprt_entity`, `sldprt_xt_stream` | Container scan, entity records, and Parasolid/XT streams. |
| CATIA V5 | `catia_geometry_vertices`, `catia_geometry_surfaces`, `catia_a8_surfaces`, `catia_a5_surfaces`, `catia_b5`, `catia_e5`, `catia_zero_entity`, `catia_container_dir`, `catia_e5_orientation`, `catia_value_block`, `catia_catalog`, `catia_object_graph`, `catia_topology`, `catia_naming_report`, `catia_legacy_run`, `catia_display_tables` | Directory, catalog, object graph, topology, surface records, naming reports, legacy runs, and display meshes. |
| Creo | `creo_psb_tokens`, `creo_compact_int`, `creo_short_form_float`, `creo_container_scan`, `creo_surface_rows`, `creo_curve_prototypes`, `creo_datum`, `creo_scalar` | PSB container tokens, primitives, curves, surfaces, and datums. |
| NX | `nx_parasolid`, `nx_geometry_points`, `nx_geometry_surfaces`, `nx_geometry_curves`, `nx_nurbs_surfaces`, `nx_nurbs_curves`, `nx_om`, `nx_topology`, `nx_deltas`, `nx_intersection` | OM records, Deltas, Parasolid XT wrappers, and geometry. |
| Inventor and shared containers | `inventor_codec`, `inventor_database`, `inventor_rse_meta`, `inventor_rse_records`, `inventor_property_set`, `inventor_protein_envelope`, `compound_snapshot`, `protein_decode` | `InventorCodec`, RSe databases, OLE properties, Protein, and CFB snapshots. |
| Rhino | `rhino_chunks`, `rhino_object_record`, `rhino_nurbs`, `rhino_mesh_buffer`, `rhino_brep`, `rhino_subd`, `rhino_cage`, `rhino_hatch`, `rhino_polyedge` | 3DM chunks, object records, Breps, SubD, and geometry buffers. |
| FreeCAD | `fcstd_xml`, `fcstd_gui`, `fcstd_brep`, `fcstd_element_map`, `fcstd_auxiliary` | `Document.xml`, GUI XML, B-rep, element maps, and auxiliary streams. |
| IGES | `iges_cards`, `iges_global`, `iges_directory`, `iges_parameters` | Calls `cadmpeg_codec_iges::fuzz`. |
| Alibre | `alibre_sab`, `alibre_codec` | `alibre_sab` calls `cadmpeg_codec_alibre::fuzz` on raw `SAB_DATA` bytes; `alibre_codec` runs detection, inspection, and decode through `AlibreCodec` using a copy of the committed CC0 specimen [`corpus/alibre/cylinder.AD_PRT`](../../corpus/alibre/cylinder.AD_PRT). |
| Creo View | `pvz_package`, `pvz_exact` | Calls `cadmpeg_codec_pvz::fuzz`. |
| eDrawings | `edrawings_package`, `edrawings_stream`, `edrawings_model` | Calls `cadmpeg_codec_edrawings::fuzz`. |
| OpenUSD | `usd_layer` | Calls `cadmpeg_codec_usd::fuzz`. |
| IronCAD | `ironcad_scene` | Calls `cadmpeg_codec_ironcad::fuzz`. |
| SolidCraft | `solidcraft_source` | Calls `cadmpeg_codec_solidcraft::fuzz` and whole-codec inspection and decode. |

### IR and STEP

| Target | Behavior |
| --- | --- |
| `ir_from_json` | Parses a `CadIr` JSON document. |
| `ir_validate` | Parses and validates a `CadIr` document. |
| `ir_diff` | Splits input into two JSON documents and computes their structural diff. |
| `ir_canonical_roundtrip` | Serializes parsed IR to canonical JSON and parses it again. |
| `ir_validate_mutated` | Uses the first byte to select a semantic mutation, parses remaining bytes as IR, and validates the result. |
| `step_writer` | Parses IR and writes STEP with default options. |
| `step_writer_custom` | Derives STEP header fields from an 8-byte prefix, then parses remaining bytes as IR. |
| `step_lexer` | Tokenizes arbitrary Part 21 bytes. |
| `step_parser` | Parses arbitrary Part 21 exchange structures and resolves instance references. |
| `step_reader` | Exercises public STEP inspection on arbitrary bytes. |
| `step_decode` | Exercises public STEP semantic decoding on arbitrary bytes. |
| `step_geometry_degenerate` | Parses IR and exercises STEP export with any degenerate geometry present. |
| `decode_pipeline_mutated` | Uses the first byte to mutate remaining container bytes, then runs detection, inspection, and decoding for every registered container codec. |

Every harness treats a panic, abort, sanitizer finding, or libFuzzer timeout as a failure. Parse and validation errors are expected outcomes for malformed inputs and are discarded, because the harness contract is robustness rather than acceptance.

## Seed maintenance

Checked-in seeds live in [`seeds/`](seeds) under `crates/cadmpeg-fuzz/seeds/<target>/`. Generators resolve that tree and the donated FCStd fixture relative to `CARGO_MANIFEST_DIR`, independent of the current working directory.

### Seed provenance

Every file outside the seven generated `fcstd_*` directories and [`seeds/alibre_codec/cylinder`](seeds/alibre_codec/cylinder) is either emitted from literals in the generator sources under [`src/bin/`](src/bin) or written by hand as a parser input. Those synthetic and hand-authored seeds contain no bytes carved from CAD application output, vendor samples, customer files, or third-party CAD files. The seven generated `fcstd_*` directories are derived from the donated CC0 FCStd fixture by `generate_fcstd_seeds` (while `fcstd_write` is hand-authored), and `alibre_codec/cylinder` is a verbatim copy of the committed CC0 specimen [`corpus/alibre/cylinder.AD_PRT`](../../corpus/alibre/cylinder.AD_PRT). Public CAD fixtures enter the repository only through the [corpus donation process](../../corpus/README.md).

### Regenerating seeds

Most of the seed tree is produced by running seven generators from the repository root in this exact order:

```sh
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_comprehensive_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_all_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_submodule_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_rhino_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_iges_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_fcstd_seeds
```

Order matters where generators overlap on container targets:

- `generate_seeds` writes only the F3D container seeds.
- `generate_comprehensive_seeds` leaves F3D untouched and writes deeper SolidWorks, CATIA, Creo, and NX container inputs.
- `generate_all_seeds` writes container, IR, and version-selecting `iges_writer` IR seeds, then derives deterministic mutants for base files of at least 32 bytes: `.mut_trunc` (50% truncation), `.mut_flip` (one inverted byte at the midpoint), and `.mut_lenmax` (four `0xff` bytes at the quarter-length offset).
- `generate_submodule_seeds` writes focused parser inputs, including CATIA catalog/graph/topology, Creo datum/scalar, NX OM/deltas/intersection/topology, and Rhino cage/hatch/polyedge.
- `generate_rhino_seeds` writes Rhino parser inputs.
- `generate_iges_seeds` writes valid IGES 5.3 point and trimmed-sheet seeds for `iges_container`.
- `generate_fcstd_seeds` deletes and rewrites its seven `fcstd_*` directories from the donated FCStd fixture and writes nothing else, so it must run last.

Regeneration overwrites files with matching names and may add deterministic mutants. Review the resulting diff before committing regenerated seeds.

### Hand-authored seeds and verification

Hand-authored seeds—including focused STEP, IGES, SAT, Creo View, eDrawings, `fcstd_write`, `decode_pipeline_mutated`, and `alibre_codec/cylinder`—are committed directly and not overwritten by generators. Creo View seeds encode specification-grammar packages, members, and exact streams produced by `cadmpeg-codec-pvz` test support.

[`scripts/check-fuzz-seeds.py`](../../scripts/check-fuzz-seeds.py) runs in the nightly smoke job. It executes the seven generators in order against a temporary tree via `CADMPEG_FUZZ_SEED_ROOT` and compares the output byte for byte against `crates/cadmpeg-fuzz/seeds/`, cross-checking hand-authored entries against its `AUTHORED` tuple. Promoting a reduced crash artifact into `seeds/<target>/` requires adding its relative path to `AUTHORED`.

## Adding or changing a harness

1. Place the harness in [`fuzz_targets/`](fuzz_targets) and add a matching `[[bin]]` entry in [`Cargo.toml`](Cargo.toml) with `test = false`, `doc = false`, and `bench = false`. A source file without a manifest entry cannot run through `cargo fuzz run`.
2. Keep the harness deterministic for a given byte slice, return early when an input cannot reach the operation under test, and return expected parse errors normally.
3. Place reusable structural inputs in `crates/cadmpeg-fuzz/seeds/<target>/` so libFuzzer can mutate them into malformed cases.

Because generator utilities are also declared as `[[bin]]` targets, `cargo fuzz list --fuzz-dir crates/cadmpeg-fuzz` prints them alongside fuzz targets. The nightly smoke job skips binaries without a matching `fuzz_targets/<name>.rs` file, continues past failing targets, passes matching dictionaries, and caches `corpus/` across runs up to 1 GiB.

The Solid Edge submodule generator writes a valid PSM predecessor chain,
reverse object storage, a self-reference and a parent cycle to
`seeds/solidedge_codec`. The existing seed reproduction gate checks their
bytes. The container reachability gate checks that both valid orders reach
history. The codec tests compare every seed with independently built synthetic
records. Run `solidedge_codec` with `-dict=dictionaries/solidedge.dict` to use
the PSM and topology-proxy tokens.

# cadmpeg-fuzz

`cadmpeg-fuzz` contains libFuzzer harnesses for cadmpeg codecs, intermediate
representation (IR) operations, and STEP export. It is an unpublished,
standalone Cargo workspace because `cargo-fuzz` requires nightly Rust and
fuzz-specific build settings.

Run commands from the repository root:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container
```

The campaign runs until it finds a failure or receives a libFuzzer limit.
Bound a local check by placing libFuzzer options after `--`:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_container -- -max_total_time=60
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_writer -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz f3d_roundtrip -- -runs=1000
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz iges_writer -- -runs=1000
```

Pass one or more corpus directories between the target and `--`. The checked-in
seeds use one directory per target:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_container crates/cadmpeg-fuzz/seeds/f3d_container
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_asm_header crates/cadmpeg-fuzz/seeds/f3d_asm_header
```

`cargo-fuzz` stores discovered failures under
`crates/cadmpeg-fuzz/artifacts/<target>/`. Reproduce one by passing its path as
a corpus argument:

```sh
cargo +nightly fuzz run --fuzz-dir crates/cadmpeg-fuzz \
  f3d_container crates/cadmpeg-fuzz/artifacts/f3d_container/<artifact>
```

Reduce and classify crash artifacts before promoting them into
`crates/cadmpeg-fuzz/seeds/<target>/` or a codec unit test. Seed files should
be small inputs that reach a distinct parser state. Keep each seed in the
directory named for its target.

A reduced `crash-*` or `oom-*` input becomes a regression only when a codec
unit test feeds those bytes through the same public entry the harness used
(`detect` / `inspect` / `decode`, or the `::fuzz` wrapper). The artifact
directory stays gitignored; the unit test is the gate.

Container and end-to-end harnesses use `DecodeOptions::default()` (desktop
salvage ceilings). A declared-count allocation that exceeds remaining input is
a parser bug under that profile. The nightly smoke job passes
`-rss_limit_mb=2048`; an OOM on a tens-of-bytes input is not a policy-legal
result.

Checked-in dictionaries live under `dictionaries/`. `cargo-fuzz` does not load
them by itself. Pass `-dict=crates/cadmpeg-fuzz/dictionaries/<target>.dict`
after `--` when a target-specific file exists, or the format-prefix file
(`f3d.dict`, `inventor.dict`, `fcstd.dict`, `sldprt.dict`, `catia.dict`,
`creo.dict`, `nx.dict`, `rhino.dict`, `iges.dict`, `sat.dict`, `pvz.dict`,
`usd.dict`, `step.dict`, plus `protein.dict`, `compound.dict`, `decode.dict`,
`acis.dict` for the shared harnesses) otherwise. The nightly smoke
job does this.

## Targets

Container and end-to-end codec paths call format detection, inspection, and
decoding:

- `f3d_container`
- `fcstd_container`, `fcstd_decode`, `fcstd_write`, `fcstd_support`
- `sldprt_container`, `sldprt_pmi`
- `catia_container`
- `creo_container`
- `nx_container`
- `rhino_container`
- `iges_container`
- `sat_container`
- `pvz_container`
- `usd_container`, `usd_crate`, `usd_package`
- `solidedge_codec`, `ironcad_codec`, `xt_codec`

Native writing and replay:

- `f3d_writer` parses IR, generates a source-less archive, inspects it, and
  decodes it.
- `f3d_roundtrip` decodes an archive, replays it through the native writer, and
  decodes the result.
- `iges_writer` selects IGES 5.1, 5.2, or 5.3 from its control byte; exercises
  source-less planning, topology synthesis, unknown-stub omission,
  inspection, semantic re-decode, validation, and byte-exact replay.
- `usd_roundtrip` decodes a USDA layer, writes it as USDA 1.0, and decodes the
  result.

Focused parser coverage. A focused codec parser target calls its codec's
`::fuzz` entry points, except the NX XT targets, which call the shared
`cadmpeg_fuzz::xt` wrappers with the host profile from `cadmpeg_codec_nx::fuzz`.

- Kernel: `acis_header`, `asm_acis_interned`, `parasolid_native`
- F3D: `f3d_asm_header`, `f3d_sab_frame`, `f3d_nurbs_surfaces`,
  `f3d_nurbs_curves`, `f3d_nurbs_pcurves`
- SolidWorks: `sldprt_parasolid`, `sldprt_container_scan`, `sldprt_entity`,
  `sldprt_topology`, `sldprt_spline_curves`, `sldprt_spline_surfaces`
- CATIA: `catia_geometry_vertices`, `catia_geometry_surfaces`,
  `catia_a8_surfaces`, `catia_a5_surfaces`, `catia_b5`, `catia_e5`,
  `catia_zero_entity`, `catia_container_dir`, `catia_e5_orientation`,
  `catia_value_block`, `catia_catalog`, `catia_object_graph`, `catia_topology`
- Creo: `creo_psb_tokens`, `creo_compact_int`, `creo_short_form_float`,
  `creo_container_scan`, `creo_surface_rows`, `creo_curve_prototypes`,
  `creo_datum`, `creo_scalar`
- NX: `nx_parasolid`, `nx_geometry_points`, `nx_geometry_surfaces`,
  `nx_geometry_curves`, `nx_nurbs_surfaces`, `nx_nurbs_curves`, `nx_om`,
  `nx_topology`, `nx_deltas`, `nx_intersection`
- Inventor and shared containers: `inventor_codec`, `inventor_database`,
  `inventor_rse_meta`, `inventor_rse_records`, `inventor_property_set`,
  `inventor_protein_envelope`, `compound_snapshot`, `protein_decode`
- Rhino: `rhino_chunks`, `rhino_object_record`, `rhino_nurbs`,
  `rhino_mesh_buffer`, `rhino_brep`, `rhino_subd`, `rhino_cage`, `rhino_hatch`,
  `rhino_polyedge`
- FCStd: `fcstd_xml`, `fcstd_gui`, `fcstd_brep`, `fcstd_element_map`,
  `fcstd_auxiliary`
- IGES: `iges_cards`, `iges_global`, `iges_directory`, `iges_parameters` go
  through `cadmpeg_codec_iges::fuzz`
- Alibre: `alibre_sab` goes through `cadmpeg_codec_alibre::fuzz` over raw `SAB_DATA` bytes;
  `alibre_codec` runs detection, inspect and full decode through `AlibreCodec`. The
  `alibre_codec` seed is the committed CC0 specimen `corpus/alibre/cylinder.AD_PRT`.
- Creo View: `pvz_package` and `pvz_exact` go through `cadmpeg_codec_pvz::fuzz`
- eDrawings: `edrawings_package`, `edrawings_stream`, and `edrawings_model` go through
  `cadmpeg_codec_edrawings::fuzz`
- OpenUSD: `usd_layer` goes through `cadmpeg_codec_usd::fuzz`
- IronCAD: `ironcad_scene` goes through `cadmpeg_codec_ironcad::fuzz`
- SolidCraft: `solidcraft_source` goes through `cadmpeg_codec_solidcraft::fuzz`
  and the whole-codec inspect and decode paths

IR and STEP:

- `ir_from_json` parses a `CadIr` document.
- `ir_validate` parses and validates a `CadIr` document.
- `ir_diff` splits the input into two JSON documents and computes their
  structural diff.
- `ir_canonical_roundtrip` serializes parsed IR to canonical JSON and parses it
  again.
- `ir_validate_mutated` uses the first byte to select a semantic mutation,
  parses the remaining bytes as IR, and validates the result.
- `step_writer` parses IR and writes STEP with default options.
- `step_writer_custom` derives STEP header fields from an eight-byte prefix,
  then parses the remaining bytes as IR.
- `step_lexer` tokenizes arbitrary Part 21 bytes.
- `step_parser` parses arbitrary Part 21 exchange structures and resolves
  instance references.
- `step_reader` exercises public STEP inspection on arbitrary bytes.
- `step_decode` exercises public STEP semantic decoding on arbitrary bytes.
- `step_geometry_degenerate` parses IR and exercises STEP export with any
  degenerate geometry present in the document.
- `decode_pipeline_mutated` uses the first byte to mutate the remaining
  container bytes, then runs F3D, Inventor, FreeCAD, SolidWorks, CATIA, Creo,
  NX, Rhino, IGES, SAT, and STEP detection, inspection, and decoding.

Every harness treats a panic, abort, sanitizer finding, or libFuzzer timeout as
a failure. Parse and validation errors are expected results for malformed
input. Harnesses discard successful values and ordinary errors because their
contract is robustness, not input acceptance.

## Seed maintenance

Checked-in seeds live in one tree: `crates/cadmpeg-fuzz/seeds/<target>/`.
Generators resolve that tree (and the FCStd donated fixture) from
`CARGO_MANIFEST_DIR`, so the current working directory does not change the
output path.

Every file in the tree outside the seven generated `fcstd_*` directories is
written from literals in the source of the generators under `src/bin/`, or is a
hand-authored parser input in the same form. Those
files contain no bytes carved from CAD application output, vendor samples,
customer files, or other third-party CAD files. They are parser inputs, not
public CAD corpus files. JSON seeds, malformed inputs, empty inputs, and
truncated inputs are not CAD container files. The tree holds eight `fcstd_*`
directories. `generate_fcstd_seeds` fills seven of them from the donated CC0
fixture and from entries it reads out of that fixture; the eighth,
`fcstd_write`, is hand-authored and no generator writes it.
Public CAD fixtures enter the repository only through the
[corpus donation process](../../corpus/README.md).

Most of the checked-in tree is the output of seven generators, run from the
repository root in this order:

```sh
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_comprehensive_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_all_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_submodule_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_rhino_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_iges_seeds
cargo run --manifest-path crates/cadmpeg-fuzz/Cargo.toml --bin generate_fcstd_seeds
```

The order fixes the container targets that more than one generator writes.
`generate_fcstd_seeds` removes its seven directories before it writes, so it
must run after every generator that writes into them.
Running the sequence again writes the same bytes. `generate_fcstd_seeds`
rewrites those seven directories from the donated fixture and writes nothing
else.

The focused STEP, IGES, SAT, Creo View, `fcstd_write` and
`decode_pipeline_mutated` seeds are hand-authored: they were written or reduced
by hand and committed, and no generator writes them. The Creo View seeds are
the bytes of packages, members, and exact streams that the
`cadmpeg-codec-pvz` test support builds from the specification grammar.

`scripts/check-fuzz-seeds.py` builds the seven generators, runs that sequence
into a temporary tree outside the repository, and compares it with the
checked-in tree file by file. Every seed the run writes must match the
checked-in bytes; the hand-authored seeds are listed one by one in the script's
`AUTHORED` tuple, and the check fails when a listed seed is absent from the
tree, when a listed seed turns out to be generator output, and when a
checked-in seed is neither. It exits 1 and names every differing, missing, or
extra path. The `CADMPEG_FUZZ_SEED_ROOT` environment variable it sets redirects
`seed_dir` to that temporary tree; unset, the generators write
`crates/cadmpeg-fuzz/seeds`. The nightly fuzz smoke job runs the check.

Promoting a reduced crash artifact into `seeds/<target>/` adds a line to
`AUTHORED`.

`generate_all_seeds` writes container and IR seeds, then derives deterministic
truncation, byte-flip, and oversized-length mutants. `generate_submodule_seeds`
writes focused parser inputs, including CATIA catalog/graph/topology, Creo
datum/scalar, NX OM/deltas/intersection/topology, and Rhino
cage/hatch/polyedge. `generate_iges_seeds` writes valid IGES 5.3 point
and trimmed-sheet seeds for `iges_container`. `generate_all_seeds` writes
version-selecting IR seeds for `iges_writer`.

`generate_seeds` writes only the F3D container corpus.
`generate_comprehensive_seeds` leaves F3D unchanged and writes deeper
SolidWorks, CATIA, Creo, and NX container fixtures.

The generators overlap for some container targets. Later commands can replace
base files written by earlier commands, while target-specific files remain.
`generate_all_seeds` owns the IR seeds and creates mutations only from the
base files present when that binary runs. It appends:

- `.mut_trunc` for a 50 percent truncation.
- `.mut_flip` for one inverted byte at the midpoint.
- `.mut_lenmax` for four `0xff` bytes at the quarter-length offset.

Files shorter than 32 bytes do not receive generated mutations.

Seed generation overwrites files with matching names and may add deterministic
mutants. Review the resulting diff before keeping regenerated data.

## Adding or changing a harness

Place the harness in `fuzz_targets/` and add a matching `[[bin]]` entry to
`Cargo.toml` with `test`, `doc`, and `bench` disabled. A source file without a
manifest entry is not runnable through `cargo fuzz run`.

Keep the harness deterministic for a given byte sequence. Return early when an
input cannot reach the operation under test. Leave expected parse errors as
ordinary results. Put reusable structural inputs in
`crates/cadmpeg-fuzz/seeds/<target>/`; libFuzzer can mutate them into
malformed cases.

`cargo fuzz list --fuzz-dir crates/cadmpeg-fuzz` also prints the seed
generator binaries because this package declares them as bins. They are Cargo
utilities, not fuzz targets. The nightly smoke job skips bins that have no
matching `fuzz_targets/<name>.rs` file, continues after a failing target, loads
a dictionary when one exists, and caches `corpus/` between runs (capped at
1 GiB).

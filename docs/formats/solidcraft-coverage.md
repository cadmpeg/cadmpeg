# SolidCraft coverage

This page documents SolidCraft write coverage and verification. The file format is specified in [solidcraft.md](solidcraft.md); unresolved items are tracked in [solidcraft-open-items.md](solidcraft-open-items.md).

## Writing

The writer selects one of three paths depending on the target request and whether the source image remains unmodified:

- **Replay:** Decoding retains the full source image and records `document_local_sha256` for the neutral document. An inherited target or the source's own dialect writes the retained image byte for byte whenever the document still hashes to that digest across every readable dialect.
- **Patch:** A modified document patches the retained image. Only parameter expressions in matching `params` records may be edited; the writer proves nothing else changed by reverting each edited parameter's expression in a copy and checking its digest against the decode baseline. New parameters, non-`params` parameters, and all other edits are refused by name. Re-packed containers omit `cache/` (which belonged to the unedited document) and report dropped members as `solidcraft/cache.model-stale`; plain JSON remains indented JSON.
- **Generation:** A document without a retained source image, or with an explicit target differing from the source dialect, is generated from the neutral model alone as `solidcraft/57` (container by default, or plain JSON). The generator writes parameters and primitive features (box, cylinder, cone, sphere, torus) in ordinal order with dimensions as millimetre expressions and no `cache/` (SolidCraft evaluates history on open). Unsupported feature families, partial or rotated primitives, and geometry-only models without history are refused by name; unwritten arenas are reported in the export report.

The catalog lists `solidcraft:container-1-v57` and `solidcraft:json-v57`. `scripts/verify-solidcraft-cli.py` writes an edited design and a generated design, opens both in `solidcraft-cli` to rebuild from history, and compares bounding extents and volume.

The checked-in [`solidcraft-profile.json`](solidcraft-profile.json) is generated rather than edited by hand:

```sh
SOLIDCRAFT_CLI=<path to solidcraft-cli> cargo run -p cadmpeg-codec-solidcraft --bin solidcraft-profile -- \
  crates/cadmpeg-codec-solidcraft/tests/golden/fixtures docs/formats/solidcraft-profile.json
```

It records write assertions alongside the cumulative gates, so a passing writer is tracked even while L6–L8 gaps keep the ladder at L5.

# SolidCraft coverage

This page documents SolidCraft write coverage and verification. The file format is specified in [solidcraft.md](solidcraft.md); unresolved items are tracked in [solidcraft-open-items.md](solidcraft-open-items.md).

## Writing

The writer selects one of three paths depending on the target request and whether the source image remains unmodified:

- **Replay:** Decoding retains the full source image. An inherited target or the source's own dialect writes the retained image byte for byte whenever the document still has the content digest of its decode, across every readable dialect.
- **Patch:** A modified document patches the retained image. The patch writes parameter expressions in matching `params` records. The writer decodes the retained image again, gives that decode each changed expression with the design editor, and names every edit that the result does not hold. A document with such an edit is generated where its source is of format 87. Where the source is of an earlier format, or the generator refuses the document, the patched file is written and `export:edit.dropped` names each edit that it does not hold. Re-packed containers omit `cache/` (which belonged to the unedited document) and report dropped members as `solidcraft/cache.model-stale`; plain JSON remains indented JSON.
- **Generation:** A document without a retained source image, with an edit that the patch does not write, or with an explicit target differing from the source dialect, is generated from the neutral model alone as `solidcraft/87` (container by default, or plain JSON). The generator writes parameters and primitive features (box, cylinder, cone, sphere, torus) in ordinal order with dimensions as millimetre expressions and no `cache/` (SolidCraft evaluates history on open). It also writes sweeps, lofts, and coils in the fields that the decoder reads. A feature without a record freezes the history up to that feature as an imported body, and the features after it stay live. In an assembly it freezes the whole history of its component, and the other components stay live. `solidcraft/writer.history-step-fallback` names the feature. A Boolean operation whose target bodies did not read is such a feature. A fillet or chamfer whose edge set the source does not state whole is also such a feature. Where the design cannot be written so, each such feature is written with the edges that the source names, and `solidcraft/writer.selection-partial` names it. A design with a current state is refused where no stored state can take the place of the frozen features. A group takes the order in which its features read each other. A design that states no order or no evaluated result is written as its current bodies. A construction axis, point, or frame has no record: the writer leaves it out with `solidcraft/writer.datum-omitted`, and a feature that reads it has no record either. A relation to a sketch axis that has no record is left out with `solidcraft/writer.sketch-relation-omitted`, and the sketch keeps its solved geometry. A sketch curve that the source derives from model geometry is written as a fixed curve at its solved place, and `solidcraft/writer.sketch-curve-baked` names the links that are not written. A relation between fixed curves is left out, or is written as a driven dimension, with `solidcraft/writer.sketch-relation-omitted`. Of the sketch offsets that form a cycle, the writer leaves one out and reports it. Unwritten arenas are reported in the export report.

The catalog lists `solidcraft:container-1-v87` and `solidcraft:json-v87`. `scripts/verify-solidcraft-cli.py` writes an edited design and a generated design, opens both in `solidcraft-cli` to rebuild from history, and compares bounding extents and volume.

The checked-in [`solidcraft-profile.json`](solidcraft-profile.json) is generated rather than edited by hand:

```sh
SOLIDCRAFT_CLI=<path to solidcraft-cli> cargo run -p cadmpeg-codec-solidcraft --bin solidcraft-profile -- \
  crates/cadmpeg-codec-solidcraft/tests/golden/fixtures docs/formats/solidcraft-profile.json
```

It records write assertions alongside the cumulative gates, so a passing writer is tracked even while L6–L8 gaps keep the ladder at L5.

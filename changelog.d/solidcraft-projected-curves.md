### Changed

- SolidCraft export: a sketch with a projected, copied, intersected, silhouette, or offset model curve stays an editable sketch. The writer writes each such curve fixed at its solved place, and `writer.sketch-curve-baked` names the links that are not written. Before, it refused the sketch.
- SolidCraft export: in such a sketch, a constraint between fixed curves is left out and a dimension between them becomes a driven dimension, with `writer.sketch-relation-omitted`.

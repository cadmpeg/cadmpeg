### Highlights

- STEP output writes a scaled or mirrored assembly occurrence as a rigid
  placement of a deduplicated variant product definition whose bodies hold the
  placed image, across every schema. Scale and reflection propagate recursively
  to nested child occurrences, and appearance bindings, presentation layers,
  source attributes, and compatible PMI targets carry onto the variant.
- Procedural surfaces without a solved form (`linear_sweep`, `extrusion`,
  `axis_revolution`, `revolution`, `offset`, `parallel_offset`, and `subset`)
  now place their constructions directly under a scale or reflection instead of
  keeping a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`.

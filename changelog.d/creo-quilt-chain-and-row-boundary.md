### Fixed

- Creo: a curve row before a named field ends at `e1 f5 05 f6` without a final `e3`, so seam rows on the face boundary are no longer dropped.
- Creo: a `qlt_array` quilt's `first_geom_ptr` chain over `srf_array` rows keeps quilt faces native as a non-body component, so the remaining single body component admits as a solid.

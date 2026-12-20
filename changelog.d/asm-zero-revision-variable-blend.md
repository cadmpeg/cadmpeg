### Fixed

- Decode a `srfsrfblndsur` variable-radius blend surface whose serializer revision is `0`: the face carries its solved surface and the construction is a linear-radius blend. `corpus/alibre/varfillet_revolve.AD_PRT` measures the volume of its STEP export.
- Report `geometry.procedural-surface-fields-unprojected` when a revision-0 blend construction has native fields with no neutral projection.

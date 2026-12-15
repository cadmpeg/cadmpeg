### Added

- Decode the variable-radius fillet of an Alibre part as a variable radius with a station at each end of its edge chain, bound to the start and end radius parameters.

### Fixed

- Scale the edge parameters of a `straight` ACIS curve by the explicit parameter scale that follows its direction, so a curve whose scale is not 1 (the boundary of a variable-radius blend) meets its edge vertices.

### Added

- Read the feature history of an Alibre part with a sweep: the sweep maps to a design sweep with its profile sketch and its path sketches, and the attributes and the path condition that the history does not map are reported as `alibre/history.sweep-settings-unmapped`.
- Read a circular arc in an Alibre sketch, from the rational quadratic Bezier span that stores it, with its centre, radius, and end points. Any other curve of a sketch is reported by `alibre/history.sketch-geometry-unmapped`.
- Read the complex entity instances of the Alibre `STEP_DATA` stream.

### Fixed

- Keep the feature history of an Alibre part whose `STEP_DATA` holds a complex entity instance, which was dropped with `alibre/history.stream-unread`.

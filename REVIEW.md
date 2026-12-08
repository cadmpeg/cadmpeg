# Onshape helix

Implemented AXIS with START_POINT and pitch/turns, height/turns, or
pitch/height laws. The law retains the two driven values. The third value
follows from multiplication or division. The frame uses the axis direction,
oppositeDirection, and the radial start vector. Start points currently require
solved sketch points. The standalone feature stays native because the IR has
no standalone helix operation.

Added helical sweep projection for a path with one helix producer, a solid
profile, and no twist, scale, reverse path, or profile control. Other sweep
options retain the existing path.

SURFACE/CIRCLE axes, START_ANGLE, END_POINT, radius changes, round-up flags,
and oppositeOrigin are refused. Unread parameters retain ParameterUsage
accounting. Existing native operation losses carry refusal reasons.

Added synthetic refusal tests for axis and start forms. The requested full
matrix of decoded laws, direction, handedness, derived values, sweep paths,
and remaining refusals is not complete. No IR changes.

rustfmt completed. check-rust-policy.py started but did not complete during
this lane. The required codec test and clippy jobs queued in buildq; no test
or compile result is available. Compilation, the new refusal tests, selection
producer resolution, and handedness semantics require verification. The two
jobs were submitted in order but their execution order is not verified.

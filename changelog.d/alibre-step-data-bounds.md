### Fixed

- Alibre: escaped quotes in a `STEP_DATA` string and the partial records of a complex instance now count toward the string and parameter limits, so a malformed file is refused instead of growing without bound.

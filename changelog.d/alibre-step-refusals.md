### Changed

- Alibre: a refused `STEP_DATA` stream names the limit that it passes, or the place where it is cut off, with the instance and the byte.

### Added

- Alibre: the loss `alibre/history.reference-missing` names references to instances that `STEP_DATA` does not hold.

### Fixed

- Alibre: `DATA;` inside a string or a comment of the `STEP_DATA` header no longer opens the data section, and a comment that does not close is refused.

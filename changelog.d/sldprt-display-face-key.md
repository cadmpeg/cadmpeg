### Fixed

- Read a `DisplayLists` face table's face key at `M+0x64` under either value of the metadata Boolean word at `M+0x60`, so a display table of a document that stores `0` there states its B-rep face instead of losing its ownership.

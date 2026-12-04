# cadmpeg-registry

`cadmpeg-registry` supplies format detection, inspection, and dialect views
for library consumers.

## Versions

The wire version (`ir_version`) and the crate version move independently. A
crate release that adds to the wire inside one `ir_version` raises the crate's
minor version. Core report types `ContainerEntry`, `EntryStorage`, `VerbatimSize`,
`Admission`, `DialectMatch`, `DialectLayers`, `FormatIdentity`, `DecodeDepth`,
`ContentScope`, `ArenaClass`, and `DefaultSource` follow this wire rule. Match
exhaustive wire types with a wildcard arm and build them with a constructor where
one exists, or expect to update on such a release. Items hidden from the API
documentation are not covered by a version. Use all `cadmpeg-*` crates of one
release together.

Build `ResourceLimits` and `DecodePolicy` from `desktop()`, `service()`, or
`default()`, and `InspectOptions` from `default()`; assign fields afterwards.
For `ResourceLimits`, a literal with `..ResourceLimits::default()` also works.
A minor release may add a limit.

# Onshape split review

- Form a: decoded for explicit sheet, wire, face, edge, plane and sketch query classes, and for IDs of stated sketches. Tool retention leaves target bodies unchanged in these cases. Solid and unclassified tools with absent or false `keepTools` remain refused. The IR retains tools. No retention assumption is required for the admitted classes.
- Form b: decoded. `keepBothSides` false maps to `Kept::Side`; its flag is the inverse of `keepFront`. A missing `keepFront` refuses the one-side cut.
- Form c: decoded with `faceTargets`, `faceTools` and an explicit projection type. Target normals, sketch normals and selected directions map to `SplitMethod::Project`. Missing or unknown projection types remain refused.
- Parameters: active `useTrimmed` and `keepToolSurfaces` remain refused. PART projection controls remain refused. Unused parameters pass through `ParameterUsage`. Existing `split-delete-face.not-supported` and `history.parameter-not-projected` codes cover refusals and unread parameters. No new loss code or IR field was added.
- Specification: updated the split paragraph.
- Tests: added synthetic integration coverage for omitted retention, both kept sides, FACE projections and active control refusals. Extended the existing refusal expectation.

## Checks

- rustfmt: passed on the three changed Rust files.
- `git diff --check`: passed.
- `python3 scripts/check-rust-policy.py`: interrupted after it exceeded the lane's short local check limit; no result.
- Onshape crate tests: submitted through buildq; queued with 55 jobs ahead. No EXIT result.
- Onshape clippy, all targets with warnings denied: submitted through buildq after the test command; queued with 56 jobs ahead. No EXIT result.

## Remaining validation

Run the Rust policy check on a worker. Complete the crate tests and clippy. The queued commands have no result in this lane. Tool classes that have only opaque deterministic IDs remain unclassified; the reader refuses consumed tools in that form. FACE splits without a stored projection type remain refused because the projection default is unresolved.

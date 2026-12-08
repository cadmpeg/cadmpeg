# Changes

- Select directionOne for the first linear pattern run when present. Use direction only when directionOne is absent. Account the selected parameter.
- Checked reader/features.rs and reader/topology paths. They contain no separate linear pattern direction read.
- Confirmed that instanceFunction selects FEATURE seeds. fullFeaturePattern, skipInstances, and skippedInstances remain unread and receive history.parameter-not-projected through ParameterUsage::report. Skipping is not implemented.
- Added synthetic integration cases for directionOne, legacy direction, precedence with both parameters, and directionTwo with hasSecondDir. Each case checks the typed pattern, resolved directions, counts, and pitch values. Added loss assertions for true skipInstances, nonempty skippedInstances, and fullFeaturePattern.
- Updated the linear pattern parameter specification.

# Checks

- rustfmt --edition 2021 on both changed Rust files: passed.
- python3 scripts/check-rust-policy.py: passed (rust policy: ok).
- git diff --check: passed.
- buildq run cadmpeg /var/home/ray/builds/worktrees/cm-linpat -- cargo test -q -p cadmpeg-codec-onshape: queued, with 58 jobs ahead at submission. No test result is available.

# Remaining validation

Run the codec tests to completion, then run:
buildq run cadmpeg /var/home/ray/builds/worktrees/cm-linpat -- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings

Clippy was not submitted because the required test run has not exited. The lane rule requires completion without waiting for a build slot. All requested source, test, and specification changes are complete.

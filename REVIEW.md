# Onshape split review

The decoder keeps the PART split and reports `onshape/split.consumed-tool-retained` when absent or false `keepTools` consumes a selected sheet or wire body. The loss names the retained tool IDs. True `keepTools` has no consumption loss.

Plane and sketch tools are construction entities. Face and edge tools are subentity selections; their owning bodies remain. These classes have no consumption loss. IDs of stated sketches remain exempt from body consumption. Solid and unclassified consumed tools retain the existing refusal.

The IR has `DeleteBodies`, but `SplitMode::ByTools` leaves tools unchanged and has no consumption option. The decoder maps one source feature to one operation. This change uses the named loss instead of adding a timeline operation or changing the IR.

The specification states consumption by tool class and removes the IR side-flag sentence. Synthetic tests cover absent, false and true retention for sheet, wire, plane, sketch, face and edge queries. The existing kept-side assertion now follows the tagged `Kept::Side` schema through `value.side`.

## Checks

- rustfmt with edition 2021: passed on all four changed Rust files.
- `git diff --check`: passed.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/cm-split -- cargo test -q -p cadmpeg-codec-onshape`: final EXIT 0; 484 tests passed. The first run exited 101 with the prior kept-side field path and an overbroad assertion about all feature losses. The corrected test checks the consumption-loss contract.
- `buildq run cadmpeg /var/home/ray/builds/worktrees/cm-split -- cargo clippy -q -p cadmpeg-codec-onshape --all-targets -- -D warnings`: refused, exit 2. The queue policy requires public-code checks to run in draft PR CI. Clippy remains to run there.
- The requested light Rust policy job was also refused with exit 2. The permitted local fallback, `python3 scripts/check-rust-policy.py`, exited 0 and printed `rust policy: ok`. Its log is `.lane/rust-policy.log`.

No buildq job remains running. Changes are unstaged. No commit or push was made.

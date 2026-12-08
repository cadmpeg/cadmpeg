<!-- SPDX-License-Identifier: CC-BY-4.0 -->

Onshape helix review

The IR helix placement z axis gives the advance direction. The Hand enum
defines Right by the right-hand rule during advance. The Fusion helix
reader assigns Right when (major cross minor) dot pitch is positive.
CW viewed from the start along the advance axis therefore maps to Right;
CCW maps to Left. The specification states this rule. The mapping needs
no assumption loss. The IR types are unchanged.

The reader retains validated sweep producer dependencies when the
sketch-path reader refuses the selected path. The helical sweep projection
requires one preceding, active helix producer. Each query leaf must select
an edge from that producer. A compressed creation query tests this route.
A separate test selects sketch edges with a helix in the history and
requires the existing plain sweep.

The integration matrix covers pitch/turns, height/turns, and pitch/height;
each test checks the two stored values and the derived third value.
It crosses all three laws with both oppositeDirection values and CW/CCW.
It checks the profile selection, solid output, start point, radius, axial
origin, and advance direction. Refusal tests cover surface and circle
axes, angle starts, endpoint limits, endRadToggle, both round-up flags,
oppositeOrigin, and sweep twist along a helix.

The compile check found lifetime mismatches in design::project and its
project_design caller. Both functions now state the common source and
topology lifetime. The replacement check passed with exit 0 and no
warnings.

Checks:
- rustfmt --edition 2021: passed.
- cargo check -q -p cadmpeg-codec-onshape --tests through buildq: passed.
- First crate test run: 483 passed, 1 failed. The matrix exposed missing
  producer dependencies after sketch-path refusal. The reader now retains
  those dependencies.
- Crate test rerun through buildq: passed, 484 tests, job exit 0.
- Clippy with all targets and warnings denied: exit 101 for a wildcard
  import in the helix module. The import now names each dependency from its
  owning module. The rerun was refused with exit 2 by buildq's public-code
  CI policy.
- scripts/check-rust-policy.py through a buildq light job: refused with
  exit 2 by the same public-code CI policy; the checker did not run.
- git diff --check: passed.

Clippy after the import fix and the Rust policy check remain to be run.
Buildq now requires public-code checks in draft pull request CI. The lane
instructions reserve commit and push for the owner. No running job remains.
No IR type or wire version changed. No commit or push was made.

# Extrude start review

The supplied finalprobe binary emits the omitted arenas from main. The last stderr probe is the composed model. Private reads and projections ran inside non-cargo buildq jobs. Logs contain kinds, fields, counts, and loss codes.

Ordinal 199 is a solid New Body Extrude: profile-normal direction, one-sided blind extent, profile-plane start, and one selected sketch profile. Its extent, start, direction, solid flag, and operation equal the supplied prior decode. The model definition has no unresolved start or lost extent.

The main feature-local report charges `feature.swept-design-operand-omitted` for the profile selection, plus `export:arena.omitted`. The code path is `design_v11::swept::extrude` -> `design_v11::selections::profile` -> `planar`. `PlanarProfileRef::SketchProfiles` returns `Err("selected loops have no region nesting")`. The caller inserts an unread selection and retains the design feature as native when omissions remain. This design projection limit does not remove the probe's model definition. These decoder losses do not establish a downstream geometry failure.

The same-file stack29b dump succeeds. Its feature-local report charges `history.member-component-unstated` and `export:arena.omitted` for both ordinals. It emits no probe, and its CADIR omits model features. The exact old model definition therefore remains unavailable. The supplied prior decode agrees on ordinal 199's extent and start, but its relationship to stack29b is not established. A regression in that model definition is unproved. Exact comparison requires an omitted-arena probe in stack29b; this lane cannot build one because cargo is prohibited.

Ordinal 200 is a solid New Body Extrude with one selected sketch profile, profile-normal direction, one blind side, and a FromFace start. The Historical face selection contains one face. Its input topology contains three face identities, two edge identities, one planar face carrier, and one circular edge carrier. Its body-writer reference identifies a producing blind New Body Extrude with a profile-plane start.

The selected plane coincides with the producer's current resolved sketch plane and differs from its far cap. Along that normal, none of the two retained checkpoint centers matches the consumer's half-length displacement from the near cap. One matches that displacement from the far cap. The retained body thus requires the other cap. This proves a start-plane disagreement on main, but does not distinguish an incorrect slot from incorrect input-state geometry.

`project_extrude` calls `resolved_historical_face_group` before active-face resolution. `bind_extrude_start_planes` processes native starts only. Its fallback cannot change this historical selection. These features have no feature-local unresolved-start loss.

No format-proven repair follows. DR-1105 now records the cap conflict and input carrier counts. The paired-cap save remains necessary to distinguish reference interpretation from carrier placement. No Rust change, settled specification change, or synthetic test was added. No cargo command ran.

## Region projection review

The projection now derives nesting from the sketch boundary geometry. It reuses
the analytic boundary builders, intersection tests, strict containment tests,
and immediate containment child selection in design/geometry.rs. Circles use
center distance and radii. Line and circular arc chains use a separate endpoint join tolerance of
1e-9. Unsupported geometry, open chains, self intersections detected by the
boundary tests, touching boundaries, and ambiguous relations remain refused.

Each selected loop supplies the outer boundary. Its immediate containment
children supply holes. An inner loop selection supplies its own region.
The reader's resolve_profile_curve_regions conversion retains loops.outer()
as the SketchProfiles index and retains explicit holes as SketchRegions.
Thus the index identifies the outer boundary, rather than a depth parity.
The projection rule is in docs/formats/f3d.md. The architecture addition was
removed. The existing DR-1105 change remains.

Synthetic tests cover a sole circle, disjoint circles, concentric circles,
crossing and tangent circles, coincident circles, a closed square, and an open
line. The tests inspect selected region hole counts.

Cargo is restricted to GitHub CI. No cargo command ran. Staging, commit, push,
and CI execution are blocked by the lane rule that prohibits git metadata
writes. The changes remain unstaged.

The old finalprobe reports 22 affected features. The geometry kind counter
finds 11 features with circles only, 10 with only circle, line, and circular
arc kinds, and 1 with another kind. Ordinal 199 has two one-entity circular
loops. They are strictly nested. The selected index is 0.
The kind counts apply to all loops of each referenced sketch.


The closure count is 21 of 22 features: 11 with circles only and 10 with closed
line/arc loops, with circles where present. Closure uses endpoint separation
at most 1e-9. Twelve have exact endpoint closure. The remaining feature has
another curve kind. This count describes loop kinds and closure; it does not
assert that all 21 pass intersection and containment checks.

## Ordinal 199 retained-center review

The supplied downstream 29d result reports retained-body position mismatch for
ordinals 199 and 200. It reports no region-nesting refusal. The earlier
region-projection refusal above describes the older probe path.

A non-cargo private-file job used `.bins/finalprobe` with
`CADMPEG_F3D_PROBE=1`. It read the last composed-model probe and the design
sketch frame. The selected outer circle strictly contains the second circle.
The calculation subtracts the inner circle's area moment from the outer
circle's area moment. It maps the resulting region centroid through the
resolved sketch origin and axes, then adds half the positive blind extent
along the unit sketch normal. It compares that expected center with the
created body's retained `body_centers` entry. The post-feature state has one
center and the preceding feature has no center with that body slot. The probe
has no history body with this feature as `produced_by`; the comparison uses
the retained center property.

Retained minus expected: normal offset `0`; in-plane offset `zero`.
The opposite direction fails the center comparison. The unplaced local
profile center with half the extent also fails the comparison. Both checks
use equality tolerance; no private coordinates or dimensions leave the job.

Classification: (e), other. The decoded profile-plane start, positive extent,
and resolved sketch placement predict the retained center. This comparison
provides no evidence for a flipped direction, a missing or repeated start
offset, or an omitted sketch placement. It supplies no in-plane evidence for
a wrong profile region. Center agreement alone cannot establish the complete
body shape or locate the downstream retained-body comparison failure.

The cap disagreement of ordinal 200 is absent from this center comparison.
DR-1105 remains unchanged. No format-settled cause or decoder fix follows;
no Rust, synthetic test, or settled f3d.md change is required. The follow-up instruction requires COMMIT_MSG.txt after completion; it records
this investigation without a decoder-fix claim.

Validation: non-cargo buildq 1795969062.251080-4daf3388 passed the field-kind
inspection. Job 1795969274.908375-4d412b81 failed because the projection read
profiles from the design sketch rather than the probe sketch. Corrected job
1795969418.557713-103e2e29 passed the centroid and center comparison. Python
AST, shell syntax, source policy, and whitespace checks passed. No cargo
command ran. Targeted Rust tests, crate clippy, and the full suite remain
with GitHub CI after an owner push. The lane cannot write git metadata.
Remote EXIT traps and local cleanup remove `.bins/out*`.

Completion follow-up: source policy, codec facade (18 crates), Python AST,
shell syntax, artifact whitespace, and git diff checks passed. Local out-file
cleanup passed. GitHub CI submission, targeted Rust tests, and crate clippy
are blocked by the combined rules: this lane cannot write git metadata, and
cadmpeg cargo runs only in GitHub CI. No cargo job was queued. The requested
commit message records the completed investigation rather than the earlier
region-projection work.

## Stored face and carrier review

The selected-start group has one bounded-face member and three prefix
references. Two references have one face candidate each; one has one edge
candidate. The native member has no explicit resolved face slots. The
composed model nevertheless has one historical selected face. The scope's
preceding state has one match. Its transition inserts three faces and three
surfaces. Decoded transition rows contain two planes and one cylinder. The
planes map to distinct near-cap and far-cap face slots. The selected slot
maps to the near-cap row, as does its input topology carrier. The first
prefix reference has a face candidate whose number equals the far-cap slot.
No alternate-selector candidate lane is emitted for these references.

The supplied inspector extracted the nested entries. Each of the two archived
cap face payloads has one exact byte match. Both payloads have the fixed face
record length. Reads of their surface-reference fields do not equal the
stable surface slots in the decoded transition. The carrier lookup through
record revisions remains unresolved. Searches for plane-origin bytes find
both cap positions after conversion to stream units, but these searches do
not establish which surface record each stored face references.

Thus the decoded rows support a slot-selection error, but do not independently
exclude a carrier reconstruction error. The first reference's active candidate
number does not prove its historical target role. No binder change can follow
from that equality alone. DR-1105 now names the stored reference-to-revision
mapping and target-versus-support role as the remaining questions. No Rust,
synthetic test, or settled f3d.md change was made. The completion follow-up
requires COMMIT_MSG.txt for this investigation, including its unresolved
carrier mapping and the GitHub CI restriction.

Non-cargo private-file jobs completed the shape, entry, face-payload, and
surface-reference checks. Early checks used the supplied prior decode; all
carrier comparisons above use a fresh supplied-probe decode. An initial
plane-byte search omitted conversion to stream units; the corrected search
finds both caps. Source policy and codec facade checks passed. Cargo remains
restricted to GitHub CI. Git metadata writes remain prohibited. Temporary
out files are removed by each job's exit trap and by local cleanup.

Completion follow-up: all permitted local checks passed again: source policy,
codec facade, investigation Python AST, shell syntax, artifact whitespace,
and git diff --check. Out-file cleanup passed. The stored face-to-carrier
mapping remains unresolved. The open-item outcome is recorded. Push,
targeted Rust tests, and crate clippy remain blocked by the prohibition on
git metadata writes and the GitHub-CI-only Cargo rule. No Cargo command ran.
COMMIT_MSG.txt now records this investigation without a decoder-fix claim.

## DR-1105 controlled cap selection

The supplied probe decoded four local corpus files. The base has one Extrude
with a profile-plane start and no consuming Extrude. Each other decode has
one FromFace start, one selected-start group member, and a bounded-face
recipe with three prefix references in face, edge, face order.

The first reference names the requested cap. The second names its boundary
edge. The third names the cylindrical support. The existing candidate lane
selects the unreferenced opposite cap: near for the far-cap control and far
for the near-cap control. The edited far-cap control still selects near.
The input topology lists three faces but emits no face geometry for these
resolved active selections. The historical support contexts and transition
rows supply the planes: the first reference owns the far-cap plane in both
far-cap controls and the near-cap plane in the near-cap control.

Far versus near changes the first face-reference token and boundary-edge
token, plus the counted recipe program. The support-face reference remains.
Far versus edited far retains the prefix bytes, references, and program.
The producer state changes; the far-cap carrier plane changes with it. The
face-to-surface slots and their transition revision references retain their
relations. These are save-local revision references. The selected plane
error is a face-slot error, not a swapped surface carrier.

The binder now admits the first prefix face for an Extrude start when the
three references use selector 1 and one design reference, with unique face,
edge, and support candidates. It requires one complete preceding face
boundary containing the referenced edge and applies the withdrawal check.
It replaces the opposite-cap fallback with a historical face slot. Synthetic
unit coverage selects either face and refuses an absent boundary edge.
The specification states this rule; DR-1105 is removed from open items.

The supplied binary predates this source change. A rebuilt CLI must check
the selected start face, then run `cadmpeg measure INPUT --faces --kind plane`
and `cadmpeg measure OUTPUT --json`. Compare the selected cap carrier and
the consuming body's bounding box with the retained far-cap placement.
Run `cadmpeg check INPUT` and `cadmpeg diff INPUT OUTPUT --geometry` as well.
No rebuilt result is claimed here.

The non-cargo input-state check for ordinal 200 passed. The current selected
carrier is the near cap. The prefix rule has one matching preceding context
and one boundary-edge match; its carrier is the far cap. Thus the source rule
selects the required cap without changing either stored plane. Job
1795977316.944410-f1620058 exited 0. The rebuilt CLI measurement remains for
the owner after CI.

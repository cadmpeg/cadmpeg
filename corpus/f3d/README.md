# Autodesk Fusion fixtures

This directory contains CC0-1.0 test fixtures for Autodesk Fusion (`.f3d` and `.f3z`), following the donation rules in [`../README.md`](../README.md). Every file was authored from a new design in Autodesk Fusion `2704.1.53`, `2706.1.17`, or `2707.1.38` (noted per section). Unless stated otherwise, lengths are in millimetres (`mm`) and angles are in degrees (`°`).

Except where noted as UI-authored or manually saved, fixtures were built through the Fusion API, which recorded the body count, face count, surface area, volume, copy translations, occurrence transforms, or timeline state after each timeline operation.

## Assemblies, placements, and visibility

### F30 inserted-part placements

Authored in Fusion `2706.1.17` (CAD Fixture Recipes). `Owner B` is nested inside `Owner A`. Each owner contains one insertion of a shared L-part whose local bounding box is `(0, 0, 0)..(40, 20, 10) mm` with volume `5000 mm³`. Both owners are ungrounded.

| File | Description |
| --- | --- |
| `F30a.f3z` | Baseline assembly saved without Capture Position |
| `F30b.f3z` | `F30a.f3z` with `Owner A` translated by `(20, 30, 50) mm` and Capture Position selected |

### Occurrence placements

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Every occurrence is a child of the root component, except `B:1` in the files that move it into `Outer`, and the occurrences that a row places in `Outer`. The API read back each occurrence's `transform2`, name, and component, along with each body's world bounding box.

| File | Description |
| --- | --- |
| `occurrence_moved_uncaptured.f3d` | Component `A` (`20 × 10 × 5 mm` box at identity, `A:1`) and component `B` (`10 mm` cube); `transform2` moves `B:1` after creation to origin `(30, 15, 5) mm`, X axis `(0, 1, 0)`, Y axis `(−1, 0, 0)`; position is pending and not captured |
| `occurrence_moved_captured.f3d` | Same move as `occurrence_moved_uncaptured.f3d`, followed by Capture Position adding timeline item `Position1` |
| `occurrence_moved_second_instance.f3d` | Same pending uncaptured move of `B:1`, plus a second occurrence `B:2` added while `B:1` is pending and set to origin `(−20, 0, 0) mm` with identity rotation (not captured) |
| `occurrence_moved_into_component.f3d` | `A:1` (`20 × 10 × 5 mm` box) and `B:1` (`10 mm` cube) at identity and empty `Outer:1` at `(0, 80, 0) mm`; `B:1` moved to `(30, 15, 5) mm` and captured, moved to `(30, 15, 12) mm` without a capture, then moved into `Outer`, which discards the pending move; `Outer:1` then moved to `(0, 80, 40) mm` and captured. World origin of `B:1`: `(30, 15, 45) mm` |
| `occurrence_moved_into_component_group.f3d` | Same components; `B:1` moved to `(30, 15, 5) mm` without a capture, then moved into `Outer`, which discards the pending move; rigid group of `A:1` and `B:1`; `Outer:1` then moved to `(0, 80, 40) mm` and captured. World origin of `B:1`: `(0, 0, 0) mm` |
| `occurrence_nested_copy_moved.f3d` | `Outer:1` at `(100, 0, 0) mm`, turned by 90 degrees about Z, holds `Leaf:1` (`8 × 6 × 4 mm` box) at local `(0, 0, 7) mm` and `Leaf (1):1`, an independent copy of the component; the copy is captured at world `(70, 5, 0) mm` and then moved to `(70, 5, 9) mm` without a capture |
| `occurrence_creation_placements.f3d` | `PCB:1` (`30 × 20 × 1.6 mm` board at identity) plus `R1:1`, `C1:1`, and `U1:1` placed at `(5, 5, 1.6)`, `(12, 5, 1.6)`, and `(20, 10, 1.6) mm` with identity rotation set at creation (no move, capture, or joint) |
| `occurrence_component_renamed.f3d` | Same assembly as `occurrence_creation_placements.f3d` with component `R1` renamed to `renamed_part`; the browser displays its occurrence as `renamed_part:1` |

### Grounded occurrences

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` is a `40 × 30 × 10 mm` box with occurrence `A:1` at identity; component `B` is a `10 mm` cube with occurrence `B:1` at `(50, 0, 0) mm`. The API read back `isGroundToParent` and `isGrounded` of each occurrence.

| File | Description |
| --- | --- |
| `occurrence_ground_default.f3d` | `A:1` is grounded to its parent and `B:1` is not, as Fusion creates them |
| `occurrence_ground_first_off.f3d` | `isGroundToParent` of `A:1` turned off; neither occurrence is grounded |
| `occurrence_ground_second_on.f3d` | `isGroundToParent` of `B:1` turned on; both occurrences are grounded to their parent |
| `occurrence_ground_pinned.f3d` | `isGrounded` of `A:1` turned on, which adds the timeline item `Pin1`; `isGroundToParent` as in `occurrence_ground_default.f3d` |
| `occurrence_ground_pin_suppressed.f3d` | `isGroundToParent` of both occurrences turned off, `isGrounded` of `B:1` turned on, and its timeline item `Pin1` suppressed; the API reads `isGrounded` false |
| `occurrence_ground_pin_nested.f3d` | `A:1`, and component `S` with `S:1` at `(0, 60, 0) mm` that holds `P:1` and `Q:1`. `A:1` and `P:1` are pinned, `Q:1` is grounded to its parent, and a rigid as-built joint connects `P:1` to `Q:1`. A rigid joint that needs `S:1` to move by `30 mm` fails with a conflict |

### Assembly constraints

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` is a `40 × 30 × 10 mm` box with occurrence `A:1` at identity; component `B` is a `10 mm` cube with occurrence `B:1` at `(50, 0, 0) mm`. One constraint relates the bottom face of `B:1`, picked first, to the top face of `A:1`. The API read back the parameter of the constraint and the solved occurrence transforms.

| File | Description |
| --- | --- |
| `assembly_constraint_angle.f3d` | Angle of `0 deg`; the outward normals of the faces are opposed and no occurrence moves |
| `assembly_constraint_mate_offset.f3d` | Offset of `5 mm`; `B:1` moves to `(0, 0, 15) mm` |

### Rigid as-built joint and rigid group

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` is a `40 × 30 × 10 mm` box with occurrence `A:1` at identity; component `B` is a `10 mm` cube with occurrence `B:1` at `(50, 0, 0) mm`. The API read back the joint, the group, and its members.

| File | Description |
| --- | --- |
| `as_built_rigid_joint.f3d` | Rigid as-built joint between `B:1` and `A:1` |
| `rigid_group_pair.f3d` | Rigid group of `A:1` and `B:1` |

### Motion links

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` is a `40 × 30 × 10 mm` box; component `B` is a `10 mm` cube with the occurrences `B:1` and `B:2`. The revolute joint `Revolute 1` connects `B:1` to `A:1`, and an as-built joint connects `B:2` to `A:1`. A motion link couples the two joints. The API read back the two joints, the two values and `isReversed`.

| File | Description |
| --- | --- |
| `motion_link_reversed.f3d` | The as-built joint is revolute; `30°` are linked to `60°`, and `isReversed` is true |
| `motion_link_revolute_slider.f3d` | The as-built joint is a slider; `30°` are linked to `5 mm`, and `isReversed` is false |

### Joint limits with an offset

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` is a `40 × 30 × 10 mm` box, and component `B` is a `10 mm` cube. One joint connects the bottom face of `B` to the top face of `A`. It has an offset on its free axis and two limits, is driven away from the offset position, and the position is captured.

| File | Description |
| --- | --- |
| `joint_revolute_angle_offset_limits.f3d` | Revolute joint about z: angle offset `20°`, limits `-30°` to `60°`, driven to `25°` |
| `joint_slider_offset_limits.f3d` | Slider along z: Z offset `5 mm`, limits `-5 mm` to `15 mm`, driven to `6 mm` |

### Joint to the origin of its component

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. The root places component `Sub` once, turned by 90° about Z, with its origin at `(50, 20, 10) mm`. `Sub` holds the parts `A` and `B`, and the root also places the part `C`. The API read back the owner of the joint, its occurrences, and its two origins.

| File | Description |
| --- | --- |
| `joint_to_component_origin.f3d` | Rigid joint of `Sub` between `Sub:1+A:1` and the origin of `Sub`, which Fusion reads at `(50, 20, 10) mm` |

### Component mirror after the removal of a nested component

Built through the Fusion API in Fusion `2706.1.17` (`mirror_component_origin_plane.f3d`). Component `A` holds a `40 × 30 × 10 mm` box. Component `B` holds a `10 mm` cube, and its occurrence lies at `x = 50 mm`. A component mirror of `B:1` across the YZ origin plane follows.

Built through the Fusion API in Fusion `2706.1.17` (`mirror_component_with_removed_child.f3d`). Component `Outer` (`20 × 10 × 5 mm` box) holds `Inner` (`6 mm` cube) and `Inner2` (`4 mm` cube). `Inner` is added to the root as `Inner:2`, and `Inner:1` is removed from `Outer`. A component mirror of `Outer:1` across `x = 50 mm` follows.

| Occurrence in Fusion | Volume (mm³) |
| --- | ---: |
| `Outer:1` | `1000` |
| `Outer:1+Inner2:1` | `64` |
| `Inner:2` | `216` |
| `Outer(Mirror):1` | `1000` |
| `Outer(Mirror):1+Inner2(Mirror):1` | `64` |

### Hidden part in linked design

`hidden_part_in_linked_design.f3z` inserts a linked sub-assembly of three `20 mm` cube components (`a`, `b`, and `c`) into the root twice: once at the origin, where `b` is hidden from the root's browser inside that insertion, and once at `x = 100 mm` with nothing hidden. A linked single-part design is also inserted twice, at `y = −60 mm` and at `(50, −60) mm`, with the second insertion hidden whole. Fusion displays the first sub-assembly with `a` and `c` only, the second with `a`, `b`, and `c`, and the first single part.

## Sketches and timeline state

### Profile regions

Built through the Fusion API in Fusion `2704.1.53`; `region_ellipse.f3d`, `region_loop_added_later.f3d`, `region_overlapping_lines.f3d`, `region_three_of_four_cells.f3d`, `region_two_holes_joined_by_line.f3d`, and `region_two_sketches.f3d` in `2706.1.17`. Each file extrudes a nested sketch profile-region selection.

| File | Description | API measurements |
| --- | --- | --- |
| `region_A.f3d` | One selected region consisting of one face of the sketch arrangement | `40.0 mm³` |
| `region_B.f3d` | One selected region consisting of two arrangement faces | `80.0 mm³` |
| `region_C.f3d` | One selected region with a hole | `543.4513 mm³` |
| `region_D.f3d` | Two separate selected regions | `40.0 mm³` |
| `region_ellipse.f3d` | `5 mm` Extrude of a whole ellipse with radii of `10 mm` and `5 mm` | `785.3982 mm³`, `3 faces` |
| `region_loop_added_later.f3d` | `5 mm` Extrude of a `20 × 10 mm` rectangle without a circle of radius `2 mm`; the Sketch then gained a concentric circle of radius `3 mm`. Fusion lists the regions outside and inside the later circle (`171.7257` and `15.708 mm²`) as the profiles | `937.1681 mm³`, `7 faces` |
| `region_overlapping_lines.f3d` | `5 mm` Extrude of both parts (`80` and `120 mm²`) of a `20 × 10 mm` rectangle that a line at `x = 8 mm` divides. Two more lines run along its bottom side, from `x = 0` to `12 mm` and from `x = 20` to `8 mm` | `1000.0 mm³`, `6 faces` |
| `region_three_of_four_cells.f3d` | `5 mm` Extrude of three of the four `10 × 10 mm` cells of one Sketch | `1500.0 mm³`, `8 faces` |
| `region_two_holes_joined_by_line.f3d` | `5 mm` Extrude of a `40 × 20 mm` rectangle without two `15 × 14 mm` rectangles (`380 mm²`); a line joins the two inner rectangles | `1900.0 mm³`, `14 faces` |
| `region_two_sketches.f3d` | `5 mm` New Body Extrude of one `10 × 10 mm` square of each of two Sketches on the XY plane | two bodies of `500.0 mm³`, `6 faces` each |
| `strip_cut.f3d` | Cut whose single Sketch-profile operand selects 3 of 5 profiles (`3.0`, `14.61354`, and `2.0 mm²`), followed by a rectangular pattern of the cut | `Extrude1`: `990 mm³`, `6 faces`; cut: `975.38646 mm³`, `10 faces`; pattern: `898.882541 mm³`, `30 faces` |

### Extrude of a face and a sketch region

Built through the Fusion API in Fusion `2706.1.17` (`extrude_face_and_region.f3d`). `Extrude1` makes a `40 × 30 × 10 mm` box. Sketch `U` on the top face of the box holds a circle of radius `5 mm` at `(60, 15) mm`. `Extrude2` is a New Body Extrude by `5 mm` whose profile is the top face and the circle. Fusion reports three bodies: the box of `12000 mm³`, `6000 mm³` over the face, and `392.6991 mm³` over the circle.

### Timeline state

Built through the Fusion API in Fusion `2706.1.17` with the root component active. `Sketch1` and `Extrude1` create box `T` at `x, y = −20..20 mm`, `z = 0..10 mm`. `Sketch2` and `Extrude2` create box `B` at `x, y = −10..10 mm`, `z = 0..20 mm`. `Combine1` joins tool `B` to target `T`. `Fillet1` rounds the four outer top edges of `T` by `2 mm`, and `Fillet2` rounds the four top edges of `B`. The API recorded `isSuppressed`, `isRolledBack`, and the saved marker position.

| File | Marker | Item states |
| --- | --- | --- |
| `timeline_rolled_after_edit.f3d` | 4 of 6 | `Combine1` and `Fillet1` are rolled back; `Extrude1` was edited from `10 mm` to `12 mm` while rolled back |
| `timeline_suppressed_rolled.f3d` | 4 of 6 | `Combine1` is rolled back; `Fillet1` is suppressed and rolled back |
| `timeline_combine_suppressed.f3d` | 6 of 7 | `Combine1` is suppressed, `Fillet1` is active, and `Fillet2` is suppressed and rolled back |
| `timeline_marker_after_occurrence.f3d` | 3 of 5 | Timeline contains `Sketch1`, `Extrude1`, an occurrence of a new empty component, `Sketch2`, and `Extrude2`, with the marker directly after the occurrence |
| `timeline_position_rolled_back.f3d` | 6 of 7 | Components `A` and `B` hold one box each; the captured position `Position1` of the moved `B` is rolled back |
| `timeline_position_suppressed.f3d` | 7 of 7 | The same design with `Position1` suppressed |
| `component_step_suppressed_nested.f3d` | 9 of 9 | Component `A` holds a box, component `B` a cube at `(50, 0, 0) mm`, and component `D` in `B` a cube; the item that creates `B` is suppressed. The API lists occurrence `A:1` and its body alone, and reports every later item suppressed |
| `component_mirror_suppressed.f3d` | 7 of 7 | Components `A` and `B` and their mirror about the `YZ` plane; the mirror item is suppressed. The API lists occurrences `A:1` and `B:1` with their bodies |
| `component_step_rolled_back.f3d` | 3 of 6 | Components `A` and `B`; the marker stands before the item that creates `B`. The API lists occurrence `A:1` and its body alone |
| `component_cut_paste_rolled_back.f3d` | 5 of 6 | Component `A` holds a `40 × 30 × 10 mm` box, and the empty component `X` stands at `(100, 0, 0) mm`; the item that cuts and pastes `A:1` into `X:1` is rolled back. The API lists occurrences `A:1` at the origin and `X:1`, both in the root |
| `component_and_cut_paste_rolled_back.f3d` | 3 of 8 | The same design with a `10 mm` cube in `X`; the marker stands before the item that creates `X`. The API lists occurrence `A:1` at the origin of the root and its body alone |
| `timeline_group_suppressed.f3d` | — | `Sketch3` and `Extrude3` cut a `5 mm` hole at `(15, 15) mm` through `T` inside suppressed timeline group `HoleGroup`; the API reports both items suppressed |

## Extrude fixtures

### Join participant bodies

Built through the Fusion API in Fusion `2706.1.17` to test a Join whose participant bodies include a separate New Body. The plate is `50 × 20 × 4 mm`, the New Body block standing on the plate's top face is `5 × 5 × 5 mm`, and the Join boss (`Extrude3`) sitting on the plate and overlapping the block is `6 × 3 × 3 mm`. The API read the bodies at the end of the timeline.

| File | Setup | Bodies | Volume (mm³) | Faces | API notes |
| --- | --- | ---: | --- | ---: | --- |
| `join_absorbs_new_body_base.f3d` | Plate and block only | 2 | `4000`, `125` | — | Baseline before Join |
| `join_absorbs_new_body.f3d` | Base design plus Join with default participant bodies | 1 | `4161` | 15 | `Extrude2.bodies` is empty |
| `join_absorbs_new_body_control.f3d` | Join with participant bodies set to the plate only | 2 | `4054` (plate), `125` (block) | — | Block stays separate |
| `join_absorbs_new_body_mirror.f3d` | `join_absorbs_new_body.f3d` plus feature Mirror of `Extrude2` and `Extrude3` across `x = 25 mm` | 1 | `4322` | 24 | `Mirror1.bodies` is the plate |

### One-sided Extrude distance sign

Built through the Fusion API in Fusion `2706.1.17`. `Extrude1` creates a `20 × 20 × 10 mm` box from `z = 0..10 mm`. `Sketch2` contains a radius-`3 mm` circle at `(10, 10) mm` with sketch normal `+Z`. `Extrude2` cuts that circle with a one-sided distance and the box as its participant body. The API folds `NegativeExtentDirection` into the distance expression as `-( expr )`. A cut that removes material leaves `3830.354 mm³`; a cut that misses produces the warning `"No target body"` and leaves `4000 mm³`.

| File | `Sketch2` plane | Expression | Value | Removed |
| --- | --- | --- | --- | --- |
| `extrude_sign_top_neg.f3d` | Top face, `z = 10` | `-6 mm` | `−6 mm` | `z = 4..10 mm` |
| `extrude_sign_top_neg_reversed.f3d` | Top face, `z = 10` | `-( -6 mm )` | `+6 mm` | Nothing |
| `extrude_sign_top_pos.f3d` | Top face, `z = 10` | `6 mm` | `+6 mm` | Nothing |
| `extrude_sign_top_pos_reversed.f3d` | Top face, `z = 10` | `-( 6 mm )` | `−6 mm` | `z = 4..10 mm` |
| `extrude_sign_bottom_neg.f3d` | Root `XY`, `z = 0` | `-6 mm` | `−6 mm` | Nothing |
| `extrude_sign_bottom_neg_reversed.f3d` | Root `XY`, `z = 0` | `-( -6 mm )` | `+6 mm` | `z = 0..6 mm` |
| `extrude_sign_bottom_pos.f3d` | Root `XY`, `z = 0` | `6 mm` | `+6 mm` | `z = 0..6 mm` |
| `extrude_sign_bottom_pos_reversed.f3d` | Root `XY`, `z = 0` | `-( 6 mm )` | `−6 mm` | Nothing |
| `extrude_sign_user_parameter.f3d` | Top face, `z = 10` | `neg`, user parameter `neg = -6 mm` | `−6 mm` | `z = 4..10 mm` |

### Extrude to a cylinder face

Built through the Fusion API in Fusion `2706.1.17`. `extrude_to_cylinder_face.f3d` extrudes a `6 × 10 mm` rectangle from `z = 20 mm` down to the side face of a radius-`10 mm` cylinder about the line `x = 20`, `z = 0`, as a new body of `609.1256 mm³`. Its cylinder-face end carries two equal generic-tag attributes.

`extrude_to_cylinder_far_side.f3d` extrudes an `8 × 8 mm` square about the origin from `z = 30 mm` down to the side face of a radius-`10 mm` cylinder about the X axis, as a new body, with `isMinimumSolution` off. The profile meets the cylinder twice, and the new body ends at its far side: it spans `z = −10..30 mm` and has `2000.0575 mm³`.

### Extrude by a distance and to a face

Built through the Fusion API in Fusion `2706.1.17`. `extrude_distance_then_face.f3d` holds a `40 × 30 × 10 mm` block from `z = 0..10 mm` and a two-sided New Body Extrude of a `10 × 10 mm` rectangle on its top face. Side one travels `3 mm` along `+Z`, and side two ends at the bottom face of the block. The new body spans `z = 0..13 mm` and has `1300 mm³`.

### Extrude of a Sketch text

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. One Sketch on the XY plane holds the texts `AB` and `CD` in Arial, `10 mm` high, left and top aligned in frames of `40 × 14 mm` whose lower left corners are at `(0, 0)` and `(0, 30) mm`. The Extrude picks the text `CD` alone, `3 mm` along `+Z` as New Body, and gives one body for each letter, `87.3640` and `108.4667 mm³`.

| File | Flips of both texts | `C` spans in x | `D` spans in x |
| --- | --- | --- | --- |
| `extrude_one_of_two_texts.f3d` | none | `0..8.8404 mm` | `10.4707..18.7381 mm` |
| `extrude_flipped_text.f3d` | horizontal and vertical | `9.8977..18.7381 mm` | `0..8.2674 mm` |
| `extrude_horizontally_flipped_text.f3d` | horizontal | `9.8977..18.7381 mm` | `0..8.2674 mm` |
| `extrude_vertically_flipped_text.f3d` | vertical | `0..8.8404 mm` | `10.4707..18.7381 mm` |

### Extrude to a face of another component

Built through the Fusion API in Fusion `2706.1.17`. In `extrude_to_moved_component.f3d`, component `A` holds a `40 × 30 × 10 mm` box and stands `7 mm` above the root component by a captured position. Component `B` holds a one-sided New Body Extrude of a `20 × 15 mm` rectangle on its `XY` plane that ends at the bottom face of the box. The new body spans `z = 0..7 mm` and has `2100 mm³`. A later Hole cuts the box in `A`.

### Extrude of a root Sketch in a component that moves

Built through the Fusion API in Fusion `2706.1.17`. Component `B` holds a `10 mm` box, and an Extrude in `B` cuts a rectangle of a Sketch of the root component `5 mm` deep. In `extrude_root_sketch_nested_moved.f3d`, `B` stands in component `S`, which is turned `90°` about `Z` and moves after the cut. The pocket spans `x = 2..6 mm` and `y = 1..4 mm` in `B`. In `extrude_root_sketch_pasted_moved.f3d`, `B` is pasted into component `A` after the cut, and `A` then turns and moves. The pocket spans `x = 2..6 mm` and `y = 2..6 mm` in `B`.

### Extrude of a redefined Sketch

Built through the Fusion API in Fusion `2706.1.17`. In `extrude_sketch_redefined.f3d`, an Extrude makes a `10 mm` rod from a radius-`5 mm` circle on the `XY` plane. The Sketch is then redefined onto a construction plane with normal `−Z`, without a new pick of the profile. The rod spans `z = −10..0 mm` and has `785.398 mm³`.

### Tapered Cuts

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. `Extrude1` creates a `40 × 30 × 10 mm` block from `z = 0..10 mm`. Sketch `T` contains a radius-`4 mm` circle at `(20, 15) mm`. `Extrude2` cuts that circle through all of the block with a taper angle. The API read the edges and the volume at the end of the timeline.

| File | Sketch plane | Extent and taper angles | Hole radius at `z = 0` | Hole radius at `z = 10` | Volume (mm³) |
| --- | --- | --- | ---: | ---: | ---: |
| `extrude_cut_taper_one_sided.f3d` | Top face, `z = 10` | One-sided, `−Z`, `5°` | `4.875 mm` | `4 mm` | `11379.388` |
| `extrude_cut_taper_two_sided.f3d` | `XY` offset by `5 mm` | Two-sided: side one `+Z` `5°`, side two `−Z` `−5°` | `3.563 mm` | `4.437 mm` | `11495.341` |

### Cuts through all with a distance on side two

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. `Extrude1` creates a `40 × 30 × 10 mm` block from `z = 0..10 mm`. Sketch `T` on a plane at `z = 5 mm` with normal `+Z` contains a square over `x = 15..25`, `y = 10..20 mm`. `Extrude2` is a two-sided Cut of that square: side one goes through all, and side two has a distance.

| File | Side one | Distance of side two | Removed | Volume (mm³) |
| --- | --- | ---: | --- | ---: |
| `extrude_cut_all_then_distance_neg.f3d` | `+Z` | `−2 mm` | `z = 7..10 mm` | `11700` |
| `extrude_cut_all_then_distance_reversed.f3d` | `−Z` | `2 mm` | `z = 0..3 mm` | `11700` |

### Extrudes From Object and To Object

Built through the Fusion API in Fusion `2706.1.17`. The bodies were read at the end of the timeline.

| File | Extrude | Result |
| --- | --- | --- |
| `extrude_to_plane_below_plus2.f3d` | Radius-`4 mm` circle on `XY`, new body, to a construction plane at `z = −12 mm` with normal `+Z`, offset `2 mm` | Body over `z = −10..0 mm` |
| `extrude_to_vertex_behind_start.f3d` | `10 × 10 mm` square at `z = 25 mm`, new body, to the vertex `(0, 0, 10) mm` of a box, no offset | Body over `z = 10..25 mm` |
| `extrude_to_face_plus2.f3d` | `10 × 10 mm` square at `z = −10 mm`, new body, to the bottom face of a box at `z = 0`, offset `2 mm` | Body over `z = −10..−2 mm` |
| `extrude_from_inclined_face_plus2.f3d` | `10 × 10 mm` square on `XY` over `x = 10..20 mm`, new body, `6 mm` from the `45°` face `z = x`, start offset `2 mm` | Body over `z = 12.828..28.828 mm`, `600 mm³` |
| `extrude_to_inclined_face_plus2.f3d` | `10 × 10 mm` square at `z = 40 mm` over `x = 10..20 mm`, new body, down to the `45°` face `z = x`, offset `2 mm` | Body over `z = 12.828..40 mm`, `2217.1573 mm³` |

### Extrude to a face behind its sketch

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. `Extrude1` creates a `40 × 30 × 10 mm` block from `z = 0..10 mm`. Sketch `T` on the top face contains a square over `x = 15..25`, `y = 10..20 mm`, with normal `+Z`. `Extrude2` is a one-sided Cut of that square with an object as its extent.

| File | Target object | Removed |
| --- | --- | --- |
| `extrude_cut_to_bottom_face.f3d` | Bottom face, `z = 0`, offset `0 mm` | `z = 0..10 mm` |

### Operations on several components

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` holds a `40 × 30 × 10 mm` box at the root origin. Component `B` holds a `20 × 10 × 10 mm` box and is turned by `+90°` about `Z` and placed at `(70, 0, 0) mm`. In `extrude_cut_three_components.f3d`, component `C` holds a `10 × 10 × 10 mm` box and is placed at `(80, 0, 0) mm`, and `Extrude2` cuts the rectangle `x = 30..85`, `y = 2..6 mm` of a root Sketch from `z = 0` to `5 mm` out of the three boxes. In `fillet_two_components.f3d`, `Fillet1` rounds the vertical edges at `(40, 30)` and `(70, 20) mm` with radius `2 mm`. Each operation is one timeline item, and each component has its own feature with its own parameters.

| File | Body | Volume (mm³) | Faces | Parameters of the feature |
| --- | --- | ---: | ---: | --- |
| `extrude_cut_three_components.f3d` | `ABox` | `11800` | 10 | `d7`, `d8` |
| `extrude_cut_three_components.f3d` | `BBox` | `1800` | 10 | `d9`, `d10` |
| `extrude_cut_three_components.f3d` | `CBox` | `900` | 10 | `d11`, `d12` |
| `fillet_two_components.f3d` | `ABox` | `11991.415927` | 7 | `d5`, `d6` |
| `fillet_two_components.f3d` | `BBox` | `1991.415927` | 7 | `d7`, `d8` |

### Extrude to construction planes

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Sketch `T` on the root `XY` plane contains a radius-`4 mm` circle at the origin, with normal `+Z`. `EXT` extrudes it as a new body to construction planes parallel to `XY`, with offset `0 mm`.

| File | Side one | Side two | Body |
| --- | --- | --- | --- |
| `extrude_to_plane_above_reversed.f3d` | Plane at `z = 12`, direction hint `−Z` | None | `z = 0..12 mm` |
| `extrude_two_targets_swapped.f3d` | Plane at `z = −7` | Plane at `z = 12` | `z = −7..12 mm` |

### Extrude from a construction plane with an offset

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Sketch `S` on the root `XY` plane contains a `10 × 10 mm` square with normal `+Z`. `Ext` extrudes it as a new body from a construction plane at `z = 5`, with start offset `2 mm`.

| File | Normal of the start plane | Extent | Body |
| --- | --- | --- | --- |
| `extrude_from_plane_to_plane_below.f3d` | `+Z` | To the plane at `z = −10` | `z = −10..7 mm` |
| `extrude_from_flipped_plane_reversed.f3d` | `−Z` | Distance `−6 mm` | `z = −3..3 mm` |

### Extrude of a face where two bodies touch

Built through the Fusion API in Fusion `2706.1.17`. A `20 × 20 × 10 mm` box is split by a plane at `z = 5 mm` into a lower and an upper body of `2000 mm³` each. The face of each body at `z = 5` has the same outline. One New Body Extrude takes one of these faces as its profile, with a one-sided distance of `3 mm` in the negative direction. The API states the body and the outward normal of the profile face just before the Extrude. The new body has `1200 mm³`.

| File | Profile face | Outward normal | Expression | New body |
| --- | --- | --- | --- | --- |
| `extrude_face_low_neg.f3d` | Lower, `z = 5` | `+Z` | `-( 3 mm )` | `z = 2..5 mm` |
| `extrude_face_up_neg.f3d` | Upper, `z = 5` | `−Z` | `-( 3 mm )` | `z = 5..8 mm` |

### Thin Extrudes

Built through the Fusion API in Fusion `2706.1.17`, with bodies read at the end of the timeline.

#### Slot profile

`Sketch1` on the `XY` plane contains a slot centered at the origin, `10 × 4 mm` overall: arcs of radius `2 mm` centered at `(±3, 0) mm` and lines at `y = ±2 mm`. One New Body Extrude starts at the profile plane. For this profile, wall location `Side1` lies inside the slot and `Side2` lies outside it.

| File | Extent and wall options | Volume (mm³) | Faces |
| --- | --- | ---: | ---: |
| `thin_extrude_inside.f3d` | One-sided, `+Z` `5 mm`, wall `1 mm` at `Side1` | `107.124` | 10 |
| `thin_extrude_center.f3d` | One-sided, `+Z` `5 mm`, wall `1 mm` at `Center` | `122.832` | 10 |
| `thin_extrude_outside.f3d` | One-sided, `+Z` `5 mm`, wall `1 mm` at `Side2` | `138.540` | 10 |
| `thin_extrude_symmetric.f3d` | Symmetric, `5 mm` total length, wall `1 mm` at `Side1` | `107.124` | 10 |
| `thin_extrude_two_sided.f3d` | Two-sided: side one `+Z` `5 mm` with `1 mm` wall at `Side1`, side two `−Z` `3 mm` with `2 mm` wall at `Side2` | `292.221` | 20 |
| `thin_extrude_off.f3d` | One-sided, `+Z` `5 mm`, created with `1 mm` wall at `Center`, then edited to a solid Extrude | `182.832` | 6 |
| `thin_extrude_to_object.f3d` | New Body block over `x, y = −15..15 mm` and `z = 10..13 mm`, then slot extruded one-sided to block's bottom face with `1 mm` wall at `Side1` | `214.248` | 10 |
| `thin_extrude_to_object_two_sided.f3d` | Same block, then slot extruded two-sided: side one to block's bottom face with `1 mm` wall at `Side1`, side two `−Z` `3 mm` with `2 mm` wall at `Side2` | `399.345` | 20 |

#### Closed and oriented profiles

Each Extrude is New Body, one-sided, `5 mm` along the sketch normal from the profile plane, with a `1 mm` wall. For closed profiles, `Side1` lies inside the region. For open lines, the left side is `sketch_normal × line_direction`.

| Files (`Side1` / `Side2`) | Profile and sketch plane | `Side1` volume | `Side2` volume | Side placement |
| --- | --- | ---: | ---: | --- |
| `thin_extrude_square_hole_ccw_side1.f3d`, `thin_extrude_square_hole_ccw_side2.f3d` | `20 × 20 mm` square on `XY` centered at origin, drawn CCW as seen from `+Z`, around a radius-`3 mm` circle (region between them) | `489.956 mm³` | `498.540 mm³` | `Side1` inside region, `Side2` outside |
| `thin_extrude_square_cw_side1.f3d`, `thin_extrude_square_cw_side2.f3d` | Same `20 × 20 mm` square on `XY`, drawn CW with no circle | `380 mm³` | `420 mm³` | `Side1` inside region, `Side2` outside |
| `thin_extrude_open_side1.f3d`, `thin_extrude_open_side2.f3d` | Open chain on `XY`: `(0, 0)` to `(20, 0)` to `(20, 10) mm` | `145 mm³` | `155 mm³` | `Side1` left of lines, `Side2` right |
| `thin_extrude_open_xz_side1.f3d`, `thin_extrude_open_xz_side2.f3d` | Same chain in sketch coordinates on `XZ` plane (normal `+Y`, X axis `+X`) | `145 mm³` | `155 mm³` | `Side1` left of lines, `Side2` right |
| `thin_extrude_open_face_side1.f3d`, `thin_extrude_open_face_side2.f3d` | New Body block over `x, y = −15..15 mm`, `z = 0..5 mm`, then same chain on the block's bottom face (normal `−Z`, X axis `−X`) | `145 mm³` | `155 mm³` | `Side1` left of lines, `Side2` right |

#### Open chains

Each Extrude is New Body, one-sided, `5 mm` along the sketch normal, with a `1 mm` wall on the `XY` plane unless noted. Each line is listed from its drawn start to its drawn end; the profile chains curves starting from the first curve drawn.

| File | Drawn path and sketch plane | Wall side | Volume (mm³) | Bounding box / placement |
| --- | --- | --- | ---: | --- |
| `thin_extrude_open_far_end_side1.f3d` | `(20, 10)` to `(20, 0)` to `(0, 0) mm` | `Side1` | `145` | `x = 0..20`, `y = 0..10 mm` (right of lines) |
| `thin_extrude_open_opposed_side1.f3d` | `(0, 0)` to `(20, 0)`, then `(20, 10)` to `(20, 0) mm` | `Side1` | `145` | `x = 0..20`, `y = 0..10 mm` |
| `thin_extrude_open_arc_side1.f3d` | `(0, 0)` to `(10, 0)`, CCW arc of radius `10 mm` about `(10, 10)` to `(20, 10)`, then `(20, 10)` to `(20, 20) mm` | `Side1` | `174.613` | `x = 0..20`, `y = 0..20 mm` |
| `thin_extrude_open_arc_side2.f3d` | Same path as `thin_extrude_open_arc_side1.f3d` | `Side2` | `182.467` | `x = 0..21`, `y = −1..20 mm` |
| `thin_extrude_open_line_side1.f3d` | One line `(0, 0)` to `(20, 0) mm` | `Side1` | `100` | `y = 0..1 mm` |
| `thin_extrude_open_line_reversed_side1.f3d` | One line `(20, 0)` to `(0, 0) mm` | `Side1` | `100` | `y = −1..0 mm` |
| `thin_extrude_open_u_far_end_side1.f3d` | `(20, 10)` to `(20, 0)` to `(0, 0)` to `(0, 10) mm` | `Side1` | `190` | `x = 0..20`, `y = 0..10 mm` |
| `thin_extrude_open_xz_far_end_side1.f3d` | `(20, 10)` to `(20, 0)` to `(0, 0) mm` in sketch coordinates on `XZ` plane (normal `+Y`, X axis `+X`) | `Side1` | `145` | `x = 0..20`, `y = 0..5`, `z = −10..0 mm` |
| `thin_extrude_open_s_far_end_side1.f3d` | `(20, 10)` to `(10, 10)` to `(10, 0)` to `(0, 0) mm` | `Side1` | `150` | `x = 0..20`, `y = −1..10 mm` |
| `thin_extrude_open_chord_crossing_side1.f3d` | `(0, 0)` to `(30, 0)` to `(30, 10)` to `(40, 10)` to `(40, 8) mm` | `Side1` | `265` | `x = 0..41`, `y = 0..11 mm` |
| `thin_extrude_open_chord_crossing_mirrored_side1.f3d` | `(0, 0)` to `(30, 0)` to `(30, −10)` to `(40, −10)` to `(40, −8) mm` | `Side1` | `265` | `x = 0..41`, `y = −11..0 mm` |
| `thin_extrude_open_chord_crossing_z_side1.f3d` | `(0, 0)` to `(10, 0)` to `(10, 10)` to `(40, 10) mm` | `Side1` | `250` | `x = 0..40`, `y = −1..10 mm` |

## Body and surface operations

### Names of Base Feature bodies

Built through the Fusion API in Fusion `2706.1.17`. `base_feature_two_named_bodies.f3d` holds one `Base Feature` with two box bodies, renamed `K` (`40 × 30 × 10 mm`) and `L` (`10 × 10 × 10 mm`, from `x = 60 mm`). The API read back both names.

### Hole participant bodies

Built through the Fusion API in Fusion `2706.1.17` for the participant bodies of a `Hole` (DR-4207). Boxes `P1` (`z = 0..10 mm`) and `P2` (`z = −10..0 mm`) both span `x = 0..20`, `y = 0..20 mm`; box `P3` spans `x = 40..60`, `y = 0..20`, `z = 0..10 mm`. A simple hole of diameter `4 mm` and depth `15 mm` with a flat bottom goes down from `(10, 10, 10) mm`. In `hole_participants_edited.f3d` the hole was made with `participantBodies` set to `P1` and `P2`. The timeline marker was then rolled to just before the hole, `participantBodies` was set to `P1`, `P2` and `P3`, and the marker was moved to the end. The API reads back these three participants.

| Body | Volume (mm³) | Faces |
| --- | ---: | ---: |
| `P1` | `3874.3363` | 7 |
| `P2` | `3937.1681` | 8 |
| `P3` | `4000` | 6 |

### Hole on an edge

Built through the Fusion API in Fusion `2706.1.17` for a `Hole` placed on an edge (`hole_on_edge_midpoint.f3d`). `Hole1` lies on the top face of a `40 × 30 × 10 mm` box, at the midpoint of the edge from `(0, 0, 10)` to `(40, 0, 10) mm`. It has diameter `4 mm`, depth `6 mm` and a flat bottom. Its position is `(20, 0, 10) mm`; the body has volume `11962.3009 mm³` and 8 faces.

### Hole at a point of another component

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save (`hole_point_sibling_component.f3d`). Component `B` is turned `90°` about `X` and moved to `(50, 0, 0) mm`, and component `C` is turned `90°` about `Y` and moved to `(63, −16, 12) mm`. `HoleB` drills into the `20 × 30 × 24 mm` box of `B` at a sketch point of `C`. It has diameter `4 mm`, depth `6 mm` and a flat bottom. Its position is `(3, 5, 7) mm` in `C` and `(20, 9, 11) mm` in `B`, and it travels along `−X` of `B`. The body of `B` has volume `14319.5680 mm³`.

### Mirror with Combine

Built through the Fusion API in Fusion `2706.1.17` for the Combine setting of a body `Mirror` (`mirror_body_combine.f3d`). Boxes `P1` (`x = 0..20 mm`) and `P2` (`x = 30..50 mm`) both span `y = 0..20`, `z = 0..10 mm`. `Mirror1` reflects `P1` across its face at `x = 20 mm` with `isCombine` set. `P1` then spans `x = 0..40 mm` with volume `8000 mm³` and 6 faces, and `P2` stays a separate body of `4000 mm³`.

### Body mirror across a plane of the root component

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save (`mirror_body_root_plane.f3d`). Component `B` holds a `20 × 10 × 12 mm` box at its origin. `B:1` is turned by 90° about Z and stands at `(70, 10, 0) mm`. The construction plane `MirrorPlane` of the root component lies at `y = 60 mm`. The body `Mirror` in `B` reflects the box across it.

| Body in Fusion | x, y, z in `B` (mm) | x, y, z in the root (mm) |
| --- | --- | --- |
| `BBox` | `0..20`, `0..10`, `0..12` | `60..70`, `10..30`, `0..12` |
| `BBox (1)` | `80..100`, `0..10`, `0..12` | `60..70`, `90..110`, `0..12` |

In `mirror_bodies_root_origin_plane.f3d`, one `Mirror` from the Mirror dialog reflects three boxes across the XZ origin plane of the root component: `RootBox` of the root component, `ABox` of component `A`, and `BBox` of component `B`. `A:1` stands at `(30, 5, 0) mm` without a turn, and `B:1` stands as above. Fusion lists one `Mirror` feature in each of the three components.

| Body in Fusion | x, y, z in its component (mm) | x, y, z in the root (mm) |
| --- | --- | --- |
| `RootBox` | `0..20`, `0..15`, `0..10` | `0..20`, `0..15`, `0..10` |
| Copy of `RootBox` | `0..20`, `−15..0`, `0..10` | `0..20`, `−15..0`, `0..10` |
| `ABox` | `0..15`, `0..10`, `0..8` | `30..45`, `5..15`, `0..8` |
| `ABox (1)` | `0..15`, `−20..−10`, `0..8` | `30..45`, `−15..−5`, `0..8` |
| `BBox` | `0..20`, `0..10`, `0..12` | `60..70`, `10..30`, `0..12` |
| `BBox (1)` | `−40..−20`, `0..10`, `0..12` | `60..70`, `−30..−10`, `0..12` |

### Silhouette splits

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save.

| File | Description |
| --- | --- |
| `silhouette_split_solid.f3d` | Sphere of radius `8 mm` at the origin; a Silhouette Split of type Solid Body along the X origin axis into two bodies of `1072.3303 mm³` |

### Removed bodies

Built through the Fusion API in Fusion `2706.1.17` (`component_only_body_removed.f3d`). Component `C` holds one box, extruded by `10 mm`. A `Remove` deletes the box, so that `C:1` stays in the design without a body.

Built through the Fusion API in Fusion `2704.1.53` for body selections of a removed body (`mirror_remove.f3d`):

| Timeline step | Bodies | Volume (mm³) | Faces |
| --- | ---: | ---: | ---: |
| `Extrude1` | 1 | `1000` | 6 |
| Cut | 1 | `993.716815` | 8 |
| `Mirror1` across `YZ` origin plane | 2 | `1987.43363` | 16 |
| `RemoveBody` of original body | 1 | `993.716815` | 8 |

### Component mirrors

Built through the Fusion API in Fusion `2706.1.17` for the states before and after a component `Mirror` of several components (DR-1071). Component `A` holds a `40 × 30 × 10 mm` box, `B` one `10 × 10 × 10 mm` box, and `C` two such boxes. `MirrorComponent1` mirrors `A` and `B` across the `YZ` origin plane in one item.

| File | Timeline marker | Bodies before the mirror | Bodies in the saved state |
| --- | --- | ---: | ---: |
| `mirror_two_components.f3d` | At the end | 4 | 6 |
| `mirror_two_components_rolled.f3d` | Before `MirrorComponent1` | 4 | 4 |

### Parting-line drafts

Built through the Fusion API in Fusion `2706.1.17`. The face `x = 40 mm` of a `40 × 30 × 10 mm` block holds a Sketch line from `(40, 0, 4)` to `(40, 30, 6) mm`. A Draft of this face takes the line as its parting line and the bottom face as its plane.

| File | Parting line and angles | Volume (mm³) | Faces |
| --- | --- | ---: | ---: |
| `draft_fixed_parting_line.f3d` | Fixed, `5°` on the side of the line that the normal of the bottom face points to and `8°` on the other | `11913.35` | 7 |
| `draft_moving_parting_line.f3d` | Moving, `5°` on the side of the line that the normal of the bottom face points to | `12065.62` | 7 |

### Mesh Tessellate with quads

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. `tessellate_quads.f3d` tessellates one cylinder (`20 mm` diameter, `20 mm` height) with the medium refinement and quads. Fusion read back `300` nodes, `596` triangles, and `260` quads.

### Mesh operations

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Each design imports a mesh cube `M` of `20 mm` with a corner at the origin. Fusion read back the box and the volume of each mesh body.

| File | Description |
| --- | --- |
| `mesh_cut_flip.f3d` | `Mesh Plane Cut` of `M`, Trim with Flip on and Minimal fill, at a work plane `8 mm` above the XY plane; `M` keeps `0 ≤ z ≤ 8` (`3200 mm³`) |
| `mesh_separate_shells.f3d` | A `20 × 20 × 30 mm` box at `(10, 10, 0) mm` is tessellated into `M2`; `Mesh Combine` merges `M2` into `M`, then `Mesh Separate` by shells gives two mesh bodies (`8000` and `12000 mm³`) |

### Shells

Built through the Fusion API in Fusion `2706.1.17` for the removed faces of a `Shell` (DR-3805). A `40 × 30 × 20 mm` box (`24000 mm³`, 6 faces) is shelled with a `2 mm` inside wall. Every fixture yields `1 body`.

| File | Removed faces | Volume (mm³) | Faces | Shells |
| --- | --- | ---: | ---: | ---: |
| `shell_closed.f3d` | none; the body is the input | `9024` | 12 | 2 |
| `shell_one_face.f3d` | top | `7152` | 11 | 1 |
| `shell_two_faces.f3d` | top and bottom | `5280` | 10 | 1 |
| `shell_two_faces_tangent_chain_off.f3d` | top and bottom, `isTangentChaining = False` | `5280` | 10 | 1 |

### Sheet-metal conversion

Built through the Fusion API in Fusion `2706.1.17` for the faces of a `ConvertToSheetMetal` scope (DR-4156). `convert_to_sheet_metal.f3d` is a `60 × 40 × 2 mm` plate converted with its top face picked at `(30, 20, 2) mm` as the face that stays in place. It yields `1 body` of `4800 mm³`.

### Sheet-metal rule

Built through the Fusion API in Fusion `2706.1.17` for the values of a sheet-metal rule (DR-93). `sheet_rule_relief_width.f3d` is a `60 × 40 × 2 mm` plate converted to sheet metal, with a rule `R_ef_width` that differs from `Steel (mm)` in its `5 mm` bend radius and its `1.3 mm` bend-relief width, and a `20 mm` edge flange along the full edge at x = 60 mm. It yields `1 body` of `6593.98 mm³`.

### Edge flange width

Built through the Fusion API in Fusion `2706.1.17` for the width and the miter flag of an edge flange (DR-160, DR-564). `edge_flange_two_mitered.f3d` is a `60 × 40 × 2 mm` plate converted to sheet metal, with one `20 mm` edge flange along the full edges at x = 60 mm and y = 40 mm and mitered corners. It yields `1 body` of `8979.97 mm³`.

### Rips and corner closures

Built through the Fusion API in Fusion `2706.1.17` from a `60 × 40 × 2 mm` plate converted to sheet metal. `rip_between_points.f3d` cuts the plate with a `1 mm` gap from the edge at x = 0 mm, `5 mm` from its end at y = 40 mm, to the edge at x = 60 mm at y = 0 mm. It yields `2 bodies` of `2031.11 mm³` and `2630.54 mm³`. `corner_closure_square_relief.f3d` has a `15 mm` edge flange at x = 60 mm and another at y = 40 mm, and a Corner Closure between them with a `6 mm` square corner relief. It yields `1 body` of `7949.34 mm³`.

### Unfolds

Built through the Fusion API in Fusion `2706.1.17` from a `60 × 40 × 2 mm` plate converted to sheet metal, with a `20 mm` edge flange at x = 0 mm and another at x = 60 mm.

| File | Stationary face | Bends | Volume (mm³) |
| --- | --- | --- | ---: |
| `unfold_one_bend.f3d` | top of the plate | x = 60 mm | `8098.90` |
| `unfold_from_wall.f3d` | inner face of the wall at x = 62 mm | both | `8083.82` |

### Ribs and webs

Built through the Fusion API in Fusion `2706.1.17` for the curve list of a `Rib` or `Web` scope (DR-1250). Each wall is symmetric and grows to the next material. Every fixture yields `1 body`.

| File | Profile curves | Thickness (mm) | Volume (mm³) | Faces |
| --- | --- | ---: | ---: | ---: |
| `rib_two_lines.f3d` | two connected lines, one chain; `isFlipped = True` | `4` | `11250` | 12 |
| `web_two_chains.f3d` | two separate chains of two connected lines; `isFlipped = False`, `isExtended = True` | `2` | `11040` | 23 |

### Surface trims

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Each design has a surface `S1` over `x = 0..40 mm`, `z = 0..20 mm` at `y = 0`.

| File | Tool | Removed piece | Remaining area (mm²) |
| --- | --- | --- | ---: |
| `trim_plane_upper.f3d` | Construction plane `8 mm` above `XY`, on `S1` | the part of `S1` at `z > 8 mm` | `320` |
| `trim_circle_inside.f3d` | Sketch circle of radius `5 mm` at `(20, 0, 10) mm`, on `S1` | the disc inside the circle | `721.4602` |
| `trim_circle_then_plane.f3d` | Sketch circle of radius `12 mm` at `(20, 0, 10) mm`, then construction plane `10 mm` above `XY`, on `S1` | the part of `S1` at `x < 8 mm` and outside the circle, then the part of the rest at `z > 10 mm` | `304.0942` |

### Folds

Built through the Fusion API in Fusion `2706.1.17`. Each design converts a 60 x 40 x 2 mm plate to sheet metal and folds it along two sketch lines in one `Fold`: 30° at x = 20 mm and 60° at x = 40 mm. Every fixture yields `1 body` of `4815.08 mm³` with 22 faces.

| File | Line added first |
| --- | --- |
| `fold_two_angles.f3d` | x = 20 mm |
| `fold_two_angles_rev.f3d` | x = 40 mm |

### Chamfer reference side

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Each file has one Chamfer on edges between two plane faces. The box is `40 × 30 × 10 mm` with one corner at the origin. The prism has the triangle `(0, 0)`, `(30, 0)`, `(30, 30)` in `x` and `z` and spans `y = 0..30 mm`. The API read back the setbacks.

| File | Edge | Set | Setbacks |
| --- | --- | --- | --- |
| `chamfer_two_distances.f3d` | box, `x = 0, y = 0` | `2 mm` and `4 mm` | `2 mm` on `x = 0`, `4 mm` on `y = 0` |
| `chamfer_mixed_sets.f3d` | box, `x = 0, y = 0` | `1 mm` equal | `1 mm` on both faces |
| | box, `x = 40, y = 0` | `1 mm` and `2 mm` | `1 mm` on `y = 0`, `2 mm` on `x = 40` |
| | box, `x = 40, y = 30` | `2 mm` and `30°` | `2 mm` on `x = 40`, `1.1547 mm` on `y = 30` |
| `chamfer_distance_angle_reversed.f3d` | box, `y = 0, z = 10` | `3 mm` and `30°`, reversed | `3 mm` on `y = 0`, `1.7321 mm` on `z = 10` |
| `chamfer_distance_angle_oblique.f3d` | prism, `x = 30, z = 30`, faces at `45°` | `2 mm` and `30°`, reversed | `2 mm` on `x = 30`, `1.0353 mm` on the inclined face |

### Split Faces by Sketch curves

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Each design has a `40 × 30 × 10 mm` block whose top face is split.

| File | Tool | Method |
| --- | --- | --- |
| `split_face_line_on_face.f3d` | Line at `x = 15 mm` across the face, in a Sketch on the face | Surface intersection |
| `split_face_inclined_circle.f3d` | Circle of radius `5 mm` about `(20, 15, 15) mm`, in a Sketch inclined `30°` to the face about a line parallel to `X` | Surface intersection without tool extension; the new face is an ellipse of `90.69 mm²`, from `y = 12.113249 mm` to `y = 23.660254 mm` |
| `split_face_spatial_line.f3d` | Line from `(-5, 12, 44.4338) mm` to `(45, 12, 15.5662) mm`, an edge of a second body that a Sketch on the `XY` plane includes as 3D geometry | Surface intersection without tool extension; the cut is the line `y = 12 mm` |

### Fillet edges

Built through the Fusion API in Fusion `2706.1.17` for the endpoint clauses of an edge recipe (`f3d.md` §3.1). The box is `40 × 30 × 10 mm` with one corner at the origin.

| File | Edges of the `2 mm` set, by midpoint | Volume (mm³) | Faces |
| --- | --- | ---: | ---: |
| `fillet_three_edges_at_corner.f3d` | `(20, 0, 10)`, `(40, 15, 10)`, `(40, 0, 5)` | `11932.6666` | 10 |

### Directions along origin axes

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save.

| File | Description |
| --- | --- |
| `split_face_origin_axis.f3d` | `40 × 30 × 10 mm` block; a Split Face of the top face with a Sketch circle of radius `5 mm` on a plane `20 mm` above `XY`, projected along the Z origin axis |
| `ruled_origin_axis.f3d` | Surface over `x = 0..40 mm`, `z = 0..20 mm` at `y = 0`; a Ruled Surface of `5 mm` along the Y origin axis on its edge at `z = 20 mm` |
| `silhouette_split_turned_component.f3d` | Component `A`, turned `180°` about `X` and moved to `(50, 0, 0) mm`, with a sphere of radius `8 mm`; a Silhouette Split of the sphere into solid bodies along the Z origin axis of `A`. The body that keeps its name is at `z = 0..8 mm` in `A` |
| `ruled_direction_sibling_component.f3d` | Component `B`, turned `90°` about `X` and moved to `(50, 0, 0) mm`, and component `C`, turned `90°` about `Y` and moved to `(100, 0, 0) mm`; in `B` a Ruled Surface of `10 mm` along the edge of the box of `C` on the Z axis of `C`. The new face is at `x = 70..80 mm`, `y = -15..0 mm`, `z = 0` in the root component, so it runs along X of the root component and of `B` |
| `split_face_direction_sibling_component.f3d` | The same components; in `B` a Split Face of a `20 mm` cube with a Sketch circle of radius `5 mm`, projected along the edge of the box of `C` on the X axis of `C`. Fusion reports a reference failure and splits the faces at `x = 50 mm` and `x = 70 mm` of the root component, along X of `B` |

### Coils

Placed through the Fusion UI in Fusion `2706.1.17`, type `Revolution and Height`, angle `0°`, circular `2 mm` section on center.

| File | Placement | Coil | Result volume (mm³) |
| --- | --- | --- | ---: |
| `coil_newbody_plane.f3d` | root `XY` plane, centre at the origin | diameter `20`, `3` revolutions, height `15`, new body | `592.1763` |
| `coil_join_face.f3d` | top face of a `40 × 30 × 10` block | diameter `10`, `2` revolutions, height `8`, join | `12192.095` |
| `coil_face_rot_default.f3d` | top face of the block, axis through `(19.943, 15.016, 10)` | diameter `10`, `2` revolutions, height `8`, join, default rotation (right-handed) | |
| `coil_face_rot_toggled.f3d` | as `coil_face_rot_default.f3d` | `Rotation` toggled (left-handed) | |
| `coil_plane_offset.f3d` | root `XY` plane, axis through `(14.772, 9.861, 0)` | diameter `20`, `3` revolutions, height `15`, new body, default rotation | `592.1763` |
| `coil_face_cut.f3d` | top face of the block, axis through `(19.943, 15.016, 10)` | diameter `10`, `2` revolutions, height `8`, cut, default rotation (right-handed); one body | `11994.7745` |
| `coil_face_newbody.f3d` | as `coil_face_cut.f3d` | new body, default rotation (right-handed); the block keeps `12000` | `197.3921` |

### Sketch origins

Built through the Fusion API in Fusion `2706.1.17`. A `40 × 30 × 10 mm` box from `(20, 10, 0)` and a cylinder of radius `5` at `(80, 0)` give planes whose own origins lie away from the projected design origin. Each sketch holds points at sketch `(0, 0)` and `(10, 0)`. Fusion reads back every sketch origin at the foot of the perpendicular from the design origin to its plane.

| Sketch | Plane | Origin (mm) |
| --- | --- | --- |
| `S1` | `P1`, offset `15 mm` from root `XY` | `(0, 0, 15)` |
| `S2`, `S2b` | `P2`, offset from the box top face, edited from `5` to `8 mm` | `(0, 0, 18)` |
| `S3` | `P3`, `30°` through a box top edge | `(0, 14.330, 24.821)` |
| `S4` | `P4`, midplane of the box's `x = 20` and `x = 60` faces | `(40, 0, 0)` |
| `S5` | `P5`, tangent to the cylinder | `(0, 5, 0)` |
| `S6` | box top face | `(0, 0, 10)` |

### Construction geometry inputs

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Each design holds a `40 × 30 × 10 mm` block with one corner at the design origin.

| File | Description |
| --- | --- |
| `axis_two_vertices.f3d` | Block with a `10 mm` through hole; construction axis through the vertices `(0, 0, 0)` and `(40, 30, 10) mm` |
| `work_axis_points_sibling_component.f3d` | In place of the block, component `B`, turned `90°` about `X` and moved to `(50, 0, 0) mm`, and component `C`, turned `90°` about `Y` and moved to `(100, 0, 0) mm`, each with a box; in `B` a construction axis through the vertices `(3, 5, 7)` and `(13, 17, 21) mm` of `C`. Its origin is `(57, −3, −5) mm` in `B` and its direction there is `(0.667424, −0.476731, −0.572078)` |
| `work_axis_root_component.f3d` | In place of the block, component `C`, turned `90°` about `Y` and moved to `(100, 0, 0) mm`, with a box; in the root component a construction axis along the edge from `(3, 5, 7)` to `(3, 5, 21) mm` of `C`. Its origin is `(107, 5, −3) mm` and its direction is `+X`, both in the root component |
| `ucs_face_center.f3d` | User Coordinate System at the centre `(20, 15, 10) mm` of the top face, with zero offsets and angles |

### Combine tools

Built through the Fusion API in Fusion `2704.1.53`. A target box (`Extrude 1`) is joined with tool boxes created by separate Extrudes that partly overlap it (`Keep Tools` off).

| File | Tools | Bodies | Volume (mm³) | Faces |
| --- | ---: | ---: | ---: | ---: |
| `combine_tools_n1.f3d` | 1 | 1 | `9480` | 12 |
| `combine_tools_n2.f3d` | 2 | 1 | `9960` | 18 |
| `combine_tools_n3.f3d` | 3 | 1 | `10440` | 24 |

### Combine middle lists

Built through the Fusion API in Fusion `2706.1.17` with one `Combine` as the final timeline item. Box `T` spans `x = −20..20`, `y = −20..20`, `z = 0..10 mm`; box `B` spans `x = −10..10`, `y = −10..10`, `z = 0..20 mm`. The API recorded the result bodies and each component's bodies before and after the Combine.

| File | Operation | Tools and options | Result bodies and side effects |
| --- | --- | --- | --- |
| `combine_keep_tools.f3d` | Join | Target `T`, tool `B`, `Keep Tools` on | `T` and `B` |
| `combine_intersect_two_lumps.f3d` | Intersect | Target `U` (`T` minus slot `x = −5..5`, `y = −10..25`), tool bar `X` (`x = −30..30`, `y = −4..4`, `z = 1..9`), `Keep Tools` off | `U` and `U (1)`; `X` is consumed |
| `combine_cut_split.f3d` | Cut | Target `T`, tool bar `x = −30..30`, `y = −4..4`, `z = −1..11` (splits `T`), `Keep Tools` off | `T` and `T (1)`; bar is consumed |
| `combine_new_component.f3d` | Join | Target `T`, tool `B`, `New Component` on, `Keep Tools` off | `T` remains in root; result `T` is in `Component1`; a hidden `RemoveBody` removes `B` |
| `combine_cross_component.f3d` | Join in `Comp1` | Target `T`, tools `B1` (`x = −18..−2`, `y = −8..8`, `z = 0..20`) in `Comp2` and `B2` (`x = 2..18`, `y = −8..8`, `z = 0..20`) in `Comp1`, `Keep Tools` off | `T`; a hidden `RemoveBody` removes `B1`, and the Combine consumes `B2` |

### Boundary Fill

Built through the Fusion API in Fusion `2706.1.17` with one new-body `Boundary Fill` as the final timeline item and `Remove Tools` off. Box `T` spans `x = −20..20`, `y = −20..20`, `z = 0..10 mm`; box `B` spans `x = −10..10`, `y = −10..10`, `z = 0..20 mm`.

| File | Tools | Kept cells | Result bodies |
| --- | --- | --- | --- |
| `boundary_fill_solids.f3d` | Boxes `T` and `B` | The part of `B` above `T` | `T`, `B`, and one solid of `4000 mm³` at `z = 10..20 mm` |
| `boundary_fill_two_cells.f3d` | Surface `S1` with the four sides of a `40 × 30 × 10 mm` box, and offset planes at `z = 0`, `5`, and `10 mm` | Both cells, `z = 0..5` and `z = 5..10 mm` | `S1` and one solid of `12000 mm³` |

### Contour flange travel

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. A `10 mm` box has the corner `(50, 0, 0)`. The sketch lies on its bottom face, with the normal `(0, 0, -1)`, and holds the lines from `(0, 0)` to `(30, 0)` and from there to `(30, -20)` in model `x` and `y`. A Contour Flange of `2.5 mm` takes both lines. The API read back the boxes of the bodies.

| File | Distances | Flange in `z` |
| --- | --- | --- |
| `contour_flange_negative.f3d` | `-25 mm` | `0..25 mm` |
| `contour_flange_two_sides.f3d` | `25 mm` and `10 mm` | `-25..10 mm` |

### Contour flange side

Built through the Fusion API in Fusion `2706.1.17` with one Contour Flange of `2.5 mm` that runs `25 mm` along the normal of its sketch. Both profiles hold a line between `(0, 0)` and `(30, 0)` and a line from `(30, 0)` to `(30, -20)`.

| File | Sketch | First line drawn | First pick | Side | Volume (mm³) |
| --- | --- | --- | --- | --- | ---: |
| `contour_flange_side_two.f3d` | XZ | from `(0, 0)` | first line | Two | `3180.66` |
| `contour_flange_second_curve_first.f3d` | XY | from `(30, 0)` | second line | One | `2868.16` |

### Copy/Paste Bodies

Built through the Fusion API in Fusion `2706.1.17`. Each file pastes `10 × 10 mm` boxes (`5`, `6`, `7`, or `8 mm` tall) into a new component `Target`, whose occurrence is at `y = +30 mm`, using one `Copy/Paste Bodies` operation.

| File | Source selection | Bodies | Volume (mm³) | Faces |
| --- | --- | ---: | ---: | ---: |
| `copy_paste_one_body.f3d` | One `5 mm` box | 2 | `1000` | 12 |
| `copy_paste_two_bodies.f3d` | Two boxes from one component | 4 | `2600` | 24 |
| `copy_paste_two_components.f3d` | One box from each of two components | 4 | `2600` | 24 |
| `copy_paste_three_bodies.f3d` | Three boxes from one component | 6 | `3600` | 36 |

`cut_paste_body_into_component.f3d` moves the `20 × 20 × 10 mm` box `P2` of the root into the component `K` with one `Cut/Paste Bodies`. The occurrence `K:1` is at `y = +40 mm`. `P2` keeps its place in the root and is a body of `K` after the paste; the box `P1` stays in the root.

`cut_paste_between_turned_components.f3d` moves an L-shaped body of the component `Src` into the component `Tgt` with one `Cut/Paste Bodies`. The occurrence `Src:1` is turned by `90°` about `Z` and is at `(30, 10, 0) mm`. The occurrence `Tgt:1` is turned by `90°` about `X` and is at `(0, 50, 20) mm`. `cut_paste_between_turned_components_exchanged.f3d` has the two placements exchanged. In both files the body keeps its place in the root. The body spans `(0, 0, 0)..(10, 7, 2) mm` in `Src`. In `Tgt` it has these vertices, with `(x, y, z)` in `Src`:

| File | Vertex in `Tgt`, mm |
|---|---|
| `cut_paste_between_turned_components.f3d` | `(30 − y, z − 20, 40 − x)` |
| `cut_paste_between_turned_components_exchanged.f3d` | `(40 − z, 30 − x, y + 20)` |

### Revolve of a root Sketch in a component that moves

Built through the Fusion API in Fusion `2706.1.17`. In `revolve_root_sketch_moved.f3d`, component `B` holds a `10 mm` box at `x = 50 mm`. A Revolve in `B` cuts a `4 × 4 mm` rectangle of a Sketch of the root component in a full turn about the side `y = 2 mm` of the rectangle. `B` then moves to `x = 60 mm`. The cut spans `x = 2..6 mm`, `y = 0..6 mm` and `z = 0..4 mm` in `B`, which keeps `919.123 mm³`.

### Revolve of two sides with a negative angle

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. `revolve_two_sides_negative.f3d` revolves a closed rectangle (`x = 5..10 mm`, `z = 0..8 mm`) on the `XZ` origin plane about the `Z` origin axis as a new body, with Two Sides of `90°` and `−30°`. Fusion read back one body of `314.1593 mm³` with the box `(0, 2.5, 0)..(8.660254, 10, 8) mm`: the body lies between `30°` and `90°` from `+x` toward `+y`.

### Surface revolves

Built through the Fusion API in Fusion `2706.1.17`. A `Sketch` on the `XZ` origin plane is revolved about the `Z` origin axis as a new surface body (`isSolid = false`) with an angle extent of `90°` and `Symmetric` on.

| File | Profile | Bodies | Area (mm²) | Faces |
| --- | --- | ---: | ---: | --- |
| `symmetric_surface_revolve.f3d` | Closed rectangle at `x = 5..10 mm`, `z = 0..10 mm` | 1 surface body | `706.85835` | 4 (cylinders at radii `5` and `10 mm`, plus two planar annular faces) |
| `open_profile_surface_revolve.f3d` | Open line from `(10, 0, 0)` to `(10, 0, 10) mm` via `createOpenProfile` | 1 surface body | `314.15927` | 1 cylindrical face |

### Thickened surfaces

Built through the Fusion API in Fusion `2706.1.17`. The four side faces of an open `40 × 30 × 10 mm` surface box are thickened by `2 mm` outward as a new body.

| File | Corner type | Volume of the new body (mm³) | Faces |
| --- | --- | ---: | ---: |
| `thicken_corner_rounded.f3d` | Rounded | `2925.6637` | 14 |

### T-spline forms

Authored in Fusion `2706.1.17`. Each file holds one Form on the root `XY` plane with a T-spline plane of `40 × 30 mm`, `2 × 2` faces, centred at the origin. `form_plane.f3d` was built through the Fusion API, and `form_plane_thickened.f3d` was placed in the Fusion UI.

| File | Form | Bodies | Volume (mm³) | Area (mm²) | Faces | Edges |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `form_plane.f3d` | Plane only | 1 surface body | `0` | `1200` | 1 | 4 |
| `form_plane_thickened.f3d` | Plane, then Thicken `3 mm`, type Sharp, direction Normal | 1 | `3600` | `2820` | 6 | 12 |

### Surface loft

Built through the Fusion API in Fusion `2706.1.17`. `Sketch1` has a circle of radius `10 mm` on the `XY` plane, and `Sketch2` has a circle of radius `6 mm` on a plane offset `20 mm` from `XY`. `Loft1` is a new-body Loft of the two profiles with `isSolid = false`.

| File | Operations | Bodies | Volume (mm³) | Area (mm²) | Faces |
| --- | --- | ---: | ---: | ---: | --- |
| `reverse_normal_loft_control.f3d` | `Loft1` only | 1 surface body | `0` | `1025.2187` | 1 cone face |
| `reverse_normal_loft.f3d` | `Loft1`, then `Reverse Normal` of the Loft body | 1 surface body | `0` | `1025.2187` | 1 cone face |

### Edges of lofts, ruled surfaces, and sweeps

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save.

| File | Description |
| --- | --- |
| `loft_body_edge.f3d` | Cylinder of radius `10 mm` and height `20 mm`; a joining Loft from its top edge to a circle of radius `5 mm` on a plane `35 mm` above `XY`, both end conditions Free |
| `ruled_sheet_edge.f3d` | Surface over `x = 0..40 mm`, `z = 0..20 mm` at `y = 0`; a Ruled Surface of `5 mm`, normal to it, along its edge at `z = 20 mm` |
| `sweep_sheet_edge.f3d` | The same surface; a New Body Sweep of a circle of radius `2 mm` along its edge at `z = 20 mm`, `502.6548 mm³` |

### Stitches

Built through the Fusion API in Fusion `2706.1.17` in a new, empty design. `SurfaceStitch1` joins every surface body of the design with a tolerance of `0.1 mm` and the operation New Body; no input body remains.

| File | Input surfaces | Bodies | Volume (mm³) | Area (mm²) | Faces |
| --- | --- | ---: | ---: | ---: | ---: |
| `stitch_two_components.f3d` | Two surface extrudes of `20 mm`, from a line of `40 mm` in component `CA` and a line of `30 mm` in component `CB` that meet at `(40, 0) mm` | 1 surface body, in `CA` | `0` | `1400` | 2 |
| `stitch_closed_box.f3d` | Four walls of a `40 × 30 × 10 mm` box, a bottom patch, and a top patch | 1 solid body | `12000` | `3800` | 6 |

### Reverse Normal

Authored in Fusion `2706.1.17`.

#### Revolved surfaces (API)

Each `Sketch` on the `XZ` origin plane contains closed rectangles revolved `90°` (`Symmetric` on) about the `Z` origin axis (`isSolid = false`), followed by `Reverse Normal`.

| File | Setup | Bodies | Faces |
| --- | --- | ---: | ---: |
| `reverse_normal_revolve.f3d` | Rectangle at `x = 5..10 mm`, `z = 0..10 mm`; `Reverse Normal` of its single body | 1 surface body | 4 |
| `reverse_normal_two_revolves.f3d` | Rectangles at `x = 5..10 mm` and `x = 15..20 mm`, `z = 0..10 mm`, each revolved separately; one `Reverse Normal` selecting both bodies | 2 surface bodies | 8 |

#### Extruded surfaces across bodies and components

Each surface body is a `20 mm` line extruded `10 mm` as a surface. For UI-created `Reverse Normal` selections (preselected surfaces followed by `Surface > Reverse Normal` with the root component active), Fusion stores `Reverse Normal1` as linked features across each participating component under one timeline item, turning every normal from `(0, −1, 0)` to `(0, +1, 0)`.

| File | Authoring | Setup | Result |
| --- | --- | --- | --- |
| `reverse_normal_two_bodies.f3d` | API | One `Reverse Normal` of two surface bodies in one component | 2 bodies, 2 faces |
| `reverse_normal_two_components.f3d` | API bodies + UI `Reverse Normal` | Two components with one surface body each (second occurrence at `y = +30 mm`); one `Reverse Normal` in root selecting both | Linked `Reverse Normal1` in each component, one timeline item |
| `reverse_normal_three_components.f3d` | UI `Reverse Normal` | One surface body in each of `C1`, `C2`, and `C3` at `y = 0, 30, 60 mm` | Linked `Reverse Normal1` in each component, one timeline item |
| `reverse_normal_two_plus_one.f3d` | UI `Reverse Normal` | Two surface bodies in `C1` and one in `C2` | Linked `Reverse Normal1` in each component, one timeline item |

### Box primitives

Placed through the Fusion UI in Fusion `2706.1.17`; the dialog `Length` is `DistanceY`, which lies along world `X`, and `Width` is `DistanceX`. Every fixture yields `1 body`.

| File | Box | Extents (mm) | Volume (mm³) |
| --- | --- | --- | ---: |
| `box_neg.f3d` | root `XY`, `Height -10`, new body | `x 0..30, y 0..20, z −10..0` | `6000` |
| `join_box.f3d` | top face of a `40 × 30 × 10` block, `10 × 8 × 5`, join | block `z 0..15` | `12400` |
| `box_edited.f3d` | root `XY`, `30 × 20 × 10`, then `DistanceX 24`, `DistanceY 36`, `DistanceZ 12` | `x −6..30, y 0..24, z 0..12` | `10368` |
| `box_join_two.f3d` | root `XY`, corners `(15, 5)` and `(35, 25)`, `Height 10`, join of two `20 × 30 × 10` blocks at `x 0..20` and `30..50` | body `x 0..50, y 0..30, z 0..10` | `14000` |

### Pipes

Built through the Fusion API in Fusion `2706.1.17`.

| File | Pipe | Volume (mm³) |
| --- | --- | ---: |
| `pipe_cut.f3d` | circular section `6 mm` along a straight `30 mm` path through a `40 × 30 × 10` block, cut | block `11717.2567` |
| `pipe_intersect.f3d` | circular section `6 mm` along a straight `30 mm` path through a `40 × 30 × 10` block, intersect | block `282.7433` |

### Cylinder primitives

Placed through the Fusion UI in Fusion `2706.1.17`. The block is `40 × 30 × 10 mm` with a corner at the origin. Every fixture yields `1 body`. The dialog offers no target selection for a join; Fusion selects the targets of `cyl_join_two.f3d`.

| File | Cylinder | Base centre (mm) and direction | Volume (mm³) |
| --- | --- | --- | ---: |
| `cyl_offset_plane.f3d` | plane `7 mm` above `XY`, `D 8`, `H 12`, new body | `(10, 5, 7)`, `+z` | `603.1858` |
| `cyl_cut.f3d` | top face of the block, `D 8`, `H -6`, cut | `(20, 15, 10)`, `-z` | `11698.4071` |
| `cyl_on_face_sketch.f3d` | side face `x = 40` of the block, `D 6`, `H 8`, join | `(40, 14, 5)`, `+x` | `12226.1947` |
| `cyl_join_two.f3d` | root `XY`, `D 16`, `H 10`, join of two `20 × 30 × 10` blocks at `x 0..20` and `30..50` | `(25, 15, 0)`, `+z` | `13488.6682` |

### Emboss

Built through the Fusion API in Fusion `2707.1.38`.

| File | Description | Volume (mm³) | Area (mm²) | Faces |
| --- | --- | ---: | ---: | ---: |
| `emboss_raised.f3d` | `40 × 30 × 10 mm` box with a corner at the origin; Emboss of one circle, `D 8` at `(20, 15) mm`, on the top face, depth `+1 mm`, no offset, no rotation, tangent chain off | `12050.2655` | `3825.1327` | 8 |

### Torus primitives

Placed through the Fusion UI in Fusion `2706.1.17`; the dialog `Inner Diameter` is `20 mm` and `Torus Diameter` is `4 mm`. Every fixture yields `1 body`.

| File | Torus | Extents (mm) | Volume (mm³) |
| --- | --- | --- | ---: |
| `torus_join_face.f3d` | top face of a `40 × 30 × 10` block at `(20, 15)`, `On Center`, join | block `z 0..12` | `12394.7842` |
| `torus_outside.f3d` | root `XY` at the origin, `Outside`, new body | `x −14..14, y −14..14, z −2..2` | `947.482` |

## Pattern fixtures

### Rectangular patterns

#### Compute option

Built through the Fusion API in Fusion `2704.1.53`. One cut ending on a slanted body edge is patterned 5 times at `2 mm`. The API added a second direction with count `3` and distance `0`.

| File | Compute option | Result |
| --- | --- | --- |
| `compute_adjust.f3d` | `Compute Adjust` | Baseline adjust result |
| `compute_optimized.f3d` | `Compute Optimized` | Removes `0.1414 mm³` more than `Compute Adjust` |
| `compute_identical.f3d` | `Compute Identical` | Fusion reports the pattern feature failed |

#### Symmetric patterns

Built through the Fusion API in Fusion `2704.1.53`. Direction one has quantity `4` at `5 mm` with `Symmetric` on; direction two has quantity `1` and keeps its `5 mm` distance. Fusion places copies at `x = −5, 0, +5, +10 mm`.

| File | Seed and options | `Extrude2` measurements | Pattern measurements |
| --- | --- | --- | --- |
| `symmetric_pattern.f3d` | Cut seed | `2394 mm³`, `11 faces` | `2376 mm³`, `26 faces` |
| `symmetric_pattern_body.f3d` | Body seed (`1 × 6 × 1 mm` block), `Compute Adjust` | `2406 mm³`, `2 bodies`, `12 faces` | `2424 mm³`, `5 bodies`, `30 faces` |

#### Compute option and target bodies

Built through the Fusion API in Fusion `2706.1.17`. Unless noted, a `40 × 40 × 5 mm` plate with a `4 mm` hole cut at `(10, 20) mm` is patterned along `X` with `Compute Optimized`.

| File | Pattern configuration | Bodies | Volume (mm³) | Faces |
| --- | --- | ---: | ---: | ---: |
| `optimized_extent_pattern.f3d` | Quantity `3`, `Extent` `20 mm`; copies at `0, 10, 20 mm` | 1 | `7811.50` | 9 |
| `optimized_symmetric_pattern.f3d` | Quantity `3` at `10 mm`, `Symmetric`; copies at `−10, 0, +10 mm` (`−10 mm` cuts plate edge) | 1 | `7842.92` | 10 |
| `optimized_symmetric_extent_pattern.f3d` | Quantity `3`, `Extent` `20 mm`, `Symmetric`; copies at `−20, 0, +20 mm` (`−20 mm` lies outside plate) | 1 | `7874.34` | 8 |
| `two_target_pattern.f3d` | Two plates at `x = 0..40 mm` and `41..81 mm` with one `21 × 4 mm` slot cut through both, patterned along `Y`, quantity `3` at `10 mm`, `Compute Adjust` | 2 | `14800` | 36 |

#### Direction two without a picked entity

Built through the Fusion API in Fusion `2706.1.17`. A `200 × 200 × 5 mm` plate has a `4 mm` hole cut at `(20, 20) mm`. One rectangular pattern repeats the cut with distance type `Extent`. Direction one is the `X` construction axis. Direction two has no picked entity, quantity `6` and distance `50 mm`; Fusion chooses its sense.

| File | Direction one | Copy coordinates (mm) | Volume (mm³) | Faces |
| --- | --- | --- | ---: | ---: |
| `pattern_unpicked_direction_two.f3d` | Quantity `1` | `y = 20, 10, 0, −10, −20, −30` | `199842.92` | 10 |
| `pattern_zero_distance_direction_one.f3d` | Quantity `3` at `0 mm` | `y = 20, 30, 40, 50, 60, 70`, three at each place | `199623.01` | 12 |

#### Symmetric pattern directions

Built through the Fusion API in Fusion `2704.1.53`. A `60 × 40 × 4 mm` plate has a `1 × 6 mm` slot cut `1 mm` deep at `x = 0..1 mm`, `y = −3..3 mm`. One rectangular pattern repeats the cut along `+X` at `5 mm` spacing and `+Y` at `10 mm` spacing.

| File | Grid and symmetry | Copy coordinates (mm) | Bodies | Volume (mm³) | Faces |
| --- | --- | --- | ---: | ---: | ---: |
| `sym_q3_dir1only.f3d` | `3 × 3`, direction one symmetric | `x = −5, 0, 5`; `y = 0, 10, 20` | 1 | `9555` | 48 |
| `sym_q3_dir2only.f3d` | `3 × 3`, direction two symmetric | `x = 0, 5, 10`; `y = −10, 0, 10` | 1 | `9546` | 51 |
| `sym_q3_both.f3d` | `3 × 3`, both symmetric | `x = −5, 0, 5`; `y = −10, 0, 10` | 1 | `9546` | 51 |
| `sym_q4_dir2only.f3d` | `2 × 4`, direction two symmetric | `x = 0, 5`; `y = −10, 0, 10, 20` | 1 | `9558` | 44 |

#### Symmetric extent pattern directions

Built through the Fusion API in Fusion `2706.1.17`. A `100 × 100 × 4 mm` plate (`x, y = −50..50 mm`) has a `1 × 6 mm` slot cut `1 mm` deep at `x = −0.5..0.5 mm`, `y = −3..3 mm`. One rectangular pattern of the cut uses distance type `Extent` (`20 mm` unless noted) and `Symmetric`, with direction one along the `X` construction axis and direction two along the `Y` construction axis; an unused direction has quantity `1`.

| File | Pattern configuration | Copy coordinates (mm) | Faces |
| --- | --- | --- | ---: |
| `sym_extent_q2.f3d` | Quantity `2` along `X` | `x = 0, 20` | 16 |
| `sym_extent_q4.f3d` | Quantity `4` along `X` | `x = −10, 0, 10, 20` | 26 |
| `sym_extent_q6.f3d` | Quantity `6` along `X` | `x = −40/3, −20/3, 0, 20/3, 40/3, 20` | 36 |
| `sym_extent_q7.f3d` | Quantity `7` along `X` | `x = −20, −40/3, −20/3, 0, 20/3, 40/3, 20` | 41 |
| `sym_extent_q8.f3d` | Quantity `8` along `X` | `x = −15..20` in steps of `5` | 46 |
| `sym_extent_q4_negative.f3d` | Quantity `4` along `X`, `Extent` `−20 mm` | `x = 10, 0, −10, −20` | 26 |
| `sym_extent_q5_dir2only.f3d` | Quantity `5` along `Y` in direction two (direction one quantity `1`) | `y = −20, −10, 0, 10, 20` | 31 |
| `sym_extent_q4x5.f3d` | `4` along `X` by `5` along `Y`, both symmetric | `x = −10, 0, 10, 20`; `y = −20, −10, 0, 10, 20` | 106 |

#### Suppressed instances

Built on a `40 × 40 × 5 mm` plate with a `4 mm` hole cut at `(10, 20) mm`, patterned with `Compute Optimized` at `6 mm` spacing. The API built each pattern, and instances were suppressed in the Fusion UI (`Edit Pattern > Suppression`). Fusion indexes instances from zero along direction one, then direction two.

| File | Grid and suppressed instances | Remaining copies / holes | Volume (mm³) | Faces |
| --- | --- | --- | ---: | ---: |
| `suppressed_two_instances.f3d` | Quantity `5` along `X`; instances `1` and `3` suppressed | Copies at `0, 12, 24 mm` | `7811.50` | 9 |
| `suppressed_grid_middle.f3d` | `3 × 3` along `X` and `Y`; instance `(1, 1)` suppressed | 8 holes | `7497.35` | 14 |
| `suppressed_grid_corner.f3d` | Same `3 × 3` grid as `suppressed_grid_middle.f3d`; instance `(2, 2)` suppressed | 8 holes | — | — |

#### Suppressed instances of symmetric directions

Built on an `80 × 80 × 5 mm` plate with a `4 mm` hole at `(40, 40) mm`, patterned with `Compute Optimized` at `6 mm` spacing; instances were suppressed in the Fusion UI. Each pattern leaves `1 body`.

| File | Grid and symmetry | Remaining or suppressed copies | Volume (mm³) | Faces |
| --- | --- | --- | ---: | ---: |
| `suppressed_symmetric_even.f3d` | `4` along `X`, `Symmetric` | Holes at `0` and `+12 mm` remain | `31874.34` | 8 |
| `suppressed_symmetric_direction_two.f3d` | `3 × 3`, direction two `Symmetric` | `(+6, −6)` and `(0, +6) mm` suppressed | `31560.18` | 13 |
| `suppressed_symmetric_both.f3d` | `3 × 3`, both `Symmetric` | `(−6, −6)` and `(+6, +6) mm` suppressed | `31560.18` | 13 |
| `suppressed_direction_two_only.f3d` | `4` along `Y` only | `+6` and `+18 mm` suppressed | `31874.34` | 8 |

### Component patterns

Built through the Fusion API in Fusion `2706.1.17` and exported without a cloud save. Component `A` holds a `40 × 30 × 10 mm` box and component `B` a small box. `B:1` stands at `(50, 0, 0) mm`, and one pattern repeats this occurrence with `Compute Adjust`. Fusion read back the position of each occurrence.

| File | Pattern | Copies of `B:1` (mm) |
| --- | --- | --- |
| `component_pattern_zero_spacing.f3d` | Rectangular, `3` at `20 mm` along `X` and `3` at `0 mm` in direction two | `B:4` and `B:7` at `x = 50`, `B:2`, `B:5` and `B:8` at `x = 70`, `B:3`, `B:6` and `B:9` at `x = 90` |
| `component_pattern_circular.f3d` | Circular, `4` over `360°` about the `Z` origin axis | `B:2` at `(0, 50)`, `B:3` at `(−50, 0)`, `B:4` at `(0, −50)` |

### Path patterns

Built through the Fusion API in Fusion `2706.1.17`. An `80 × 80 × 5 mm` plate has a `4 mm` hole cut at `(10, 10) mm`. A second Sketch on the top face holds a line from `(10, 10)` to `(40, 10) mm` and an arc from the end of the line to `(60, 30) mm`. The hole is patterned along these curves with `Compute Adjust`. The patterns of the `path_pattern_start_*` files are made in the Fusion UI.

| File | Pattern | Volume (mm³) | Faces |
| --- | --- | ---: | ---: |
| `path_pattern_oriented.f3d` | Quantity `4` at `15 mm` along the line and the arc, oriented along the path | `31748.67` | 10 |
| `path_pattern_symmetric.f3d` | Quantity `3` at `10 mm` along the line, `Symmetric`, start point `0.5` | `31811.50` | 9 |
| `path_pattern_start_extent.f3d` | Quantity `5` over an extent of `60 mm` along the line, start point `0.25` | `31685.84` | 11 |
| `path_pattern_start_chain.f3d` | Quantity `5` at `26 mm` along the line and the arc, start point `0.25` | `31685.84` | 11 |

### Circular patterns

#### Compute option

Built through the Fusion API in Fusion `2706.1.17`. A `40 × 40 × 5 mm` plate has a `4 mm` hole cut at `(10, 20) mm`, patterned around a construction axis normal to the top face at `(20, 20, 5) mm` with quantity `4`. Every fixture yields `1 body`, `7748.67 mm³`, and `10 faces` (4 holes).

| File | Angle and options |
| --- | --- |
| `circular_compute_optimized.f3d` | `360°`, `Compute Optimized` |
| `circular_compute_identical.f3d` | `360°`, `Compute Identical` |
| `circular_symmetric_optimized.f3d` | `90°` total, `Symmetric`, `Compute Optimized` |

#### Circular edge axis, face axis, sketch arc axis and negative angle

Built through the Fusion API in Fusion `2706.1.17` on an `80 × 80 × 5 mm` plate with a `4 mm` hole at `(20, 40) mm`, which the pattern repeats, and exported without a cloud save. Fusion read back the centre of each hole.

| File | Pattern | Holes of the pattern (mm) | Volume (mm³) |
| --- | --- | --- | ---: |
| `circular_axis_edge.f3d` | `2` over `180°` about the top circular edge of a boss (`12 mm` diameter, `4 mm` high) at `(40, 40) mm` | `(20, 40)`, `(60, 40)` | `32263.89` |
| `circular_axis_face.f3d` | `2` over `180°` about the cylindrical face of the same boss | `(20, 40)`, `(60, 40)` | `32263.89` |
| `circular_axis_sketch_arc.f3d` | `2` over `180°` about a sketch arc of `10 mm` radius about `(40, 40) mm` on the top face; the plate has the same boss | `(20, 40)`, `(60, 40)` | `32263.89` |
| `circular_negative_angle.f3d` | `3` over `−90°` about an upward construction axis through `(40, 40) mm` | `(20, 40)`, `(25.86, 54.14)`, `(40, 60)` | `31748.67` |

#### Sense of a positive circular angle

Built through the Fusion API in Fusion `2706.1.17` on a `5 mm` plate about the origin with a `4 mm` hole at `(30, 0) mm`, which the pattern repeats `3` times over `90°`, and exported without a cloud save. Fusion read back the axis entity and the centre of each hole.

| File | Axis | Holes of the pattern (mm) | Volume (mm³) |
| --- | --- | --- | ---: |
| `circular_axis_hole_wall.f3d` | Wall of a `10 mm` hole about the origin; the axis of its cylinder is `−Z` | `(30, 0)`, `(21.21, −21.21)`, `(0, −30)` | `31418.81` |
| `circular_axis_sketch_circle_down.f3d` | Sketch circle about the origin; the normal of its Sketch is `−Z` | `(30, 0)`, `(21.21, −21.21)`, `(0, −30)` | `31811.50` |

#### Suppressed circular instances

Built on an `80 × 80 × 5 mm` plate with a `4 mm` hole at `(55, 40) mm`, patterned with `Compute Optimized` about an axis through `(40, 40) mm` normal to the top face.

| File | Pattern configuration and suppressed angles | Remaining holes | Volume (mm³) | Faces |
| --- | --- | --- | ---: | ---: |
| `circular_suppressed.f3d` | `6` over `360°`; `180°` and `300°` suppressed | `0°, 60°, 120°, 240°` | `31748.67` | 10 |
| `circular_suppressed_symmetric.f3d` | `5` over `90°`, `Symmetric`; `−22.5°` and `+45°` suppressed | `−45°, 0°, +22.5°` | `31811.50` | 9 |

# SolidCraft: Open Items

This document lists the parts of the SolidCraft `.sc` and `.solidcraft` format that are open. The specification `solidcraft.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification and the decoder give now.
- **Need** — what settles the item.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification.

This document uses ASD-STE100 Simplified Technical English.

## 1. Container

### SC-01. Container versions after 1

**Question.** What do container markers after `solidcraft-container/1` change?

**Known.** A reader that knows version 1 keeps an unknown marker and every member that it does not read, and writes them back unchanged.

**Need.** The member set and the marker members of the next container version.

## 2. Feature history

### SC-02. Planes built from the model

**Question.** What frame does a sketch plane of type `midplane`, `two_edges`, `axis_point`, `three_points`, `tangent`, `along_path`, `perpendicular`, or `through_point` have?

**Known.** SolidCraft resolves these planes on the evaluated model state, from faces, edges, or points picked by name. A face plane and a construction plane built from fixed values store a frame, and the decoder uses it. For the other types the sketch placement is unresolved (`solidcraft/history.sketch-plane-unresolved`) and the record stays in the retained document.

**Need.** The frame of a named face or edge from the cache decoder.

### SC-03. Variable and spline fillet radii

**Question.** In which order do the stations of a fillet of style `variable` or `spline` run?

**Known.** SolidCraft places the stations per edge, from the end of the edge nearest the `start` position. The neutral stations run along an edge in its own direction, or along a chain from the start vertex of the first edge. The fillet is a native operation.

**Need.** The end vertices of each picked edge from the cache decoder.

### SC-04. Pattern, sweep, and coil forms that stay native

**Question.** What neutral form do these have: a mirror that joins its copies, a path pattern whose copies turn with the path, a sweep held by a direction or by rails, a loft whose rails stretch it, and a coil on a sketch profile?

**Known.** Each is a native operation. A pattern about a model face, edge, or construction axis uses the axis stored with it; a path pattern with `flip` or `orient` true stays native. A sweep carries its orientation (perpendicular or parallel), twist, and end scale; a sweep with `guide`, `taper`, `thin`, or non-empty `rails` stays native and reports `solidcraft/history.undecoded` until real files settle the JSON schema and direction conventions for those fields. A loft carries its rails with the default fit; a loft with `guides`, `centerline`, `start`, `end`, or `rail_fit` other than `scale` stays native.

**Need.** A design for each form, read against the neutral operation, to fix the operand and direction conventions.

### SC-05. Sketch curves and relations without a neutral form

**Question.** What are the pole convention of a periodic spline, the construction of a fit spline with tangent handles, and the neutral relations of the sketch pattern, slot, and arc-length constraints?

**Known.** A conic is the rational quadratic NURBS with the middle weight `rho / (1 - rho)`. A control spline with its own knots and weights is a NURBS entity. A periodic spline and a fit spline with handles have no sketch entity. The three constraint families are native relations.

**Need.** A design with a periodic spline, a design with tangent handles, and the operand order of each constraint family.

### SC-09. Sign of an axis distance

**Question.** Is the `value` of a `distance_x` or `distance_y` constraint a magnitude or the signed difference from `p` to `q`?

**Known.** Both readings agree where `q` lies on the side that the value names. The decoder takes a positive value as a magnitude and a negative value as a difference. The writer orders `p` and `q` so that a literal value is positive.

**Need.** A design whose `q` lies on the negative side of `p`.

### SC-10. Count of a centred rectangular run

**Question.** Does the count of a rectangular pattern run with the alignment `center` count the copies on each side or all copies?

**Known.** The decoder takes it as the copies on each side, and the count of a circular pattern as all copies.

**Need.** A design with a centred rectangular pattern and its evaluated bodies.

## 3. Presentation and application data

### SC-06. Application data without a neutral record

**Question.** Which neutral records hold the look of a whole component, the render setups, the metadata, the plugin data, the browser groups, and the placement of a canvas?

**Known.** A note is a PMI note, a canvas image is an embedded asset, and a point cloud is a neutral cloud placed in the design. A named view or a saved section is a saved view. Each other section is a retained record with identity and digest, and a rewrite keeps it.

**Need.** Neutral records for a placed image and the application settings.

## 4. Assembly

### SC-07. Joints without a neutral form

**Question.** What neutral form do these have: a joint whose snap is on geometry, or a joint of the pin-slot, planar, point-on-plane, point-on-line, or line-on-plane kind?

**Known.** A rigid, revolute, slider, cylindrical, ball, parallel, perpendicular, or angle joint maps to its neutral family. The angle of an angle joint is a tilt that the kind carries. An `axis` snap that names a decoded construction axis of the occurrence's component (by feature id or unique name) resolves to its connector frame; where both snaps name a datum plane or axis, `flip` false gives aligned z axes and `flip` true gives opposed z axes. A snap on a face or a circular edge needs the frame of that geometry in the evaluated model. The neutral point-on-axis family states the origin of the first connector against the axis of the second, the reverse of the SolidCraft point-on-line. The other kinds stay in the retained document (`solidcraft/assembly.joint-unresolved`). A joint link, a contact, a motion study, or a trace that names such a joint stays there also (`solidcraft/assembly.motion-undecoded`).

**Need.** The frame of a named face or edge from the cache decoder (SC-02), and a design for each other kind to fix its connector frames.

## 5. Earlier formats

### SC-08. Migration loss codes and unapplied name-mark steps

**Question.** How should the decoder record transfer losses for defaults synthesized while upgrading an earlier format, and for stored-name upgrade steps that are not applied?

**Known.** Upgrading an earlier document to the current format (`solidcraft.md` section 3.10, `src/migrate.rs`) synthesizes default values that the file did not store: the pre-format-6 XZ origin plane frame (`+X`, `+Z`, noted as `Derived` on `sketch.plane`), `participants` set to `["*"]` on non-sketch features in component designs before format 5 (`Inferred` on `feature.definition`), format-3 body look records with name `"Custom"` and opacity `1.0` (`Inferred` on `appearance.name` and `appearance.base_color` when not shared with an unmigrated look), and `through_all_by_direction` set to `true` on `extrude` features with `through_all: true` and no `to` target before format 52 (`Inferred` on `feature.definition`). Those upgrades carry exactness annotations, but no migration loss codes. The upgrade steps that only mark stored topology names (the legacy `?` mark on face names before format 14 and the piece order of a split) are not applied, so those stored names remain as written in the source document.

**Need.** Migration loss codes if required alongside exactness annotations, and a specification decision on whether stored-name upgrade marks belong in decoded native selections.

## 6. Pending format changes and cache reductions

### SC-4065. Unread `format_pending` change names

**Question.** What document schema, geometry, and constraint semantics do the ten unread format-58 `format_pending` changes define?

**Known.** `solidcraft.md` §3.14 lists eleven admitted `format_pending` names on format 58. Only `joint-lateral-offsets` is applied (`offset_xy` on joints). The remaining ten (`bounding-solid-side-margins`, `move-rotate-about-edge`, `render-coat-flakes`, `sketch-3d-constraints`, `sketch-3d-dimensions`, `sketch-3d-relations`, `sketch-reference-placements`, `step-import-solid-items`, `surface-sweep-exact-spline-path`, and `whole-profile-holes-share-a-curve`) stay in the retained document and report `solidcraft/document.pending-change-unread`.

**Need.** The schema and semantic definition of each pending change as it lands in a numbered format release.

### SC-4065A. Split-piece side inference from witness point

**Question.** Does a split-piece qualifier in a stored topology name carry an explicit side indicator relative to the splitting plane, or must readers always evaluate a saved witness point?

**Known.** When projecting split-piece references, the writer computes the signed distance of a saved witness point from the splitting plane normal and infers `+` or `-`, reporting `solidcraft/history.split-side-inferred`. If the witness lies within tolerance of the splitting plane, the projection fails.

**Need.** Specification of the stored split-piece side encoding and tie-breaking rule when a piece witness lies near the splitting plane.

### SC-4065B. Reduced cached procedural faces and intersection-edge carriers

**Question.** Which field conventions map `SCBREP05` blend, sweep, and placed revolution surface definitions and surface-intersection edge definitions to neutral carriers without falling back to their cached nets or leader curves?

**Known.** In the model cache (`solidcraft.md` §2.4), `blend`, `sweep`, `ball_patch`, and `placed_revolution` faces emit their NURBS net as the neutral carrier and report `solidcraft/geometry.blend-reduced`, `solidcraft/geometry.sweep-reduced`, `solidcraft/geometry.ball-patch-reduced`, or `solidcraft/geometry.revolution-reduced`. Surface-intersection edges emit their leader curve as carrier and report `solidcraft/geometry.curve-approximated`. The procedural definitions stay in the retained cache.

**Need.** The exact parameterization and field mapping for `SCBREP05` blend, sweep, placed revolution, and surface-intersection records against neutral procedural types.

### SC-4065C. Cap names of an extrude through all in both directions

**Question.** Which face names does SolidCraft give the two caps of an extrude with both `through_all` and `through_all2`?

**Known.** With `distance2`, the start cap is `bottom` or `top`. With one side, it is `start`. The reader and the writer name the caps of an extrude through all in both directions as those of one side.

**Need.** A document that picks a cap of an extrude through all in both directions.

## 7. Expression and pattern count conventions

### SC-11. Non-integer pattern count expressions

**Question.** When a pattern count expression evaluates to a non-integer value such as `2.4`, `2.6`, or `0.6`, does the evaluator round, truncate, clamp, or refuse it?

**Known.** The decoder rounds non-integer pattern count values to the nearest integer in `[1, u32::MAX]` and charges `solidcraft/history.pattern-count-rounded` when the evaluated value differs from the rounded integer by more than `1e-9`.

**Need.** A design containing rectangular, circular, and path patterns with count expressions `2.4`, `2.6`, and `0.6`, saved after evaluation, to compare the resulting instance counts or error.

### SC-12. Precedence of unit-named parameters after a number

**Question.** When a design defines a parameter whose name matches a unit name (for example `m` with expression `5`), does `2 m` evaluate as juxtaposed multiplication (`10`) or as a unit suffix (`2000 mm`)?

**Known.** Both unit suffixes and juxtaposed multiplication (`2 width`) are valid syntax. The decoder resolves a name that matches a defined parameter as the parameter both when it stands alone and when it follows a unitless number, and charges `solidcraft/history.unit-param-assumed` when a referenced expression contains such a name.

**Need.** A design defining a unitless parameter named `m` with value `5` and expressions `m`, `2 * m`, and `2 m`, evaluated to compare their resulting values.

### SC-13. Precedence of unary minus before exponentiation

**Question.** Does `-2^2` evaluate as `(-2)^2` (`+4`) or as `-(2^2)` (`-4`)?

**Known.** The decoder groups unary minus inside the power base (`(-2)^2 = +4`) and charges `solidcraft/history.power-sign-assumed` when an unparenthesized minus precedes `^`.

**Need.** A design defining a parameter with expression `-2^2`, evaluated to compare its stored value against `+4` and `-4`.

### SC-14. Revolve side of a profile spanning the axis

**Question.** When a partial revolve's profile crosses the revolution axis, does `SolidCraft` determine the side from the mean of the bounding curve endpoints or from the profile's area centroid?

**Known.** The decoder uses the mean of the endpoints of the curves bounding the chosen profiles (`docs/formats/solidcraft.md`) and charges `solidcraft/history.revolve-side-assumed` when a partial revolve's profile spans the axis.

**Need.** A partial-turn design whose profile spans the revolution axis with one side subdivided into many short edges, saved after evaluation, to compare against the endpoint mean and the area centroid.

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# IDX open items

### IDX-01. Stackup layer definitions and rigid-flex bend areas

**Question.** How do IDX v4.0 and v4.5 `LAYER_STACKUP` and `BEND_AREA` items encode per-layer dielectric thickness, copper weight, bend axis line, bend radius, and bend angle across ECAD exporters?

**Known.** `EDMDItem` elements carry `geometryType="LAYER_STACKUP"` or `geometryType="BEND_AREA"` together with `EDMDCurveSet2d` profiles and `EDMDUserSimpleProperty` / `EDMDLengthProperty` entries. The decoder now extracts dielectric thickness, copper thickness/weight, layer type/order, bend radius, bend angle, bend side, and neutral factor into structured `idx.stackup.*` and `idx.bend.*` attributes alongside lowered bend axis/outline bodies.

**Need.** Export a rigid-flex 4-layer board with one 90-degree bend zone as IDX v4.5 and confirm property key names and bend axis conventions across ECAD exporters against the board stackup table and bend parameters.

### IDX-02. Negative-radius `EDMDArc` and bottom-side `d2` reflection conventions

**Question.** Do IDX v2.x and v3.x exporters encode bottom-side component placement with a 2D reflection (`det(xx, xy; yx, yy) = -1`) in `TransformationType="d2"` or with a 3D 180-degree rotation in `TransformationType="d3"`, and when is a negative `<Radius>` emitted on `EDMDArc`?

**Known.** `EDMDTransformation` stores a 2x2 or 3x3 linear matrix and translation `(tx, ty[, tz])`, while `EDMDArc` stores `<StartPoint>`, `<EndPoint>`, `<Radius>`, and `<IsCCW>`. The decoder now promotes orthogonal `d2` reflections (`R^T R = I`, `det = -1`) to right-handed 3D bottom-side transforms (`z_axis = (0, 0, -1)`, `det(3x3) = +1`), selects the >180-degree major arc for negative `<Radius>`, and lowers parameterized `EDMDEllipse` and `EDMDBSplineCurve` wire profiles.

**Need.** Export a two-sided board with one asymmetric component on the top side, one on the bottom side, and a board cutout containing an arc larger than 180 degrees in both IDX v3.0 and v4.5, then compare the emitted `<Transformation>` matrices and `<EDMDArc>` fields.

### IDX-03. Incremental `SendChanges` transaction history and delta application

**Question.** How do multi-step `SendChanges` transaction chains reference baseline `EDMDIdentifier` sequences when modifying, moving, or deleting individual `EDMDItemInstance` or `EDMDShapeElement` records?

**Known.** `<ProcessInstruction xsi:type="SendChanges">` records `<Transaction>`, `<Actor>`, `<Changes>`, `<NewItem>`, `<ModifiedItem>`, `<DeletedItem>`, `<Accept>`, and `<Reject>` elements referencing `<Body>` items by `EDMDIdentifier` and XML `id`. The decoder now captures structured transaction IDs, counts, referenced XML IDs, identifier sequences, and derived state in `SourceMeta` attributes while continuing to emit `idx/transaction.incremental-not-modeled` on standalone delta files.

**Need.** Generate a baseline `SendInformation` file followed by two sequential `SendChanges` files (one moving a component and adding a cutout, one rejecting the cutout and accepting the move) and trace identifier sequence increments across the chain.

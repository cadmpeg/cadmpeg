# CADIR next version: assembly constraint sets on existing occurrences

Add an assembly operation to the next version of CADIR that applies multiple relations to existing occurrences as a single feature, leaving CADIR v11 unchanged.

## Problem statement

`design::ops::shared::Joint` models a single relation between two connectors (`JointConnector::Entity` accepts face selections), and `JointKind::Coincident { offset }`, `Concentric`, and `Angle { angle, limits }` already cover planar, coaxial, and angular constraints. However, `FeatureDefinition.operation` accepts only one `FeatureOperation`, and CADIR v11 has no operation that groups multiple relations on existing occurrences into a single feature.

## Existing assembly operations

| Operation | Behavior | Why it cannot represent a constraint set |
| --- | --- | --- |
| `Joint` (`FeatureOperation::Joint`) | Applies one `Joint` relation. | Cannot group multiple relations into a single feature. |
| `Place` (`Place.constraints`) | Stores `Vec<Joint>` when creating and placing an occurrence. | Participates in occurrence creation, so reusing it for a later constraint feature between two existing occurrences alters feature semantics. |
| `RigidGroup` | Fixes all relative motion between participants. | Eliminates degrees of freedom that planar and cylindrical constraints leave open. |
| `AssemblyContext` | Selects participants and affected scopes. | Contains no geometric relations. |

Grouping separate `Joint` features inside a container also fails: a container produces separate feature results or an ordered cumulative history rather than one feature with a single suppression state and a single solved result.

## Required F3D source semantics

An F3D `GeometricRelationship` scope imposes the following requirements:

- **Cardinality and operands:** Each scope defines one to three constraints across two operands.
- **Moved operand:** Operation tables identify which operand moves independent of operand pick order, and record a single absolute world pose after all constraints in the scope are applied.
- **Per-constraint bindings:** Each constraint has its own scalar owner and face selections.
- **Units and linear codes:** Linear code `5` relates planar faces, linear code `3` relates cylindrical faces, linear offsets use centimetres, and angular relations use radians.
- **Why lossy alternatives fail:** Mapping only one relation drops decoded constraints; mapping to a rigid joint removes degrees of freedom; mapping to `Place` alters occurrence creation semantics; and splitting into independent timeline features invents source feature identities and intermediate solve boundaries absent from the scope.

## Proposed next-version operation

Add `FeatureOperation::ConstraintSet` containing a nonempty ordered collection of `Joint` relations, reusing existing connector, selection, alignment, dimension, and native-option types:

- Keep feature identity, suppression, and rollback at the set boundary.
- Identify the moved occurrence by an occurrence path, and store its solved absolute world pose at the set boundary in the existing evaluation pose map rather than adding a second pose representation.
- Define offset sign and connector order explicitly: a planar offset uses the stationary operand's normal with the stored flip applied.
- Settle the nonzero-offset interpretation for cylindrical constraints before choosing `Concentric`, because `Concentric` has no offset field.
- Preserve unsupported relation forms as native data and report a codec loss.

## Acceptance criteria

- Verify with synthetic records covering single and multiple planar, cylindrical, and angular constraints, both moved-operand positions, flip states, scalar bindings, face contexts, and a single solved pose after the complete set.
- Verify that suppression and rollback act on the set as one feature.
- Preserve unknown relation forms as native data and report each omitted neutral relation.

The current F3D native payload remains the lossless carrier for the decoded constraint set; this proposal adds no v11 fields and changes no decoder behavior.

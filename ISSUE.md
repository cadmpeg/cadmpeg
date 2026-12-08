# CADIR next version: assembly constraint sets on existing occurrences

Add an assembly operation that applies several relations to existing occurrences as one feature. Keep CADIR v11 unchanged.

## Existing types

`design::ops::shared::Joint` represents one relation between two connectors. `JointConnector::Entity` accepts face selections. `JointKind::Coincident { offset }`, `Concentric`, and `Angle { angle, limits }` provide the leaf relations needed for planar, coaxial, and angular constraints. CADIR v11 has these leaf types; the missing type is a constraint-set operation.

`FeatureDefinition.operation` holds one operation. `FeatureOperation::Joint` holds one `Joint`. The assembly operation that holds `Vec<Joint>` is `Place.constraints`. `Place` places an occurrence and participates in occurrence creation. It cannot represent a later constraint feature on two existing occurrences without changing that feature's meaning. `RigidGroup` fixes all relative motion; planar and cylindrical constraints leave motion free. `AssemblyContext` selects participants and effects; it holds no relations.

A container holds features with separate results or an ordered cumulative history. It does not make several joint operations one feature with one suppression state and one solved result.

## Required source semantics

An F3D `GeometricRelationship` scope holds one to three constraints on two operands. Its operation tables identify the moved operand and store one absolute world pose after all constraints in the scope. Each constraint has its own scalar owner and face selections. Linear code 5 relates planar faces; code 3 relates cylindrical faces. Angular relations store radians. Linear offsets use centimetres. The operand pick order does not identify the moved operand.

Mapping only one relation omits decoded constraints. Mapping the scope to a rigid joint removes freedoms. Mapping it to `Place` changes occurrence placement and creation semantics. Splitting it into independent timeline features introduces source feature identities and intermediate solve boundaries that the scope does not store.

## Proposed next-version operation

Add `FeatureOperation::ConstraintSet` with a nonempty ordered collection of `Joint` relations. Reuse the existing connector, selection, alignment, dimension, and native-option types. Keep feature identity, suppression, and rollback at the set boundary. Identify the moved occurrence by an occurrence path. Store its solved absolute world pose in the evaluation state at that boundary, using the existing pose map rather than a second pose representation.

Define offset sign and connector order explicitly. A planar offset uses the normal of the stationary operand, with the stored flip applied. Settle the cylindrical nonzero-offset interpretation before selecting `Concentric`: that variant carries no offset. Preserve unsupported relation forms as native data with a codec loss.

## Acceptance

Use synthetic records to verify single and multiple planar, cylindrical, and angular constraints; both moved-operand positions; flip states; scalar bindings; face contexts; and one solved pose after the complete set. Verify suppression and rollback act on the set as one feature. Keep unknown forms native and report each omitted neutral relation.

The current F3D native payload remains the lossless carrier for the decoded constraint set. This proposal adds no v11 fields and changes no decoder behavior.

// SPDX-License-Identifier: Apache-2.0
//! Design operations from the operation records.
//!
//! An operation is typed where its record establishes the kind. A stored
//! operand the record does not read marks the feature `unstated`.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::topology::Unstated;

use super::datums;
use crate::operation::{Operation, ToolBody};

/// The design operation and whether the feature leaves a stored operand unread.
pub(super) struct Stated {
    pub(super) operation: FeatureOperation,
    pub(super) unstated: Option<Unstated>,
}

/// The design operation of `operation` at `at`.
///
/// A principal plane whose datum cannot be built is an unresolved datum and
/// is marked: the plane was read and not stated.
pub(super) fn design(operation: &Operation, at: Anchor) -> Result<Stated, CodecError> {
    let unread = operation.unread_operand();
    let (mapped, unread) = match operation {
        Operation::Sketch { sketch } => (FeatureOperation::Sketch(sketch.clone()), unread),
        Operation::Principal { plane } => match datums::principal(*plane, at) {
            Some(datum) => (datum, false),
            None => (FeatureOperation::unresolved(OperationFamily::Datum), true),
        },
        Operation::ReferencePlane => (FeatureOperation::unresolved(OperationFamily::Datum), unread),
        Operation::Combine {
            op,
            tool: Some(tool),
        } => (combine(op.clone(), tool)?, unread),
        Operation::Combine { tool: None, .. } => (
            FeatureOperation::unresolved(OperationFamily::Combine),
            unread,
        ),
        Operation::Family { family } => (FeatureOperation::unresolved(*family), unread),
        Operation::Native { class } => (native(class)?, unread),
        Operation::Unread => (native(PLACEHOLDER_CLASS)?, unread),
    };
    Ok(Stated {
        operation: mapped,
        unstated: unread.then_some(Unstated::Members),
    })
}

/// The class of the native placeholder for a member whose record is unread.
const PLACEHOLDER_CLASS: &str = "feature";

fn native(class: &str) -> Result<FeatureOperation, CodecError> {
    let kind = CodecName::new(&cadmpeg_ir::codec_id!("catia"), class)
        .ok_or_else(|| CodecError::malformed("CATIA compact class name is blank"))?;
    Ok(FeatureOperation::Native {
        kind,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })
}

/// The Boolean whose tool is `tool`: it targets the body it sits in, and
/// picks the tool's result at the tool's rollback position.
fn combine(
    op: cadmpeg_ir::design::options::BooleanOp,
    tool: &ToolBody,
) -> Result<FeatureOperation, CodecError> {
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("catia"),
            value: NativeNameValue::Text(
                NonBlankString::new(tool.object_record.clone())
                    .ok_or_else(|| CodecError::malformed("CATIA tool record name is blank"))?,
            ),
        }),
        domain: None,
        witness: None,
        resolved: None,
    };
    Ok(FeatureOperation::Combine(Box::new(Combine {
        target: Some(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }),
        tools: Selection {
            at: Anchor::Pinned(Position::After(Member::Container(tool.container.clone()))),
            picks: Picks::Named(Members::new(vec![pick]).map_err(CodecError::malformed)?),
            native: None,
        },
        op: Some(op),
        tools_after: Some(ToolDisposition::Absorbed),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ids::ContainerId;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{Anchor, Picks};
    use cadmpeg_ir::features::{PrincipalPlane, SketchFeatureBinding, UnresolvedFamily};
    use cadmpeg_ir::sketches::SketchId;
    use cadmpeg_ir::topology::Unstated;

    use super::*;
    use crate::operation::ToolBody;

    fn sketch() -> SketchId {
        SketchId::mint("catia:outer:sketch#0000000000-0000000001").unwrap()
    }

    fn tool() -> ToolBody {
        ToolBody {
            object_record: "catia:outer:object#tool".to_owned(),
            container: ContainerId::mint("catia:outer:container#tool").unwrap(),
        }
    }

    fn stated(operation: &Operation) -> Stated {
        design(operation, Anchor::Current).unwrap()
    }

    #[test]
    fn a_sketch_is_typed_and_its_unread_entities_mark_the_feature() {
        let sketch = sketch();
        let operation = Operation::Sketch {
            sketch: sketch.clone(),
        };
        let stated = stated(&operation);
        assert_eq!(stated.operation, FeatureOperation::Sketch(sketch.clone()));
        assert_eq!(stated.unstated, Some(Unstated::Members));
        assert_eq!(
            operation.arena(),
            Some(cadmpeg_ir::features::FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch)),
            })
        );
    }

    #[test]
    fn a_principal_plane_is_typed_and_stated() {
        let operation = Operation::Principal {
            plane: PrincipalPlane::Top,
        };
        let stated = stated(&operation);
        assert!(matches!(stated.operation, FeatureOperation::Datum(_)));
        assert!(stated.unstated.is_none());
        assert_eq!(
            operation.arena(),
            Some(
                cadmpeg_ir::features::FeatureOperation::DatumPrincipalPlane {
                    plane: PrincipalPlane::Top,
                }
            )
        );
    }

    #[test]
    fn a_reference_plane_stays_an_unresolved_datum_and_is_marked() {
        let operation = Operation::ReferencePlane;
        let stated = stated(&operation);
        assert!(matches!(
            stated.operation,
            FeatureOperation::Unresolved {
                family: OperationFamily::Datum,
                ..
            }
        ));
        assert_eq!(stated.unstated, Some(Unstated::Members));
        assert_eq!(
            operation.arena(),
            Some(cadmpeg_ir::features::FeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumPlane,
            })
        );
    }

    #[test]
    fn a_combine_with_a_read_tool_is_typed_and_unmarked() {
        let operation = Operation::Combine {
            op: BooleanOp::Join,
            tool: Some(tool()),
        };
        let stated = stated(&operation);
        let FeatureOperation::Combine(combine) = stated.operation else {
            panic!("a combine");
        };
        assert_eq!(combine.op, Some(BooleanOp::Join));
        assert!(matches!(
            combine.target.as_ref().map(|target| &target.picks),
            Some(Picks::Unread)
        ));
        assert!(matches!(combine.tools.picks, Picks::Named(_)));
        assert!(stated.unstated.is_none());
        assert!(operation.arena().is_none());
    }

    #[test]
    fn a_combine_whose_tool_is_unread_is_unresolved_and_marked() {
        let operation = Operation::Combine {
            op: BooleanOp::Cut,
            tool: None,
        };
        let stated = stated(&operation);
        assert!(matches!(
            stated.operation,
            FeatureOperation::Unresolved {
                family: OperationFamily::Combine,
                ..
            }
        ));
        assert_eq!(stated.unstated, Some(Unstated::Members));
        assert!(operation.arena().is_none());
    }

    #[test]
    fn a_known_family_whose_operands_are_unread_stays_unresolved_and_is_marked() {
        let operation = Operation::Family {
            family: OperationFamily::Extrude,
        };
        let stated = stated(&operation);
        assert!(matches!(
            stated.operation,
            FeatureOperation::Unresolved {
                family: OperationFamily::Extrude,
                ..
            }
        ));
        assert_eq!(stated.unstated, Some(Unstated::Members));
        assert!(operation.arena().is_none());
    }

    #[test]
    fn a_class_with_no_family_is_native_and_unmarked() {
        let operation = Operation::Native {
            class: "RelationSet".to_owned(),
        };
        let stated = stated(&operation);
        let FeatureOperation::Native { kind, .. } = stated.operation else {
            panic!("a native operation");
        };
        assert_eq!(kind.as_str(), "catia:RelationSet");
        assert!(stated.unstated.is_none());
        assert!(operation.arena().is_none());
    }

    #[test]
    fn an_unread_member_is_a_native_placeholder_and_is_marked() {
        let operation = Operation::Unread;
        let stated = stated(&operation);
        let FeatureOperation::Native { kind, .. } = stated.operation else {
            panic!("a native operation");
        };
        assert_eq!(kind.as_str(), "catia:feature");
        assert_eq!(stated.unstated, Some(Unstated::Members));
        assert!(operation.arena().is_none());
    }
}

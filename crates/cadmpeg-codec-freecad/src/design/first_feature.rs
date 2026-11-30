// SPDX-License-Identifier: Apache-2.0
//! Boolean operation of the first solid feature of a `PartDesign` body.

use super::{
    body_membership_property, is_body, is_boolean, is_dress_up, is_pattern, is_primitive,
    is_stored_geometry_feature, nonempty_link, property,
};
use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::sweeps::{SolidSweepOperation, SweepShape};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, HashMap};

use super::extrude::{ReadBoolean, ReadExtrude};

fn is_solid_feature(kind: &str) -> bool {
    let Some(name) = kind.strip_prefix("PartDesign::") else {
        return false;
    };
    is_primitive(kind)
        || is_stored_geometry_feature(kind)
        || is_boolean(kind)
        || is_dress_up(kind)
        || is_pattern(kind)
        || name == "FeatureBase"
        || name.starts_with("Additive")
        || name.starts_with("Subtractive")
        || matches!(
            name,
            "Pad" | "Pocket" | "Revolution" | "Groove" | "Loft" | "Pipe" | "Hole"
        )
}

fn link_is_empty(properties: &[&PropertyRecord], name: &str) -> bool {
    property(properties, name).is_none_or(|property| {
        property.type_name == "App::PropertyLink"
            && property
                .links()
                .iter()
                .all(|link| !nonempty_link(link.as_ref()))
    })
}

fn boolean_of(operation: &FeatureOperation) -> Option<BooleanOp> {
    match operation {
        FeatureOperation::Extrude { op, .. }
        | FeatureOperation::Revolve { op, .. }
        | FeatureOperation::Primitive { op, .. }
        | FeatureOperation::Loft { op, .. }
        | FeatureOperation::HelicalSweep { op, .. } => Some(*op),
        FeatureOperation::Sweep {
            shape: SweepShape::Solid { op, .. },
            ..
        } => Some(BooleanOp::from(*op)),
        FeatureOperation::Hole { .. } => Some(BooleanOp::Cut),
        _ => None,
    }
}

fn set_additive_operation(operation: &mut FeatureOperation, starts_body: bool) {
    let additive_op = if starts_body {
        BooleanOp::NewBody
    } else {
        BooleanOp::Join
    };
    match operation {
        FeatureOperation::Extrude { op, .. }
        | FeatureOperation::Revolve { op, .. }
        | FeatureOperation::Primitive { op, .. }
        | FeatureOperation::Loft { op, .. }
        | FeatureOperation::HelicalSweep { op, .. } => *op = additive_op,
        FeatureOperation::Sweep {
            shape: SweepShape::Solid { op, .. },
            ..
        } => {
            *op = if starts_body {
                SolidSweepOperation::NewBody
            } else {
                SolidSweepOperation::Join
            };
        }
        _ => {}
    }
}

/// Whether each solid member is the first solid of an empty body.
pub(super) fn starting_members<'a>(
    objects: &'a [ObjectRecord],
    properties_by_owner: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
) -> HashMap<&'a str, bool> {
    let kinds = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .collect::<HashMap<_, _>>();
    let mut starts_body = HashMap::new();
    for body in objects.iter().filter(|object| is_body(&object.type_name)) {
        let owned = properties_by_owner
            .get(body.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some(group) = body_membership_property(owned) else {
            continue;
        };
        for (index, member) in group
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
            .filter(|member| kinds.get(member).is_some_and(|kind| is_solid_feature(kind)))
            .enumerate()
        {
            let own = properties_by_owner
                .get(member)
                .map_or(&[][..], Vec::as_slice);
            starts_body.insert(
                member,
                index == 0
                    && link_is_empty(owned, "BaseFeature")
                    && link_is_empty(own, "BaseFeature"),
            );
        }
    }
    starts_body
}

/// Records whose boolean is already the value after the first-solid rewrite.
pub(super) struct Rewritten<'a> {
    pub(super) extrudes: &'a BTreeMap<FeatureId, ReadExtrude>,
    pub(super) revolves: &'a BTreeMap<FeatureId, super::revolve::ReadRevolve>,
    pub(super) lofts: &'a BTreeMap<FeatureId, super::loft::ReadLoft>,
    pub(super) pipes: &'a BTreeMap<FeatureId, super::pipe::ReadPipe>,
}

pub(super) fn bind_first_features(
    ir: &mut CadIr,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
    recorded: &Rewritten<'_>,
    losses: &mut Vec<LossNote>,
) {
    let starts_body = starting_members(objects, properties_by_owner);
    for feature in &mut ir.model.features {
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some(&starts) = starts_body.get(native) else {
            continue;
        };
        // These records already carry the boolean after this rewrite.
        if let Some(removal) = recorded_removal(recorded, &feature.id, starts) {
            if removal {
                losses.push(
                    FreecadLossCode::FeatureRemovalWithoutBase
                        .note(format!("{native} starts a removal from an empty body")),
                );
            }
            continue;
        }
        let mut removal = false;
        feature.evaluation.edit(|definition, _| {
            let (FeatureDefinition::Operation(operation)
            | FeatureDefinition::PostProcess { operation, .. }) = definition;
            match boolean_of(operation) {
                Some(BooleanOp::Join | BooleanOp::NewBody) => {
                    set_additive_operation(operation, starts);
                }
                Some(BooleanOp::Cut | BooleanOp::Intersect) => removal = starts,
                _ => {}
            }
        });
        if removal {
            losses.push(
                FreecadLossCode::FeatureRemovalWithoutBase
                    .note(format!("{native} starts a removal from an empty body")),
            );
        }
    }
}

/// `Some` when this feature's record already applied the rewrite. The bool is
/// whether that record is a cut starting an empty body.
fn recorded_removal(recorded: &Rewritten<'_>, id: &FeatureId, starts: bool) -> Option<bool> {
    if let Some(read) = recorded.extrudes.get(id) {
        return Some(read.removal_without_base);
    }
    if let Some(read) = recorded.revolves.get(id) {
        return Some(starts && read.boolean == ReadBoolean::Cut);
    }
    if let Some(read) = recorded.lofts.get(id) {
        return Some(starts && read.boolean == ReadBoolean::Cut);
    }
    recorded
        .pipes
        .get(id)
        .map(|read| starts && read.boolean == Some(ReadBoolean::Cut))
}

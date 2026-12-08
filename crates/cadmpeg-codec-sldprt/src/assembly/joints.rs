// SPDX-License-Identifier: Apache-2.0
//! The design scope of a `SolidWorks` assembly (`docs/formats/sldprt.md`
//! §11.3).
//!
//! The root assembly is one scope whose ordered timeline holds a `Joint`
//! feature for each mate that relates one face of a component to one face of
//! another component. The reader states a face by the surface string that the
//! mate stores, in the context of the occurrence of its component. It does not
//! resolve the string to a face of a decoded body.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection,
    StepRef,
};
use cadmpeg_ir::ids::{Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::CadIr;

use super::mates::sides::MateSide;
use super::mates::{MateAlignment, MateRecord};

/// The wrapper classes of a side that holds a face.
const FACE_CLASSES: [&str; 2] = ["moPlaneRef_w", "moCylinderRef_w"];
/// The number of sides of a mate that a joint relates.
const JOINT_SIDES: usize = 2;

/// One mate that is a joint.
struct Stated<'a> {
    record: &'a MateRecord,
    joint: Joint,
    owners: [OccurrenceId; 2],
}

/// Add the design scope of the root assembly to `ir` from the mate `records`,
/// and return the number of joints. An assembly none of whose mates is a joint
/// states no scope.
///
/// # Errors
///
/// A resource refusal, or a design record the IR refuses.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &[MateRecord],
) -> Result<usize, CodecError> {
    let single_configuration = records.first().is_some_and(|first| {
        records
            .iter()
            .all(|r| r.configuration == first.configuration)
    });
    let stated = records
        .iter()
        .filter(|_| single_configuration)
        .filter_map(stated)
        .collect::<Vec<_>>();
    let Some(root) = stated.first().and_then(|first| owner(ir, &first.owners[0])) else {
        return Ok(0);
    };
    let placed = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == root)
        .map(|definition| definition.occurrences.iter().collect::<BTreeSet<_>>())
        .unwrap_or_default();
    let stated = stated
        .into_iter()
        .filter(|joint| joint.owners.iter().all(|owner| placed.contains(owner)))
        .collect::<Vec<_>>();
    if stated.is_empty() {
        return Ok(0);
    }
    ctx.charge_entities(
        u64_from_index(stated.len()) + 2,
        "SolidWorks assembly design",
    )?;
    let count = stated.len();
    let mut features = Vec::with_capacity(count);
    for joint in stated {
        features.push(feature(joint)?);
    }
    let container_id = ContainerId::mint("sldprt:assembly:container#joints")
        .map_err(|_| CodecError::malformed("the joint container id is not an id"))?;
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: container_id.clone(),
        kind: OrderedKind::Timeline,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    ir.design.features.extend(features);
    // A scope that the component mirrors of the root already state takes this
    // timeline as one more root; a definition holds at most one scope.
    if let Some(scope) = ir
        .design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == root)
    {
        scope.roots.push(container_id);
        return Ok(count);
    }
    let spanned = ir.spanned_definitions(&root);
    let unproduced = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| definition.bodies.iter().cloned())
        .collect();
    ir.design.scopes.push(DesignScope {
        definition: root,
        roots: vec![container_id],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced,
        unstated: None,
    });
    Ok(count)
}

/// The identity of the native mate record `id`.
fn identity(id: &str) -> Result<Identity, CodecError> {
    Identity::new(id).map_err(CodecError::malformed)
}

/// The definition that holds `occurrence`.
fn owner(ir: &CadIr, occurrence: &OccurrenceId) -> Option<ProductDefinitionId> {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.occurrences.contains(occurrence))
        .map(|definition| definition.id.clone())
}

fn feature(stated: Stated<'_>) -> Result<Feature, CodecError> {
    let key = stated
        .record
        .id
        .split_once('#')
        .map_or(stated.record.id.as_str(), |(_, key)| key);
    let id = FeatureId::mint(format!("sldprt:assembly:feature#{key}"))
        .map_err(|_| CodecError::malformed("the mate id is not a feature id"))?;
    Ok(Feature {
        unstated: None,
        id,
        name: Some(stated.record.name.clone()),
        suppressed: stated.record.suppressed.map(Dimension::Literal),
        definition: FeatureDefinition {
            operation: FeatureOperation::Joint(Box::new(stated.joint)),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: Some(identity(&stated.record.id)?),
    })
}

/// The joint of `record`, where the record states two faces of two
/// components and a mate class that the IR has a joint kind for.
fn stated(record: &MateRecord) -> Option<Stated<'_>> {
    let kind = kind(record)?;
    if record.operand_count != Some(2) || record.sides.len() != JOINT_SIDES {
        return None;
    }
    let first = face(record, &record.sides[0])?;
    let second = face(record, &record.sides[1])?;
    let mut native_options = NativeOptions::new();
    if let Some(lock) = record.lock_rotation {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:lock_rotation"),
            NativeOption::Bool(Dimension::Literal(lock)),
        );
    }
    if let Some(flip) = record.dimension_flip {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:dimension_flip"),
            NativeOption::Bool(Dimension::Literal(flip)),
        );
    }
    let alignment = match record.alignment? {
        MateAlignment::None => None,
        MateAlignment::Aligned => Some(Alignment::Aligned),
        MateAlignment::AntiAligned => Some(Alignment::Opposed),
    };
    let owners = [first.0.clone(), second.0.clone()];
    Some(Stated {
        record,
        joint: Joint {
            connectors: [connector(first)?, connector(second)?],
            kind,
            alignment,
            native_options,
            source_settings: NativeOptions::new(),
        },
        owners,
    })
}

/// The joint kind of the mate class of `record`.
fn kind(record: &MateRecord) -> Option<JointKind> {
    Some(match record.class.as_deref()? {
        "moMateCoincident" => JointKind::Coincident { offset: None },
        "moMateConcentric" => JointKind::Concentric,
        "moMateParallel" => JointKind::Parallel,
        "moMatePerpendicular" => JointKind::Perpendicular,
        "moMateTangent" => JointKind::Tangent { contact: None },
        "moMateDistanceDim_c" => JointKind::Distance {
            distance: Some(Dimension::Literal(Length::new(record.distance?.get())?)),
            limits: None,
        },
        "moMatePlanarAngleDim_c" => JointKind::Angle {
            angle: Some(Dimension::Literal(Angle::new(record.angle?.get())?)),
            limits: None,
        },
        _ => return None,
    })
}

/// The occurrence and the surface string of a listed face side with one
/// component.
fn face<'a>(record: &'a MateRecord, side: &'a MateSide) -> Option<(&'a OccurrenceId, &'a str)> {
    let [instance] = side.instances.as_slice() else {
        return None;
    };
    let [surface] = side.surfaces.as_slice() else {
        return None;
    };
    if !side.listed
        || !side.features.is_empty()
        || !side
            .class
            .as_deref()
            .is_some_and(|class| FACE_CLASSES.contains(&class))
    {
        return None;
    }
    let occurrence = record
        .components
        .iter()
        .find(|component| &component.instance == instance)?
        .occurrence
        .as_ref()?;
    Some((occurrence, surface))
}

/// The connector that picks the face named `surface` of `occurrence`.
fn connector(face: (&OccurrenceId, &str)) -> Option<JointConnector> {
    let (occurrence, surface) = face;
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence.clone()),
            configuration: None,
        }]))),
        native: Some(NativeName::text(
            cadmpeg_ir::codec_id!("sldprt"),
            NonBlankString::new(surface)?,
        )),
        domain: None,
        witness: None,
        resolved: None,
    };
    Some(JointConnector::Entity(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).ok()?),
        native: None,
    }))
}

#[cfg(test)]
mod tests;

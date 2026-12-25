// SPDX-License-Identifier: Apache-2.0
//! `Draft` clones: one object placed again.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::transform::Transform;

use super::feature::ReadFeature;
use super::operand::Links;
use super::operation::ReadOperation;
use super::stored_shape::StoredShapes;
use super::{bool_selector, property, vector_property, PropertyRecord};
use crate::native::ObjectRecord;

/// A clone, or why it stays native.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadClone {
    /// The scalar properties of the object, by name.
    pub(super) parameters: BTreeMap<NonBlankString, String>,
    pub(super) copy: Result<ReadCopy, &'static str>,
}

/// The object that a clone copies.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadCopy {
    pub(super) source: FeatureId,
    /// From the place of the source to the place of the clone.
    pub(super) moved: Transform,
}

const NO_SOURCE: &str = "it does not link one object of the design";
const SCALED: &str = "it has a scale other than 1, or one that is not read";
const FUSED: &str = "it fuses its copies or makes a compound of them";
const NO_PLACEMENT: &str = "its placement or that of its source is not read";
const NO_SHAPE: &str = "its shape or that of its source is not decoded";
const NO_MATCH: &str = "its stored shape is not that of its source at its placement";

/// Whether `object` is a `Draft` clone outside a CAM job: a
/// `Part::FeaturePython` whose `Proxy` names the class. A clone with a
/// `PathResource` is a resource of a job, which the process states.
pub(super) fn is_clone(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    object.type_name == "Part::FeaturePython"
        && property(properties, "PathResource").is_none()
        && property(properties, "Proxy").is_some_and(names_clone)
}

fn names_clone(proxy: &PropertyRecord) -> bool {
    proxy.type_name == "App::PropertyPythonObject"
        && proxy.values().iter().any(|value| {
            value.attributes.get("class").map(String::as_str) == Some("Clone")
                && value.attributes.get("module").map(String::as_str) == Some("draftobjects.clone")
        })
}

/// The objects of `objects` that are clones outside a CAM job.
pub(crate) fn clones<'a>(
    objects: &'a [ObjectRecord],
    properties: &[PropertyRecord],
) -> HashSet<&'a str> {
    let named = properties
        .iter()
        .filter(|property| property.name == "Proxy" && names_clone(property))
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    if named.is_empty() {
        return HashSet::new();
    }
    let mut owned = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        if named.contains(property.owner.as_str()) {
            owned
                .entry(property.owner.as_str())
                .or_default()
                .push(property);
        }
    }
    objects
        .iter()
        .filter(|object| {
            owned
                .get(object.id().as_str())
                .is_some_and(|owned| is_clone(object, owned))
        })
        .map(|object| object.id().as_str())
        .collect()
}

/// The clone of `owned`. `settle` compares it with its stored shape.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<ReadClone, CodecError> {
    Ok(ReadClone {
        parameters: super::native_parameters(ctx, owned)?,
        copy: read_copy(ctx, owned, links, properties_by_owner)?,
    })
}

fn read_copy(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<Result<ReadCopy, &'static str>, CodecError> {
    let selection = property(owned, "Objects").map(|property| links.selection(property));
    let Some([Some(link)]) = selection.as_ref().map(|read| read.links.as_slice()) else {
        return Ok(Err(NO_SOURCE));
    };
    let Some(target) = link.target.as_ref().filter(|_| link.subelements.is_empty()) else {
        return Ok(Err(NO_SOURCE));
    };
    if property(owned, "Scale").is_some() {
        let scale = vector_property(ctx, owned, "Scale")?;
        if scale.map(|scale| *scale.as_raw()) != Some(Vector3::new(1.0, 1.0, 1.0)) {
            return Ok(Err(SCALED));
        }
    }
    for name in ["Fuse", "ForceCompound"] {
        if bool_selector(ctx, owned, name, false)? != Some(false) {
            return Ok(Err(FUSED));
        }
    }
    let source = properties_by_owner
        .get(link.object.as_str())
        .map_or(&[][..], Vec::as_slice);
    let moved = placement(owned).and_then(|to| {
        let from = placement(source)?.try_inverse_affine().ok()?;
        to.compose(from).ok()
    });
    Ok(moved.map_or(Err(NO_PLACEMENT), |moved| {
        Ok(ReadCopy {
            source: target.feature().clone(),
            moved,
        })
    }))
}

/// The placement that `owned` stores, the identity where it stores none.
fn placement(owned: &[&PropertyRecord]) -> Option<Transform> {
    match property(owned, "Placement") {
        Some(property) => crate::placement::placement_matrix_unreported(property)
            .map(crate::native::frame::FiniteFrame::transform),
        None => Some(Transform::identity()),
    }
}

/// Keeps native each clone whose stored shape is not that of its source, moved
/// from the place of the source to the place of the clone.
pub(super) fn settle(geometry: &Topology, features: &mut [ReadFeature]) {
    let sources = features
        .iter()
        .filter_map(|feature| match &feature.operation {
            ReadOperation::Clone(read) => Some(read.copy.as_ref().ok()?.source.clone()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    if sources.is_empty() {
        return;
    }
    let shapes = StoredShapes::new(geometry);
    let outputs = features
        .iter()
        .filter(|feature| sources.contains(&feature.id))
        .map(|feature| (feature.id.clone(), feature.outputs.clone()))
        .collect::<HashMap<FeatureId, Vec<BodyId>>>();
    for feature in features {
        let ReadOperation::Clone(read) = &mut feature.operation else {
            continue;
        };
        let Ok(copy) = &read.copy else { continue };
        let source = outputs
            .get(&copy.source)
            .and_then(|bodies| shapes.of(bodies));
        let reason = match (source, shapes.of(&feature.outputs)) {
            (Some(source), Some(clone)) if source.is_moved_to(&clone, copy.moved) => continue,
            (Some(_), Some(_)) => NO_MATCH,
            _ => NO_SHAPE,
        };
        read.copy = Err(reason);
    }
}

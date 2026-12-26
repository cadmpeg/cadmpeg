// SPDX-License-Identifier: Apache-2.0
//! CADIR v11 projection for Fusion `GeometricRelationship` scopes (`f3d.md` §3.1
//! "Assembly operands").

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::nonblank_literal;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickContext, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::FinitePoint3;

use super::{insert_bool, insert_integer, insert_text, Places, MM_PER_CM};
use crate::design::parameters::{Owner, Parameter, Value};
use crate::design_v11::parameters::{parse_unit, OwnerPlace};
use crate::loss::F3dLossCode;
use crate::tree::InstanceTree;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::geometric_relationship::{
    DesignGeometricConstraint, DesignGeometricForm, DesignGeometricOperand,
    DesignGeometricRelationship, DesignGeometricSide,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::xref::XrefReference;

/// The sense word of an angular relation whose angle is zero where the outward
/// normals of its two faces are opposed.
const OPPOSED_AT_ZERO: u32 = 2;
/// The reference type of a point-data record on a face.
const FACE_POINT: u32 = 11;

#[derive(Clone)]
pub(super) struct OwnedScalar {
    id: ParameterId,
    quantity: Quantity,
    is_literal_zero: bool,
}

#[derive(Default)]
pub(in crate::design_v11) struct GeometricInputs<'a> {
    scopes: HashMap<&'a str, &'a DesignParameterScope>,
    scalars: HashMap<(String, u32, FeatureId), Option<OwnedScalar>>,
    /// Maps `(stream, path_record_indices)` from a `549FBB80` table header to
    /// its unique model occurrence, or `None` when ambiguous.
    occurrences: HashMap<(String, Vec<u32>), Option<OccurrenceId>>,
}

impl<'a> GeometricInputs<'a> {
    pub(in crate::design_v11) fn new(
        scopes: &'a [DesignParameterScope],
        xrefs: &'a [XrefReference],
        local_occurrences: &'a [DesignComponentOccurrence],
        model: &Model,
        stated: &[Parameter],
        places: &HashMap<String, OwnerPlace>,
        definitions: &BTreeMap<String, ProductDefinitionId>,
    ) -> Self {
        let scopes = scopes
            .iter()
            .filter(|scope| scope.kind() == DesignFeatureKind::GeometricRelationship)
            .map(|scope| (scope.id.as_str(), scope))
            .collect();
        let scalars = collect_scalars(stated, places, definitions);
        let occurrences = collect_occurrence_paths(xrefs, local_occurrences, model);
        Self {
            scopes,
            scalars,
            occurrences,
        }
    }

    pub(super) fn scope(&self, feature: &Feature) -> Option<&'a DesignParameterScope> {
        let native_ref = feature.native_ref.as_ref()?.as_str();
        self.scopes.get(native_ref).copied()
    }
}

fn collect_scalars(
    stated: &[Parameter],
    places: &HashMap<String, OwnerPlace>,
    definitions: &BTreeMap<String, ProductDefinitionId>,
) -> HashMap<(String, u32, FeatureId), Option<OwnedScalar>> {
    let mut scalars: HashMap<(String, u32, FeatureId), Option<OwnedScalar>> = HashMap::new();
    for parameter in stated {
        let Some(stream) = native_stream(&parameter.record) else {
            continue;
        };
        let prefix = document_prefix(stream);
        if !definitions.contains_key(prefix) {
            continue;
        }
        let Owner::Feature(owner_feature) = &parameter.owner else {
            continue;
        };
        if cadmpeg_core::text::NonBlankString::new(parameter.name.clone()).is_none() {
            continue;
        }
        let Some(place) = places.get(&parameter.record) else {
            continue;
        };
        let Value::Number { value, unit } = &parameter.value else {
            continue;
        };
        let Some((_, quantity)) = unit.as_deref().and_then(parse_unit) else {
            continue;
        };
        let entry = OwnedScalar {
            id: parameter.id.clone(),
            quantity,
            is_literal_zero: parameter.driven.is_none()
                && parameter.dependencies.is_empty()
                && value.get() == 0.0,
        };
        scalars
            .entry((stream.to_owned(), place.owner_index, owner_feature.clone()))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(entry));
    }
    scalars
}

fn collect_occurrence_paths(
    xrefs: &[XrefReference],
    local_occurrences: &[DesignComponentOccurrence],
    model: &Model,
) -> HashMap<(String, Vec<u32>), Option<OccurrenceId>> {
    let mut occ_records = HashMap::<&str, (&str, u32)>::new();
    for r in xrefs {
        if let Some(source) = &r.placement_source {
            if let Ok(index) = u32::try_from(source.carrier_record_index) {
                occ_records.insert(r.id.as_str(), (source.stream.as_str(), index));
            }
        }
    }
    for r in local_occurrences {
        if let Some(stream) = native_stream(&r.id) {
            occ_records.insert(r.id.as_str(), (stream, r.record_index));
        }
    }
    let tree = InstanceTree::new(
        &model.product_definitions,
        &model.occurrences,
        &BTreeMap::new(),
    );
    let record = |occurrence: &Occurrence| {
        occ_records
            .get(occurrence.native_ref.as_ref()?.as_str())
            .copied()
    };
    let mut paths: HashMap<(String, Vec<u32>), Option<OccurrenceId>> = HashMap::new();
    for (position, o) in model.occurrences.iter().enumerate() {
        let Some((stream, target)) = record(o) else {
            continue;
        };
        let owners = tree.owner_records(&model.occurrences, position, None, |owner| {
            record(owner)
                .filter(|(owner_stream, _)| *owner_stream == stream)
                .map(|(_, index)| index)
        });
        let mut chain = vec![target];
        chain.extend(owners.records);
        chain.reverse();
        paths
            .entry((stream.to_owned(), chain))
            .and_modify(|slot| *slot = None)
            .or_insert_with(|| Some(o.id.clone()));
    }
    paths
}

pub(super) fn project_feature(
    feature: &mut Feature,
    scope: &DesignParameterScope,
    owner: &ProductDefinitionId,
    places: &Places<'_>,
    inputs: &GeometricInputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let Some(stream) = native_stream(&scope.id) else {
        return Err("its GeometricRelationship scope has no native stream".to_owned());
    };
    let DesignScopePayload::GeometricRelationship(Some(relationship)) = scope.payload() else {
        return Err(
            "its GeometricRelationship record is unread or uses an unsupported form".to_owned(),
        );
    };
    if relationship.constraints.len() > 1 {
        let unvalued = populate_multi_constraint_options(feature, stream, relationship, inputs);
        let left_out = if unvalued.is_empty() {
            String::new()
        } else {
            format!(
                "; the native options leave out the value of constraint owner(s) {}",
                unvalued
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        return Err(format!(
            "GeometricRelationship holds {} constraints; CADIR v11 has no constraint-set operation{left_out}",
            relationship.constraints.len()
        ));
    }
    let [constraint] = relationship.constraints.as_slice() else {
        return Err("its GeometricRelationship stores no constraints".to_owned());
    };
    // The moved operand is the second connector. Where the scope moves none,
    // the connectors keep the pick order.
    let moved = relationship.moved_operand();
    let lanes = if moved == Some(0) { [1, 0] } else { [0, 1] };
    let scalar = inputs
        .scalars
        .get(&(stream.to_owned(), constraint.owner, feature.id.clone()))
        .and_then(|slot| slot.as_ref())
        .ok_or_else(|| {
            format!(
                "its GeometricRelationship constraint owner {} has no matching scalar parameter",
                constraint.owner
            )
        })?;

    let mut native_options = NativeOptions::new();
    let mut source_settings = NativeOptions::new();
    if let Some(moved) = moved {
        insert_integer(
            &mut source_settings,
            "moved_operand",
            i64::try_from(moved).map_err(|_| "moved operand index overflows i64".to_owned())?,
        );
    }

    let mut alignment = None;
    let kind = match &constraint.form {
        DesignGeometricForm::Linear { code: 5, flipped } => {
            if scalar.quantity != Quantity::LENGTH {
                return Err(format!(
                    "its planar GeometricRelationship constraint owner {} is not a length parameter",
                    constraint.owner
                ));
            }
            if *flipped && moved.is_none() && !scalar.is_literal_zero {
                return Err(
                    "its flipped planar GeometricRelationship moves neither operand, so the direction of its offset is not known"
                        .to_owned(),
                );
            }
            let offset = if *flipped {
                Dimension::Negated(scalar.id.clone())
            } else {
                Dimension::Parameter(scalar.id.clone())
            };
            insert_bool(&mut native_options, "flipped", *flipped);
            losses.push(F3dLossCode::AssemblyGeometricAlignmentNative.note(format!(
                "feature {} (scope {}): Coincident leaves alignment unset and retains f3d:flipped={flipped}; flip word sense (Aligned vs Opposed) is unsettled",
                feature.id, scope.id
            )));
            JointKind::Coincident {
                offset: Some(offset),
            }
        }
        DesignGeometricForm::Linear { code: 3, flipped } => {
            if scalar.quantity != Quantity::LENGTH {
                return Err(format!(
                    "its cylindrical GeometricRelationship constraint owner {} is not a length parameter",
                    constraint.owner
                ));
            }
            insert_bool(&mut native_options, "flipped", *flipped);
            if scalar.is_literal_zero {
                losses.push(F3dLossCode::AssemblyGeometricAlignmentNative.note(format!(
                    "feature {} (scope {}): Concentric leaves alignment unset and retains f3d:flipped={flipped}; flip word sense (Aligned vs Opposed) is unsettled",
                    feature.id, scope.id
                )));
                JointKind::Concentric
            } else {
                if let Some(name) = super::codec_name("offset") {
                    native_options.insert(
                        name,
                        NativeOption::Length(Dimension::Parameter(scalar.id.clone())),
                    );
                }
                losses.push(F3dLossCode::AssemblyDesignJointUnprojected.note(format!(
                    "feature {} (scope {}): cylindrical GeometricRelationship with non-zero or parameter-driven offset stays JointKind::Native(f3d:geometric_cylindrical_offset)",
                    feature.id, scope.id
                )));
                JointKind::Native(nonblank_literal!("f3d:geometric_cylindrical_offset"))
            }
        }
        DesignGeometricForm::Linear { code: 6, flipped } => {
            if scalar.quantity != Quantity::LENGTH {
                return Err(format!(
                    "its linear GeometricRelationship constraint owner {} is not a length parameter",
                    constraint.owner
                ));
            }
            insert_bool(&mut native_options, "flipped", *flipped);
            if let Some(name) = super::codec_name("offset") {
                native_options.insert(
                    name,
                    NativeOption::Length(Dimension::Parameter(scalar.id.clone())),
                );
            }
            losses.push(F3dLossCode::AssemblyDesignJointUnprojected.note(format!(
                "feature {} (scope {}): linear code 6 GeometricRelationship stays JointKind::Native(f3d:geometric_linear_6)",
                feature.id, scope.id
            )));
            JointKind::Native(nonblank_literal!("f3d:geometric_linear_6"))
        }
        DesignGeometricForm::Linear { code, .. } => {
            return Err(format!(
                "its GeometricRelationship linear relation code {code} is unsupported"
            ));
        }
        DesignGeometricForm::Angular { word } => {
            if scalar.quantity != Quantity::ANGLE {
                return Err(format!(
                    "its angular GeometricRelationship constraint owner {} is not an angle parameter",
                    constraint.owner
                ));
            }
            if *word == OPPOSED_AT_ZERO {
                alignment = Some(Alignment::Opposed);
                let faces = constraint
                    .sides
                    .iter()
                    .all(|side| side.point_reference_type == FACE_POINT);
                let open = if faces && scalar.is_literal_zero {
                    "; this pose is settled where both faces are planar, and the decoder does not tell a planar face from a cylindrical one"
                } else {
                    ""
                };
                losses.push(F3dLossCode::AssemblyGeometricAngleSenseAssumed.note(format!(
                    "feature {} (scope {}): the angle is assumed to be measured from the pose in which the directions of the two operands are opposed{open}",
                    feature.id, scope.id
                )));
            } else {
                losses.push(F3dLossCode::AssemblyGeometricAlignmentNative.note(format!(
                    "feature {} (scope {}): Angle leaves alignment unset; the sense word {word} of the angular relation is unsettled",
                    feature.id, scope.id
                )));
            }
            JointKind::Angle {
                angle: Some(Dimension::Parameter(scalar.id.clone())),
                limits: None,
            }
        }
    };

    let mut build_connector = |lane: usize| {
        connector(
            &constraint.sides[lane],
            &relationship.operands[lane],
            &ConnectorSite {
                stream,
                owner,
                component: feature.component.as_ref(),
                feature_id: &feature.id,
                places,
                inputs,
            },
            losses,
        )
    };
    let [first, second] = lanes.map(&mut build_connector);
    let invalid = || "a GeometricRelationship connector builds no valid pick".to_owned();
    let connectors = [first.ok_or_else(invalid)?, second.ok_or_else(invalid)?];
    let unplaced_owner = connectors.iter().any(|connector| {
        let JointConnector::Entity(selection) = connector else {
            return false;
        };
        let Picks::Named(picks) = &selection.picks else {
            return false;
        };
        picks.as_slice().iter().any(|pick| {
            matches!(
                &pick.context,
                Some(PickContext::InContext { own: None, .. })
            )
        })
    });
    if unplaced_owner {
        losses.push(F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
            "feature {} (scope {}): definition {} does not place the component of the feature exactly once; the operand contexts do not state that place",
            feature.id, scope.id, owner
        )));
    }

    losses.push(F3dLossCode::FeatureDesignOperandNative.note(format!(
        "feature {} (scope {}): each connector names its face by the record of its selection and by a point of the face",
        feature.id, scope.id
    )));

    Ok(FeatureOperation::Joint(Box::new(Joint {
        connectors,
        kind,
        alignment,
        native_options,
        source_settings,
    })))
}

struct ConnectorSite<'a> {
    stream: &'a str,
    owner: &'a ProductDefinitionId,
    component: Option<&'a ProductDefinitionId>,
    feature_id: &'a FeatureId,
    places: &'a Places<'a>,
    inputs: &'a GeometricInputs<'a>,
}

fn connector(
    side: &DesignGeometricSide,
    operand: &DesignGeometricOperand,
    site: &ConnectorSite<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<JointConnector> {
    let context = resolve_context(
        operand,
        site.stream,
        site.owner,
        site.component,
        site.places,
        site.inputs,
    );
    if context.is_none() {
        losses.push(F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
            "feature {}: GeometricRelationship operand table {} path {:?} does not resolve to a unique occurrence in scope {}",
            site.feature_id, operand.table, operand.occurrence_path, site.owner
        )));
    }
    let point = FinitePoint3::new(Point3::new(
        side.position[0] * MM_PER_CM,
        side.position[1] * MM_PER_CM,
        side.position[2] * MM_PER_CM,
    ))?;
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("f3d"),
            value: NativeNameValue::Integers(vec![i64::from(side.group_selection)]),
        }),
        domain: None,
        witness: Some(Witness {
            point: Some(point),
            ..Witness::default()
        }),
        resolved: None,
        resolution: None,
    };
    Some(JointConnector::Entity(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).ok()?),
        native: None,
    }))
}

fn resolve_context(
    operand: &DesignGeometricOperand,
    stream: &str,
    owner: &ProductDefinitionId,
    component: Option<&ProductDefinitionId>,
    places: &Places<'_>,
    inputs: &GeometricInputs<'_>,
) -> Option<PickContext> {
    let occurrence = inputs
        .occurrences
        .get(&(stream.to_owned(), operand.occurrence_path.clone()))?
        .as_ref()?;
    match component.filter(|comp| *comp != owner) {
        Some(comp) => {
            if let Some(path) = places.path(occurrence, comp) {
                Some(PickContext::Occurrence(path))
            } else {
                let target = places.path(occurrence, owner)?;
                Some(PickContext::InContext {
                    assembly: DefinitionRef {
                        definition: owner.clone(),
                        configuration: None,
                    },
                    own: places.placement(comp, owner).ok().flatten(),
                    target: Some(target),
                })
            }
        }
        None => places.path(occurrence, owner).map(PickContext::Occurrence),
    }
}

fn populate_multi_constraint_options(
    feature: &mut Feature,
    stream: &str,
    relationship: &DesignGeometricRelationship,
    inputs: &GeometricInputs<'_>,
) -> Vec<u32> {
    let FeatureOperation::Unresolved { native_options, .. } = &mut feature.definition.operation
    else {
        return Vec::new();
    };
    if let Ok(count) = i64::try_from(relationship.constraints.len()) {
        insert_integer(native_options, "constraint_count", count);
    }
    if let Some(moved) = relationship
        .moved_operand()
        .and_then(|m| i64::try_from(m).ok())
    {
        insert_integer(native_options, "moved_operand", moved);
    }
    let mut unvalued = Vec::new();
    for (index, constraint) in relationship.constraints.iter().enumerate() {
        if !insert_constraint_options(
            native_options,
            index,
            constraint,
            stream,
            &feature.id,
            inputs,
        ) {
            unvalued.push(constraint.owner);
        }
    }
    unvalued
}

fn insert_constraint_options(
    native_options: &mut NativeOptions,
    index: usize,
    constraint: &DesignGeometricConstraint,
    stream: &str,
    feature_id: &FeatureId,
    inputs: &GeometricInputs<'_>,
) -> bool {
    let form_label = match constraint.form {
        DesignGeometricForm::Linear { code: 5, .. } => "planar_linear",
        DesignGeometricForm::Linear { code: 3, .. } => "cylindrical_linear",
        DesignGeometricForm::Linear { code: 6, .. } => "linear_6",
        DesignGeometricForm::Linear { .. } => "linear",
        DesignGeometricForm::Angular { .. } => "angular",
    };
    insert_text(
        native_options,
        &format!("constraint.{index}.form"),
        form_label.to_owned(),
    );
    if let DesignGeometricForm::Linear { flipped, .. } = constraint.form {
        insert_bool(
            native_options,
            &format!("constraint.{index}.flipped"),
            flipped,
        );
    }
    let Some(scalar) = inputs
        .scalars
        .get(&(stream.to_owned(), constraint.owner, feature_id.clone()))
        .and_then(|slot| slot.as_ref())
    else {
        return false;
    };
    let (key, option) = match constraint.form {
        DesignGeometricForm::Linear { .. } if scalar.quantity == Quantity::LENGTH => (
            "offset",
            NativeOption::Length(Dimension::Parameter(scalar.id.clone())),
        ),
        DesignGeometricForm::Angular { .. } if scalar.quantity == Quantity::ANGLE => (
            "angle",
            NativeOption::Angle(Dimension::Parameter(scalar.id.clone())),
        ),
        _ => return false,
    };
    let Some(name) = super::codec_name(&format!("constraint.{index}.{key}")) else {
        return false;
    };
    native_options.insert(name, option);
    true
}

#[cfg(test)]
mod tests;

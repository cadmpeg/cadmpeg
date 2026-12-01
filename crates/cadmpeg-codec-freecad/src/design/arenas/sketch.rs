// SPDX-License-Identifier: Apache-2.0
//! The copies of sketches in the sketch arenas.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::{
    Sketch, SketchAxis, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchEntity, SketchEntityId, SketchEntityUse, SketchGeometry,
    SketchGeometryDefinition, SketchId, SketchLabelValue, SketchLocus, SketchNativeOperand,
    SketchPlacement, SketchProfiles,
};

use crate::design::sketch_curve::{ReadEntity, ReadGeometry, SketchCurve};
use crate::design::v11::sketches::{
    OperandTarget, StoredAlignment, StoredConstraint, StoredOperand, StoredSketch, StoredSketches,
};
use crate::design::{
    constraint_kind_name, constraint_loci, copy_constraint_locus, locus_entity, operand_locus,
    relates, ReadFrame,
};
use crate::loss::FreecadLossCode;

/// Endpoint relations that profile chaining may examine in one
/// sketch. A sketch whose chaining passes it keeps no profiles and reports
/// `sketch.profile-matching-bounded`; later sketches start a new count.
// resource-cap: MAX_PROFILE_ENDPOINT_CANDIDATES = 4
pub(super) const MAX_PROFILE_ENDPOINT_CANDIDATES: usize = 1 << 24;

/// The copies of the sketches of a document.
#[derive(Default)]
pub(super) struct Copied {
    pub(super) sketches: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity>,
    pub(super) constraints: Vec<SketchConstraint>,
}

/// The copies of `stored`, each at its frame in `frames`. A sketch whose
/// profiles are not chained is a loss in `losses`.
pub(super) fn copy(
    stored: &StoredSketches,
    frames: &BTreeMap<SketchId, ReadFrame>,
    losses: &mut Vec<LossNote>,
) -> Result<Copied, CodecError> {
    let mut copies = Copied::default();
    for read in &stored.sketches {
        let work = WorkBudget::new(MAX_PROFILE_ENDPOINT_CANDIDATES);
        let (sketch, entities, constraints) = sketch(read, frames.get(&read.id), &work, losses)?;
        copies.sketches.push(sketch);
        copies.entities.extend(entities);
        copies.constraints.extend(constraints);
    }
    Ok(copies)
}

/// The copies of one sketch. Profile chaining spends `work`.
pub(super) fn sketch(
    read: &StoredSketch,
    frame: Option<&ReadFrame>,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<(Sketch, Vec<SketchEntity>, Vec<SketchConstraint>), CodecError> {
    let entities = read
        .entities
        .iter()
        .map(|entity| entity.arena(&read.id))
        .collect::<Result<Vec<_>, _>>()?;
    let constraints = read
        .constraints
        .iter()
        .map(|stored| constraint(stored, &read.id, &read.entities))
        .collect::<Result<Vec<_>, _>>()?;
    let profiles = build_profiles(&entities, &constraints, work).unwrap_or_else(|| {
        losses.push(FreecadLossCode::SketchProfileMatchingBounded.note(format!(
            "sketch {} profiles are not chained: endpoint matching reached \
             MAX_PROFILE_ENDPOINT_CANDIDATES ({MAX_PROFILE_ENDPOINT_CANDIDATES} candidates \
             per sketch); sketch entities and constraints are retained",
            read.name
        )));
        Vec::new()
    });
    let placement = match frame {
        Some(frame) => SketchPlacement::try_resolved(frame.origin, frame.normal, frame.u_axis)
            .map_err(CodecError::malformed)?,
        None => SketchPlacement::Unresolved {},
    };
    let copy = Sketch {
        id: read.id.clone(),
        name: Some(read.name.clone()),
        configuration: None,
        visible: None,
        placement,
        profiles: SketchProfiles::try_from(profiles).map_err(CodecError::malformed)?,
        native_ref: read.native_ref.clone(),
    };
    Ok((copy, entities, constraints))
}

fn constraint(
    stored: &StoredConstraint,
    sketch: &SketchId,
    entities: &[ReadEntity],
) -> Result<SketchConstraint, CodecError> {
    let label = |value: Option<cadmpeg_ir::scalar::FiniteReal>| {
        value.and_then(|value| SketchLabelValue::try_from(value.get()).ok())
    };
    Ok(SketchConstraint {
        id: stored.id.clone(),
        sketch: sketch.clone(),
        definition: SketchConstraintDefinition::try_from(definition(stored, entities)?)
            .map_err(CodecError::malformed)?,
        name: stored.name.clone(),
        driving: stored.driving,
        active: stored.active,
        virtual_space: stored.virtual_space,
        visible: stored.visible,
        orientation: stored.orientation,
        label_distance: label(stored.label_distance),
        label_position: label(stored.label_position),
        metadata: stored.metadata.clone(),
        native_ref: stored.native_ref.clone(),
    })
}

/// The definition of a constraint, made from the stored row and the curves
/// already read.
fn definition(
    stored: &StoredConstraint,
    entities: &[ReadEntity],
) -> Result<SketchConstraintDefinitionInput, CodecError> {
    let (loci, _) = constraint_loci(stored.code, &stored.operands, entities);
    if relates(stored, entities) {
        if let Some(definition) = related(stored, &loci, entities)? {
            return Ok(definition);
        }
    }
    let native_kind = NonBlankString::new(constraint_kind_name(stored).to_owned())
        .ok_or_else(|| CodecError::malformed("empty native constraint kind"))?;
    Ok(SketchConstraintDefinitionInput::Native {
        native_kind,
        native_state: None,
        native_flags: None,
        native_properties: BTreeMap::new(),
        entities: loci.iter().map(locus_entity).cloned().collect(),
        parameter: stored.parameter.clone(),
        operands: native_operands(&stored.operands, entities)?,
    })
}

/// The definition of a constraint whose type relates its operands.
fn related(
    stored: &StoredConstraint,
    loci: &[SketchLocus],
    entities: &[ReadEntity],
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    let Some(code) = stored.code else {
        return Ok(None);
    };
    if let (15, Some(alignment)) = (code, &stored.alignment) {
        return Ok(arena_alignment(alignment).map(|kind| {
            SketchConstraintDefinitionInput::InternalAlignment {
                helper: alignment.helper.clone(),
                parent: alignment.parent.clone(),
                alignment: kind,
            }
        }));
    }
    if code == 20 {
        return Ok(Some(SketchConstraintDefinitionInput::Group {
            elements: copy_constraint_loci(loci),
        }));
    }
    if let (21, Some(text)) = (code, &stored.text) {
        return Ok(Some(SketchConstraintDefinitionInput::Text {
            elements: copy_constraint_loci(loci),
            text: text.text.clone(),
            font: text.font.clone(),
            is_text_height: text.is_height,
        }));
    }
    if let Some(definition) = midpoint_constraint(code, &stored.operands, entities) {
        return Ok(Some(definition));
    }
    if let (14, [first, second, third]) = (code, loci) {
        let linear = entities
            .iter()
            .any(|entity| entity.id == *locus_entity(third) && entity.geometry.is_linear());
        return Ok(Some(match third {
            SketchLocus::Entity(axis) if linear => SketchConstraintDefinitionInput::Symmetric {
                first: copy_constraint_locus(first),
                second: copy_constraint_locus(second),
                axis: axis.clone(),
            },
            _ => SketchConstraintDefinitionInput::PointSymmetric {
                first: copy_constraint_locus(first),
                second: copy_constraint_locus(second),
                center: copy_constraint_locus(third),
            },
        }));
    }
    neutral_constraint(code, loci, stored.parameter.as_ref())
}

fn copy_constraint_loci(loci: &[SketchLocus]) -> Vec<SketchLocus> {
    let mut copies = Vec::new();
    for locus in loci {
        copies.push(copy_constraint_locus(locus));
    }
    copies
}

fn entity_is_external(id: &SketchEntityId) -> bool {
    let Some((_, tail)) = id.as_str().rsplit_once(":external:") else {
        return false;
    };
    !tail.is_empty() && tail.chars().all(|character| character.is_ascii_digit())
}

/// The sketch-arena alignment of a stored alignment row.
fn arena_alignment(
    alignment: &StoredAlignment,
) -> Option<cadmpeg_ir::sketches::SketchInternalAlignment> {
    use cadmpeg_ir::sketches::SketchInternalAlignment as Alignment;
    Some(match alignment.name {
        "EllipseMajorDiameter" => Alignment::EllipseMajorDiameter,
        "EllipseMinorDiameter" => Alignment::EllipseMinorDiameter,
        "EllipseFocus1" => Alignment::EllipseFocus1,
        "EllipseFocus2" => Alignment::EllipseFocus2,
        "HyperbolaMajor" => Alignment::HyperbolaMajor,
        "HyperbolaMinor" => Alignment::HyperbolaMinor,
        "HyperbolaFocus" => Alignment::HyperbolaFocus,
        "ParabolaFocus" => Alignment::ParabolaFocus,
        "BSplineControlPoint" => Alignment::BsplineControlPoint(alignment.index?),
        "BSplineKnotPoint" => Alignment::BsplineKnotPoint(alignment.index?),
        "ParabolaFocalAxis" => Alignment::ParabolaFocalAxis,
        _ => return None,
    })
}

fn midpoint_constraint(
    kind: i64,
    operands: &[StoredOperand],
    entities: &[ReadEntity],
) -> Option<SketchConstraintDefinitionInput> {
    if kind != 1 || operands.len() != 2 {
        return None;
    }
    for (midpoint_index, point_index) in [(0, 1), (1, 0)] {
        if operands[midpoint_index].position != 3 {
            continue;
        }
        let midpoint = operand_locus(&operands[midpoint_index].target, entities)?;
        let bounded = entities
            .iter()
            .find(|candidate| candidate.id == *locus_entity(&midpoint))?;
        if !bounded.geometry.is_line() {
            continue;
        }
        let point = operand_locus(&operands[point_index].target, entities)?;
        let point_entity = entities
            .iter()
            .find(|candidate| candidate.id == *locus_entity(&point))?;
        if !point_entity.geometry.is_point() {
            continue;
        }
        return Some(SketchConstraintDefinitionInput::Midpoint {
            point,
            entity: bounded.id.clone(),
        });
    }
    None
}

fn native_operands(
    operands: &[StoredOperand],
    entities: &[ReadEntity],
) -> Result<Vec<SketchNativeOperand>, CodecError> {
    let mut native_operands = Vec::new();
    for operand in operands {
        let resolved_curve = match &operand.target {
            OperandTarget::Locus(locus) => entities
                .iter()
                .any(|entity| entity.id == *locus_entity(locus) && !entity_is_external(&entity.id)),
            OperandTarget::Frame(_) | OperandTarget::Unresolved(_) => false,
        };
        if resolved_curve {
            continue;
        }
        let native_kind = NonBlankString::new(format!("position:{}", operand.position))
            .ok_or_else(|| CodecError::malformed("constraint operand position is blank"))?;
        let object_index = match operand.target {
            OperandTarget::Unresolved(entity) => u32::try_from(entity).ok(),
            OperandTarget::Frame(_) | OperandTarget::Locus(_) => None,
        };
        native_operands.push(SketchNativeOperand {
            native_kind,
            field: None,
            object_index,
            native_ref: None,
        });
    }
    Ok(native_operands)
}

fn neutral_constraint(
    kind: i64,
    loci: &[SketchLocus],
    parameter: Option<&ParameterId>,
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    let entity = |index| loci.get(index).map(|locus| locus_entity(locus).clone());
    let locus = |index| loci.get(index).map(copy_constraint_locus);
    let pair = || -> Result<Option<(SketchEntityId, SketchEntityId)>, CodecError> {
        let Some(first) = entity(0) else {
            return Ok(None);
        };
        let Some(second) = entity(1) else {
            return Ok(None);
        };
        Ok(Some((first, second)))
    };
    let parameter = || parameter.cloned();
    Ok(Some(match kind {
        0 => SketchConstraintDefinitionInput::Disabled {},
        1 => SketchConstraintDefinitionInput::CoincidentLoci {
            loci: copy_constraint_loci(loci),
        },
        2 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Horizontal { entity }
        }
        3 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Vertical { entity }
        }
        4 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Parallel { first, second }
        }
        5 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Tangent { first, second }
        }
        10 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Perpendicular { first, second }
        }
        12 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Equal { first, second }
        }
        13 => {
            let Some(point) = locus(0) else {
                return Ok(None);
            };
            let Some(entity) = entity(1) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::PointOnObject { point, entity }
        }
        17 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Fixed { entity }
        }
        6 if loci.len() == 2 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::DistanceLoci {
                first,
                second,
                parameter,
            }
        }
        6 => {
            let mut entities = Vec::new();
            for locus in loci {
                entities.push(locus_entity(locus).clone());
            }
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Distance {
                entities,
                parameter,
            }
        }
        7 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::HorizontalDistance {
                first,
                second,
                parameter,
            }
        }
        8 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::VerticalDistance {
                first,
                second,
                parameter,
            }
        }
        9 if loci.len() == 2 && sketch_axis(&loci[0]).is_some() => {
            let Some(entity) = entity(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            let Some(axis) = sketch_axis(&loci[0]) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis,
                parameter,
            }
        }
        9 if loci.len() == 2 && sketch_axis(&loci[1]).is_some() => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            let Some(axis) = sketch_axis(&loci[1]) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis,
                parameter,
            }
        }
        9 if loci.len() == 1 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis: SketchAxis::Horizontal,
                parameter,
            }
        }
        9 => {
            let Some(first) = entity(0) else {
                return Ok(None);
            };
            let Some(second) = entity(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Angle {
                first,
                second,
                parameter,
            }
        }
        11 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Radius { entity, parameter }
        }
        18 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Diameter { entity, parameter }
        }
        16 => {
            let Some(incident) = locus(0) else {
                return Ok(None);
            };
            let Some(refracted) = locus(1) else {
                return Ok(None);
            };
            let Some(interface) = entity(2) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::SnellsLaw {
                incident,
                refracted,
                interface,
                parameter,
            }
        }
        19 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Weight { entity, parameter }
        }
        _ => return Ok(None),
    }))
}

fn sketch_axis(locus: &SketchLocus) -> Option<SketchAxis> {
    let id = locus_entity(locus);
    if id.as_str().ends_with(":reference-horizontal-axis") {
        Some(SketchAxis::Horizontal)
    } else if id.as_str().ends_with(":reference-vertical-axis") {
        Some(SketchAxis::Vertical)
    } else {
        None
    }
}

impl SketchCurve {
    pub(super) fn arena(&self) -> Result<SketchGeometry, CodecError> {
        use SketchGeometryDefinition as Definition;
        let geometry = match self {
            Self::Point { position } => Definition::Point {
                position: *position,
            },
            Self::Line { start, end } => Definition::Line {
                start: *start,
                end: *end,
            },
            Self::ReferenceLine { origin, direction } => Definition::ReferenceLine {
                origin: *origin,
                direction: *direction,
            },
            Self::Circle { center, radius } => Definition::Circle {
                center: *center,
                radius: *radius,
            },
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                return SketchGeometry::from_parts(Definition::Arc {
                    center: *center,
                    radius: *radius,
                    start_angle: *start_angle,
                    end_angle: *end_angle,
                })
                .map_err(CodecError::malformed);
            }
            Self::Ellipse {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
                turned: _,
            } => Definition::Ellipse {
                center: *center,
                major_angle: *major_angle,
                radii: cadmpeg_ir::sketches::EllipseRadii {
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                },
                bounds: *bounds,
            },
            Self::Hyperbola {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
            } => Definition::Hyperbola {
                center: *center,
                major_angle: *major_angle,
                major_radius: *major_radius,
                minor_radius: *minor_radius,
                bounds: *bounds,
            },
            Self::Parabola {
                vertex,
                axis_angle,
                focal_length,
                bounds,
            } => Definition::Parabola {
                vertex: *vertex,
                axis_angle: *axis_angle,
                focal_length: *focal_length,
                bounds: *bounds,
            },
            Self::Nurbs { curve } => Definition::Nurbs {
                curve: curve.clone(),
            },
            Self::Native { native_kind } => Definition::Native {
                native_kind: native_kind.clone(),
            },
        };
        SketchGeometry::try_from(geometry).map_err(CodecError::malformed)
    }
}

impl ReadEntity {
    fn arena(&self, sketch: &SketchId) -> Result<SketchEntity, CodecError> {
        let geometry = self.geometry.arena()?;
        Ok(SketchEntity::new(self.id.clone(), sketch.clone(), geometry)
            .with_construction(self.construction)
            .with_native_ref(self.native_ref.clone())
            .with_geometry_ref(self.geometry_ref.clone())
            .with_endpoint_refs(self.endpoint_refs.clone()))
    }
}

impl ReadGeometry {
    fn arena(&self) -> Result<SketchGeometry, CodecError> {
        match self {
            Self::Curve(curve) => curve.arena(),
            Self::External {
                document,
                object,
                subelements,
            } => SketchGeometry::try_from(SketchGeometryDefinition::ExternalReference {
                document: document.clone(),
                object: object.clone(),
                subelements: subelements.clone(),
            })
            .map_err(CodecError::malformed),
        }
    }
}

/// Derive chains from the sketch's active coincident endpoint constraints.
///
/// `None` means endpoint matching exhausted `work`; no profile is chained then.
fn build_profiles(
    entities: &[SketchEntity],
    constraints: &[SketchConstraint],
    work: &WorkBudget,
) -> Option<std::vec::Vec<std::vec::Vec<cadmpeg_ir::SketchEntityUse>>> {
    // Internal entities arrive in GeometryList order; appended external and built-in reference
    // entities are construction entries. Indices therefore preserve the persisted ordinal for
    // every eligible profile entity.
    let profile_entities = entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| !entity.construction)
        .map(|(index, _)| index)
        .collect::<BTreeSet<_>>();
    let mut unused = profile_entities.clone();
    let explicit_relations = explicit_endpoint_relations(&profile_entities, entities, constraints);
    let mut ambiguous = BTreeSet::new();
    for &entity in &unused {
        for start in [true, false] {
            let matches = endpoint_candidates(
                EndpointLocus { entity, start },
                &unused,
                &explicit_relations,
                work,
            )?;
            if matches.len() > 1 {
                ambiguous.insert(entity);
                for candidate in matches {
                    ambiguous.insert(candidate.entity);
                }
            }
        }
    }
    let mut profiles = Vec::new();
    // FreeCAD persists no profile seed. CADIR selects the first remaining persisted ordinal.
    while let Some(first) = unused.pop_first() {
        let mut chain = VecDeque::new();
        chain.push_back(SketchEntityUse {
            entity: entities[first].id().clone(),
            reversed: false,
        });
        if ambiguous.contains(&first) {
            profiles.push(chain.into());
            continue;
        }
        if !has_profile_endpoints(&entities[first]) {
            profiles.push(chain.into());
            continue;
        }
        let mut head = EndpointLocus {
            entity: first,
            start: true,
        };
        let mut tail = EndpointLocus {
            entity: first,
            start: false,
        };
        loop {
            let mut candidates = endpoint_candidates(tail, &unused, &explicit_relations, work)?;
            candidates.retain(|candidate| !ambiguous.contains(&candidate.entity));
            let Some(candidate) = (candidates.len() == 1).then(|| candidates[0]) else {
                break;
            };
            let (reversed, next_tail) = if candidate.start {
                (
                    false,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: false,
                    },
                )
            } else {
                (
                    true,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: true,
                    },
                )
            };
            unused.remove(&candidate.entity);
            chain.push_back(SketchEntityUse {
                entity: entities[candidate.entity].id().clone(),
                reversed,
            });
            tail = next_tail;
        }
        loop {
            let mut candidates = endpoint_candidates(head, &unused, &explicit_relations, work)?;
            candidates.retain(|candidate| !ambiguous.contains(&candidate.entity));
            let Some(candidate) = (candidates.len() == 1).then(|| candidates[0]) else {
                break;
            };
            let (reversed, next_head) = if candidate.start {
                (
                    true,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: false,
                    },
                )
            } else {
                (
                    false,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: true,
                    },
                )
            };
            unused.remove(&candidate.entity);
            chain.push_front(SketchEntityUse {
                entity: entities[candidate.entity].id().clone(),
                reversed,
            });
            head = next_head;
        }
        profiles.push(chain.into());
    }
    Some(profiles)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct EndpointLocus {
    entity: usize,
    start: bool,
}

fn endpoint_candidates(
    endpoint: EndpointLocus,
    available: &BTreeSet<usize>,
    explicit_relations: &BTreeMap<EndpointLocus, BTreeSet<EndpointLocus>>,
    work: &WorkBudget,
) -> Option<Vec<EndpointLocus>> {
    let mut matches = Vec::new();
    if let Some(explicit) = explicit_relations.get(&endpoint) {
        for candidate in explicit {
            if !work.charge() {
                return None;
            }
            if candidate.entity != endpoint.entity && available.contains(&candidate.entity) {
                matches.push(*candidate);
            }
        }
    }
    Some(matches)
}

fn explicit_endpoint_relations(
    profile_entities: &BTreeSet<usize>,
    entities: &[SketchEntity],
    constraints: &[SketchConstraint],
) -> BTreeMap<EndpointLocus, BTreeSet<EndpointLocus>> {
    let entity_indices = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id().as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut relations = BTreeMap::new();
    for constraint in constraints {
        if constraint.active == Some(false) {
            continue;
        }
        let SketchConstraintDefinitionInput::CoincidentLoci { loci } = constraint.definition.kind()
        else {
            continue;
        };
        let endpoints = loci
            .iter()
            .filter_map(|locus| match locus {
                SketchLocus::Start(entity) => Some(EndpointLocus {
                    entity: entity_indices.get(entity.as_str()).copied()?,
                    start: true,
                }),
                SketchLocus::End(entity) => Some(EndpointLocus {
                    entity: entity_indices.get(entity.as_str()).copied()?,
                    start: false,
                }),
                _ => None,
            })
            .filter(|locus| {
                profile_entities.contains(&locus.entity)
                    && has_profile_endpoints(&entities[locus.entity])
            })
            .collect::<BTreeSet<_>>();
        for first in endpoints.iter().copied() {
            for candidate in endpoints
                .iter()
                .copied()
                .filter(|candidate| *candidate != first)
            {
                let related = relations.entry(first).or_insert_with(BTreeSet::new);
                related.insert(candidate);
            }
        }
    }
    relations
}

fn has_profile_endpoints(entity: &SketchEntity) -> bool {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Line { .. }
        | SketchGeometryDefinition::Arc { .. }
        | SketchGeometryDefinition::Ellipse {
            bounds: Some(_), ..
        }
        | SketchGeometryDefinition::Hyperbola {
            bounds: Some(_), ..
        }
        | SketchGeometryDefinition::Parabola {
            bounds: Some(_), ..
        } => true,
        SketchGeometryDefinition::Nurbs { curve } => !curve.periodic(),
        _ => false,
    }
}

#[cfg(test)]
mod tests;

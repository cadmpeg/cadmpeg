// SPDX-License-Identifier: Apache-2.0
//! Planar sketches (§6.1), from the decoder's typed sketches.
//!
//! A sketch feature whose sketch the decoder typed names a sketch record that
//! holds its entities and relations. The plane is a construction: one
//! `Coincident` input on the built-in plane the sketch's profile names where
//! that plane precedes the sketch and the stored frame lies in it with the
//! plane's normal sense, else the
//! `Unread` input of §5.9, with the stored frame as its value. A point record
//! that several curves name is one point entity with a role for each, so a
//! coincidence of two of its ends is that entity's. An entity is
//! construction where the decoder marks it construction or reads it from a
//! curve record of state `0`, which no profile uses, except in a sketch
//! where another curve closes a loop only with the curves of state `0`;
//! another entity states no flag. A circle the decoder built from a
//! dimension record (open item DI-83) is left out where it repeats a stored
//! circle or arc of its sketch, or where no cylindrical face of the solid
//! lies on it and its center lies on a stored curve of its radius; the
//! dimensions that named it then name that curve. Only radial dimensions
//! move to a curve the center lies on, where the center is a point of that
//! curve; a native dimension also moves to a curve the circle repeats, which
//! has its center. Where another relation names it, it is construction. A
//! built circle no relation names is left out, and any other is
//! construction unless a cylindrical face of the solid lies on it. A
//! dimension binds the parameter that holds its value, and states that
//! parameter's quantity; a reference
//! dimension makes the tree parameter it binds `Driven`. A driving dimension
//! that binds no parameter states the value its parameter record stores, or
//! no value, and an entity that has no planar curve states its native kind.
//!
//! A relation on the start, end, or center of a curve where no point record
//! lies names a point entity minted there, with that role on the curve, and
//! so does a relation on a center where two point records lie and the curve
//! names no center record; a loss names each such center. A native
//! relation states each operand its record holds.
//! A reference dimension whose parameter is no parameter of the design binds
//! a `Driven` parameter minted for it, with the value its parameter record
//! stores where the record stores one of its quantity.
//!
//! A block definition is a sketch with no plane, the operation of its
//! feature. A sketch that no feature of the timeline restates is the
//! operation of a member of the scope's root `Group` (§5.2): the node that
//! binds it, else one minted for it.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, Relation,
    Subject,
};
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition as DesignDefinition, FeatureOperation, OperationFamily,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchConstraintId,
};
use cadmpeg_ir::design::ops::sketch::{
    BlockInstance, DefiningRole, Derivation, EntityDefinition, EntityForm, EntityRole,
    InterpolatedSpline, Operand, Planar, PlanarCurve, RadialMeasure, Sketch, SketchConstraint,
    SketchEntity, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, DimensionDisplay};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::design::stated_relation::{SketchLocus, Statement};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::numeric::planar::same_circle;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::topology::Sense;

use super::ops::{
    self,
    outside::{Place, Row},
};
use super::parameters::Entries;
use super::profile_check;

pub(super) mod curves;
mod helpers;
pub(super) mod points;
pub(super) mod records;
pub(super) mod relations;
pub(super) mod spatial;
mod text;

use curves::{ends, frame};
use helpers::point_of;
pub(super) use helpers::{
    drawn_points, leave_out, name_hole_positions, selector_zero_position_note, BuiltLine, Helpers,
    LeftOut, Repeated,
};
use points::{closes, curve_points, fit_points, name_fit_points};
use records::{first, Records};
use relations::{native_name, native_options, Minted, Relations};

use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::relations::{
    ArrayKind, RowDimension, RowPlace, SketchConstraint as RelationRecord,
};
use crate::design_read::sketches::{self, SketchGeometryDefinition as Geometry};
use crate::design_read::spatial_sketches;
use crate::frame::Frame;
use crate::history::project::sketch::{BlockInPlane, BlockPlane};
use crate::loss::SldprtLossCode;
use crate::resolved_features::RELATION_INSTANCE_ID_PREFIX;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

const EPS_SKETCH_INCIDENCE: f64 = 1.0e-9;

/// Largest sine of the angle between the normal of a sketch and that of the
/// principal plane that supports it.
const SUPPORT_NORMAL_SINE: f64 = 4.472_135_953_881_545e-5;

const EPS_AXIS_ALONG_NORMAL: f64 = 1.0e-8;

#[derive(Default)]
pub(super) struct Sketches {
    pub(super) records: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) block_instances: HashMap<FeatureId, SketchEntityId>,
    pub(super) driven: Vec<DesignParameter>,
    pub(super) references: HashSet<ParameterId>,
    pub(super) bound: HashMap<ParameterId, Quantity>,
    pub(super) measured: HashMap<ParameterId, DimensionDisplay>,
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    pub(super) outside_profile: Vec<SketchEntityId>,
    pub(super) dimension_circles: Vec<DimensionCircle>,
    pub(super) outside: Vec<Feature>,
    pub(super) native_entities: Vec<SketchEntityId>,
    pub(super) texts: Vec<SketchEntityId>,
    pub(super) unplaced_texts: Vec<SketchEntityId>,
    pub(super) unstyled_texts: Vec<(SketchEntityId, &'static str)>,
    pub(super) unbound: Vec<SketchConstraintId>,
    pub(super) unplaced: Vec<SketchConstraintId>,
    pub(super) ambiguous: Vec<points::AmbiguousText>,
    pub(super) single_point: Vec<SketchConstraintId>,
    pub(super) not_applied: Vec<SketchConstraintId>,
    pub(super) spatial_not_applied: Vec<SpatialSketchConstraintId>,
    /// The rows with an operand outside their sketch.
    pub(super) rows: Vec<super::ops::outside::Row>,
    pub(super) dimensions: Vec<super::ops::dimensions::RowDimension>,
    /// The dimensions that the design does not state.
    pub(super) unstated_dimensions: Vec<SketchConstraintId>,
    /// The entities that are projections of model geometry.
    pub(super) derived: Vec<(SketchEntityId, Derivation)>,
    /// The entities that their sketch deleted.
    pub(super) deleted: HashSet<SketchEntityId>,
    /// The ends of the curves that state none, as a spline without end knots.
    pub(super) evaluated_ends: HashMap<SketchEntityId, [FinitePoint2; 2]>,
    /// The rows that the definition of a derived entity or a pattern states.
    pub(super) stated_rows: Vec<SketchConstraintId>,
    /// The rows with an operand outside their sketch that has no name in the design.
    pub(super) unnamed_references: Vec<SketchConstraintId>,
    /// The rows that hold a point or a tangent on an ellipse past the ends of its arc.
    pub(super) past_arcs: Vec<SketchConstraintId>,
    pub(super) unnamed_spatial: Vec<cadmpeg_ir::design::ids::SpatialSketchConstraintId>,
    pub(super) native_relations: Vec<SketchConstraintId>,
    pub(super) helpers: Helpers,
    pub(super) repeated: Vec<Repeated>,
    pub(super) built_lines: Vec<BuiltLine>,
    pub(super) merged: Vec<(SketchEntity<Planar>, SketchEntityId)>,
    pub(super) helper_points: HashMap<SketchEntityId, sketches::Helper>,
    /// Each point that a record of a sketch states, with its helper kind. A
    /// point the decoder makes for a curve end, a relation or a block
    /// insertion is not in it.
    pub(super) point_records: HashMap<SketchEntityId, Option<sketches::Helper>>,
    pub(super) stored: HashMap<SketchId, Stored>,
    pub(super) spatial: Vec<spatial::Restated>,
}

impl Sketches {
    pub(super) fn instance_loss(&self, node: &Node) -> Option<LossNote> {
        let Role::Instance {
            block, placement, ..
        } = &node.role
        else {
            return None;
        };
        let stated = self.block_instances.get(&node.id);
        if stated.is_some_and(|id| {
            self.entities.iter().any(|entity| {
                &entity.id == id
                    && matches!(&entity.definition, EntityDefinition::Defined { form, .. }
                    if matches!(form.as_ref(), EntityForm::BlockInstance(BlockInstance {
                        placement: Some(_),
                        ..
                    })))
            })
        }) {
            return None;
        }
        let reason = if block.is_none() {
            "the definition is unresolved"
        } else if placement.is_none() {
            "the placement is unresolved"
        } else if stated.is_some() {
            "the placement is no similarity in the plane of the host sketch"
        } else {
            "the host sketch entity binding is unresolved"
        };
        let state = if stated.is_some() {
            "the sketch states the block instance without its placement"
        } else {
            "the block instance remains native"
        };
        Some(
            SldprtLossCode::DesignSketchBlockInstanceNative
                .note(format!("{}: {state}: {reason}.", node.id)),
        )
    }
}

pub(super) struct Stored {
    pub(super) configuration: Option<String>,
    pub(super) frame: Option<Frame>,
    pub(super) inward: bool,
    pub(super) loops: Vec<Vec<SketchEntityId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DimensionCircle {
    entity: SketchEntityId,
    reading: Reading,
    outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Reading {
    Repeats(Candidate),
    OnCurve(Candidate),
    RepeatsBuilt(SketchEntityId),
    NoCurveOfRadius,
    Unwitnessed,
    Unplaced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    curve: SketchEntityId,
    among: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Redirected(Vec<String>),
    Unnamed,
    Kept(Vec<String>),
    Construction,
}

impl Outcome {
    fn left_out(&self) -> bool {
        matches!(self, Self::Redirected(_) | Self::Unnamed)
    }
}

impl DimensionCircle {
    pub(super) fn text(&self) -> String {
        let first = |among: usize| match among {
            1 => String::new(),
            _ => format!(", the first of {among} such curves on one carrier"),
        };
        let reading = match &self.reading {
            Reading::Repeats(Candidate { curve, among }) => {
                format!("it repeats {}{}", curve.as_str(), first(*among))
            }
            Reading::OnCurve(Candidate { curve, among }) => format!(
                "its center lies on {}, of its radius{}",
                curve.as_str(),
                first(*among)
            ),
            Reading::RepeatsBuilt(circle) => format!("it repeats {}", circle.as_str()),
            Reading::NoCurveOfRadius if self.outcome == Outcome::Unnamed => {
                "no stored curve of its sketch has its radius and no face of the solid lies \
                 on it"
                    .to_owned()
            }
            Reading::NoCurveOfRadius => "no stored curve of its sketch has its radius and no \
                                         face of the solid lies on it, so the profile lacks the \
                                         circle its dimension measures"
                .to_owned(),
            Reading::Unwitnessed => "no face of the solid lies on it".to_owned(),
            Reading::Unplaced => {
                "its sketch has no resolved frame to compare with the solid".to_owned()
            }
        };
        let outcome = match &self.outcome {
            Outcome::Redirected(dimensions) => match dimensions.as_slice() {
                [dimension] => format!("left out; the dimension {dimension} names that curve"),
                _ => format!(
                    "left out; the dimensions {} name that curve",
                    dimensions.join(", ")
                ),
            },
            Outcome::Unnamed => "left out; no relation names it".to_owned(),
            Outcome::Kept(relations) => match relations.as_slice() {
                [relation] => format!(
                    "construction; the relation {relation} names it and does not move to that \
                     curve"
                ),
                _ => format!(
                    "construction; the relations {} name it and do not move to that curve",
                    relations.join(", ")
                ),
            },
            Outcome::Construction => "construction".to_owned(),
        };
        format!("{} ({reading}; {outcome})", self.entity.as_str())
    }

    pub(super) fn charged(&self) -> bool {
        !matches!(
            (&self.reading, &self.outcome),
            (
                Reading::Repeats(Candidate { among: 1, .. }),
                Outcome::Redirected(_)
            )
        )
    }
}

pub(super) struct Context<'a> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    pub(super) records: &'a Records<'a>,
    pub(super) entries: &'a Entries<'a>,
    pub(super) scope: &'a ProductDefinitionId,
    pub(super) supports: &'a HashMap<FeatureId, (FeatureId, PrincipalEntity)>,
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    pub(super) geometry: &'a cadmpeg_ir::brep::Topology,
    pub(super) linear: f64,
}

pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
) -> Result<Sketches, ResourceLimit> {
    let mut out = Sketches::default();
    let mut preceding = HashSet::new();
    for feature in features.iter_mut() {
        match timeline_sketch(feature, context.records) {
            TimelineSketch::Spatial(record) => {
                spatial::restate(&feature.id, record, context, &Anchor::Input, &mut out);
                feature.definition.operation = FeatureOperation::SpatialSketch(record.id.clone());
            }
            TimelineSketch::Planar(record, block) => {
                let holder = if block {
                    Holder::Block
                } else {
                    Holder::Ordered(
                        context
                            .supports
                            .get(&feature.id)
                            .filter(|(datum, _)| preceding.contains(datum)),
                    )
                };
                restate(&feature.id, record, context, holder, &mut out)?;
                feature.definition.operation = FeatureOperation::Sketch(record.id.clone());
            }
            TimelineSketch::Unread(reason) => out.unprojected.push((feature.id.clone(), reason)),
            TimelineSketch::Other => {}
        }
        preceding.insert(feature.id.clone());
    }
    let enclosed = cadmpeg_core::decode::unique_keys(
        features
            .iter()
            .filter_map(|feature| Some(&enclosed_profile(feature, context.records)?.id)),
    );
    for feature in features.iter() {
        let Some(record) = enclosed_profile(feature, context.records) else {
            continue;
        };
        if enclosed.contains(&record.id) && !out.records.iter().any(|sketch| sketch.id == record.id)
        {
            restate(
                &feature.id,
                record,
                context,
                Holder::Ordered(None),
                &mut out,
            )?;
        }
    }
    out.outside = outside(features, context, &mut out)?;
    block_instances(context.records, &mut out);
    Ok(out)
}

fn enclosed_profile<'a>(feature: &Feature, records: &Records<'a>) -> Option<&'a sketches::Sketch> {
    let (Role::Extrude(profile) | Role::Revolve(profile) | Role::Sweep { profile, .. }) =
        &records.node(&feature.id)?.role
    else {
        return None;
    };
    let Profile::Sketch(sketch) = profile else {
        return None;
    };
    let planar = records.planar(sketch)?;
    if planar.owner.is_some() {
        return None;
    }
    planar.record
}

struct PlacedBlock<'a> {
    node: &'a Node,
    host: &'a SketchId,
    block: &'a SketchId,
    id: SketchEntityId,
    insertion: Option<(SketchEntityId, FinitePoint2)>,
    placed: Option<BlockInPlane>,
    copies: Vec<(usize, SketchEntityId, PlanarCurve)>,
}

fn block_instances(records: &Records<'_>, out: &mut Sketches) {
    if !records
        .read
        .nodes
        .iter()
        .any(|node| matches!(node.role, Role::Instance { .. }))
    {
        return;
    }
    let mut copies = HashMap::<_, Vec<_>>::new();
    for entity in &records.read.sketch_entities {
        if let Some(id) = entity.projection_instance() {
            copies.entry(id).or_default().push(entity);
        }
    }
    let design = DesignEntities {
        sketches: out.records.iter().map(|sketch| &sketch.id).collect(),
        positions: first(
            out.entities
                .iter()
                .enumerate()
                .map(|(position, entity)| (entity.id.as_str(), position)),
        ),
        points: cadmpeg_core::decode::unique_entries(
            out.entities
                .iter()
                .filter(|entity| point_of(entity).is_some())
                .filter_map(|entity| {
                    Some((
                        (&entity.sketch, entity.native_ref.as_ref()?.as_str()),
                        &entity.id,
                    ))
                }),
        ),
        entities: &out.entities,
    };
    let placed = records
        .read
        .nodes
        .iter()
        .filter_map(|node| {
            let copies = copies.get(node.id.as_str()).map_or(&[][..], Vec::as_slice);
            placed_block(records, node, copies, &design)
        })
        .collect::<Vec<_>>();
    for block in placed {
        for (position, of, curve) in block.copies {
            out.entities[position].definition = EntityDefinition::Defined {
                form: Box::new(EntityForm::Instanced {
                    instance: block.id.clone(),
                    of,
                }),
                solved: Some(curve),
            };
        }
        let entity = |id, definition, roles| SketchEntity {
            roles,
            native_ref: native_record_id(block.node.native_ref.clone()),
            ..SketchEntity::new(id, block.host.clone(), definition)
        };
        let turn = block.placed.filter(|placed| !placed.mirrored);
        out.entities.push(entity(
            block.id.clone(),
            EntityDefinition::Defined {
                form: Box::new(EntityForm::BlockInstance(BlockInstance {
                    angle: turn.map(|placed| Dimension::Literal(placed.angle)),
                    scale: turn.map(|placed| Dimension::Literal(placed.scale.into())),
                    placement: block.placed.map(|placed| placed.transform),
                    ..BlockInstance::new(block.block.clone())
                })),
                solved: None,
            },
            Vec::new(),
        ));
        if let Some((point, insertion)) = block.insertion {
            out.entities.push(entity(
                point,
                EntityDefinition::Free(PlanarCurve::Point(insertion)),
                vec![EntityRole {
                    of: block.id.clone(),
                    role: DefiningRole::Insertion,
                }],
            ));
        }
        out.block_instances.insert(block.node.id.clone(), block.id);
    }
}

/// The entity of the host sketch that states the block instance of `feature`.
pub(super) fn block_entity(feature: &FeatureId) -> Option<SketchEntityId> {
    let key = feature.as_str().split_once('#')?.1;
    SketchEntityId::mint(format!("sldprt:model:sketch-entity#block:{key}")).ok()
}

struct DesignEntities<'a> {
    sketches: HashSet<&'a SketchId>,
    entities: &'a [SketchEntity<Planar>],
    positions: HashMap<&'a str, usize>,
    points: HashMap<(&'a SketchId, &'a str), &'a SketchEntityId>,
}

fn placed_block<'a>(
    records: &Records<'a>,
    node: &'a Node,
    copied: &[&'a sketches::SketchEntity],
    design: &DesignEntities<'_>,
) -> Option<PlacedBlock<'a>> {
    let Role::Instance {
        block: Some((_, block)),
        host,
        origin,
        placement,
    } = &node.role
    else {
        return None;
    };
    let (block, true) = records.node(block)?.owned_sketch()? else {
        return None;
    };
    let host = if let Some(copy) = copied.first() {
        &copy.sketch
    } else {
        let (host, false) = records.node(host.as_ref()?)?.owned_sketch()? else {
            return None;
        };
        host
    };
    if host == block || !design.sketches.contains(host) || !design.sketches.contains(block) {
        return None;
    }
    let mut copies = Vec::new();
    let mut bound = HashSet::new();
    for copy in copied {
        let of = copy.projection_source()?;
        let position = *design.positions.get(copy.id().as_str())?;
        if copy.sketch != *host
            || !design.positions.contains_key(of.as_str())
            || !bound.insert(position)
        {
            return None;
        }
        copies.push((position, of.clone(), copy.geometry.planar_curve()?));
    }
    let mut points = Vec::new();
    for copy in copied {
        let [start, end] = copy.endpoint_refs.as_slice() else {
            continue;
        };
        for (native, side) in [(start, "start"), (end, "end")] {
            let Some(&position) = design
                .positions
                .get(format!("{}/{side}-point", copy.id()).as_str())
            else {
                continue;
            };
            let entity = &design.entities[position];
            let stated = entity.native_ref.as_ref().map(Identity::as_str) == Some(native);
            let (EntityDefinition::Free(curve @ PlanarCurve::Point(_)), true) =
                (&entity.definition, stated)
            else {
                continue;
            };
            if let Some(&of) = design.points.get(&(block, native.as_str())) {
                if bound.insert(position) {
                    points.push((position, of.clone(), curve.clone()));
                }
            }
        }
    }
    copies.extend(points);
    let key = node.id.as_str().split_once('#')?.1;
    let id = block_entity(&node.id)?;
    let plane = records
        .planar(host)
        .and_then(|sketch| sketch.record)
        .and_then(BlockPlane::of);
    let placed = plane
        .zip(*placement)
        .and_then(|(plane, placement)| plane.place(placement));
    let insertion = placed.map(|placed| placed.insertion).or_else(|| {
        let plane = plane?;
        plane.point(origin.as_ref()?.get())
    });
    Some(PlacedBlock {
        node,
        host,
        block,
        id,
        insertion: insertion.and_then(|at| {
            let id = format!("sldprt:model:sketch-entity#block-insertion:{key}");
            Some((SketchEntityId::mint(id).ok()?, at))
        }),
        placed,
        copies,
    })
}

pub(super) fn owners_outside(records: &Records<'_>, features: &[Feature]) -> HashSet<FeatureId> {
    let stated = records.read;
    if stated.sketches.is_empty() && stated.spatial_sketches.is_empty() {
        return HashSet::new();
    }
    let mut planar = HashSet::new();
    let mut spatial = HashSet::new();
    let mut timeline = HashSet::new();
    for feature in features {
        timeline.insert(&feature.id);
        match timeline_sketch(feature, records) {
            TimelineSketch::Planar(record, _) => {
                planar.insert(&record.id);
            }
            TimelineSketch::Spatial(record) => {
                spatial.insert(&record.id);
            }
            TimelineSketch::Unread(_) | TimelineSketch::Other => {}
        }
    }
    stated
        .sketches
        .iter()
        .filter(|record| !planar.contains(&record.id))
        .filter_map(|record| records.planar(&record.id)?.owner.map(|(owner, _)| owner))
        .chain(
            stated
                .spatial_sketches
                .iter()
                .filter(|record| !spatial.contains(&record.id))
                .filter_map(|record| records.spatial(&record.id)?.owner),
        )
        .filter(|owner| !timeline.contains(&owner.id))
        .map(|owner| owner.id.clone())
        .collect()
}

fn outside_owner(
    source: Option<&crate::design_read::nodes::Node>,
    fallback_name: Option<&str>,
    timeline: &HashSet<&FeatureId>,
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    sketch_id: &str,
    operation: FeatureOperation,
) -> Feature {
    let id = source
        .map(|node| node.id.clone())
        .filter(|id| !timeline.contains(id))
        .unwrap_or_else(|| minted_owner(namespace, sketch_id));
    Feature {
        name: source
            .and_then(|node| node.name.clone())
            .or_else(|| fallback_name.map(str::to_owned)),
        suppressed: source.map(|node| Dimension::Literal(node.suppressed)),
        native_ref: source.and_then(|node| native_record_id(node.native_ref.clone())),
        ..Feature::new(
            id,
            DesignDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
        )
    }
}

fn outside(
    features: &[Feature],
    context: &Context<'_>,
    out: &mut Sketches,
) -> Result<Vec<Feature>, ResourceLimit> {
    let timeline = features
        .iter()
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let records = context.records;
    let restated = out
        .records
        .iter()
        .map(|sketch| sketch.id.clone())
        .collect::<HashSet<_>>();
    let mut owners = Vec::new();
    let planar_ns = cadmpeg_ir::identity_namespace!("sldprt", "design", "sketch-owner");
    for record in &records.read.sketches {
        if restated.contains(&record.id) {
            continue;
        }
        let (source, block) = records
            .planar(&record.id)
            .and_then(|sketch| sketch.owner)
            .map_or((None, false), |(owner, block)| (Some(owner), block));
        let owner = outside_owner(
            source,
            record.name.as_deref(),
            &timeline,
            &planar_ns,
            record.id.as_str(),
            FeatureOperation::Sketch(record.id.clone()),
        );
        let holder = if block {
            Holder::Block
        } else {
            Holder::Unordered
        };
        restate(&owner.id, record, context, holder, out)?;
        owners.push(owner);
    }
    let restated = out
        .spatial
        .iter()
        .map(|restated| restated.sketch.id.clone())
        .collect::<HashSet<_>>();
    let spatial_ns = cadmpeg_ir::identity_namespace!("sldprt", "design", "spatial-sketch-owner");
    for record in &records.read.spatial_sketches {
        if restated.contains(&record.id) {
            continue;
        }
        let source = records.spatial(&record.id).and_then(|sketch| sketch.owner);
        let owner = outside_owner(
            source,
            record.name.as_deref(),
            &timeline,
            &spatial_ns,
            record.id.as_str(),
            FeatureOperation::SpatialSketch(record.id.clone()),
        );
        spatial::restate(&owner.id, record, context, &Anchor::Current, out);
        owners.push(owner);
    }
    Ok(owners)
}

fn minted_owner(namespace: &cadmpeg_ir::ids::IdentityNamespace, sketch: &str) -> FeatureId {
    FeatureId::compose(
        namespace,
        cadmpeg_ir::ids::IdentityKey::from(sketch.len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(sketch)),
    )
}

enum TimelineSketch<'a> {
    Planar(&'a sketches::Sketch, bool),
    Spatial(&'a spatial_sketches::SpatialSketch),
    Unread(&'static str),
    Other,
}

fn timeline_sketch<'a>(feature: &Feature, records: &Records<'a>) -> TimelineSketch<'a> {
    let node = match &feature.definition.operation {
        FeatureOperation::Unresolved {
            family: OperationFamily::SpatialSketch,
            ..
        } => {
            return records
                .node(&feature.id)
                .and_then(Node::spatial_sketch)
                .and_then(|id| records.spatial(id)?.record)
                .map_or(TimelineSketch::Other, TimelineSketch::Spatial);
        }
        FeatureOperation::Unresolved {
            family: OperationFamily::Sketch,
            ..
        } => {
            let Some(node) = records.node(&feature.id) else {
                return TimelineSketch::Unread("the sketch feature has no decoded record");
            };
            if let Some(record) = node
                .spatial_sketch()
                .and_then(|id| records.spatial(id)?.record)
            {
                return TimelineSketch::Spatial(record);
            }
            node
        }
        FeatureOperation::Native { .. } => {
            let Some(node) = records
                .node(&feature.id)
                .filter(|node| node.owned_sketch().is_some_and(|(_, block)| block))
            else {
                return TimelineSketch::Other;
            };
            node
        }
        _ => return TimelineSketch::Other,
    };
    let Some((id, block)) = node.owned_sketch() else {
        return TimelineSketch::Unread(if node.is_unbound_sketch() {
            "the sketch feature names no planar sketch"
        } else {
            "the sketch feature has no decoded sketch"
        });
    };
    records.planar(id).and_then(|sketch| sketch.record).map_or(
        TimelineSketch::Unread("the sketch record is missing"),
        |record| TimelineSketch::Planar(record, block),
    )
}

/// The container member that owns a sketch: a feature of the timeline, with
/// the principal plane its sketch can lie on, a member of an unordered
/// container (§5.8, Anchors), or the feature of a block definition, which
/// has no plane.
#[derive(Clone, Copy)]
enum Holder<'a> {
    Ordered(Option<&'a (FeatureId, PrincipalEntity)>),
    Unordered,
    Block,
}

fn restate(
    owner: &FeatureId,
    record: &sketches::Sketch,
    context: &Context<'_>,
    holder: Holder<'_>,
    out: &mut Sketches,
) -> Result<(), ResourceLimit> {
    let unread = records::Planar::default();
    let records::Planar {
        entities,
        constraints: relations,
        texts,
        ..
    } = context.records.planar(&record.id).unwrap_or(&unread);
    let (not_applied, relations) = relations
        .iter()
        .copied()
        .partition::<Vec<_>, _>(|constraint| {
            constraint.definition.not_applied()
                || context.records.unapplied(constraint.native_ref.as_deref())
        });
    out.not_applied
        .extend(not_applied.iter().map(|constraint| constraint.id.clone()));
    let mut sketch_entities = Vec::with_capacity(entities.len());
    let mut outside_profile = Vec::new();
    let forms = entities
        .iter()
        .map(|entity| entity.geometry.planar_curve())
        .collect::<Vec<_>>();
    let mut readings = Vec::with_capacity(entities.len());
    let topology = std::cell::OnceCell::new();
    for index in 0..entities.len() {
        let reading = reading(
            index,
            entities,
            &readings,
            record,
            context.geometry,
            &topology,
        )?;
        readings.push(reading);
    }
    let needed = needed_state_zero(
        &record.id,
        entities,
        &forms,
        &readings,
        context.outside_profile,
    );
    let stored = entities
        .iter()
        .zip(&readings)
        .filter(|(_, reading)| reading.is_none())
        .map(|(entity, _)| *entity)
        .collect::<Vec<_>>();
    let endpoint_points = endpoint_points(context.ctx, &stored)?;
    let stored = stored
        .into_iter()
        .chain(&endpoint_points)
        .collect::<Vec<_>>();
    let stated = relations
        .iter()
        .map(|constraint| constraint.definition.kind().stated())
        .collect::<Vec<_>>();
    let row = |constraint: &RelationRecord| context.records.row(&constraint.id);
    let own = relations
        .iter()
        .copied()
        .filter_map(row)
        .flat_map(|row| &row.operands)
        .filter_map(|(_, place)| match place {
            RowPlace::Own(locus) => Some(locus.place()),
            RowPlace::Outside(_) => None,
        });
    let sized = context.records.dimensions(&record.id);
    let sized = sized.map(|dimension| (dimension, dimension_places(dimension)));
    let sized = sized.collect::<Vec<_>>();
    let measured = sized.iter().filter_map(|(_, places)| places.as_ref());
    let measured = measured.flatten();
    let measured = measured.filter_map(|(_, place)| match place {
        RowPlace::Own(locus) => Some(locus.place()),
        RowPlace::Outside(_) => None,
    });
    let named = stated
        .iter()
        .flat_map(|(_, stated)| stated.places())
        .chain(own)
        .chain(measured);
    let (points, ambiguous) = curve_points(context.ctx, &stored, named, context.linear)?;
    out.ambiguous.extend(ambiguous);
    for ((entity, form), reading) in entities
        .iter()
        .zip(forms.iter().cloned())
        .zip(readings.iter())
    {
        let fit = fit_points(entity);
        let definition = match form {
            Some(form) => EntityDefinition::Free(form),
            None if !fit.is_empty() => EntityDefinition::Defined {
                form: Box::new(EntityForm::Interpolated(InterpolatedSpline {
                    closed: closes(fit).then_some(true),
                    ..InterpolatedSpline::new()
                })),
                solved: None,
            },
            None => {
                out.native_entities.push(entity.id().clone());
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(native_name(entity_kind(
                        &entity.geometry,
                    )))),
                    solved: None,
                }
            }
        };
        let outside = !entity.construction_read()
            && context.outside_profile.contains(entity.id())
            && !needed.contains(entity.id());
        if outside && !entity.construction {
            outside_profile.push(entity.id().clone());
        }
        let mut native_options = NativeOptions::new();
        if let Some(source) = entity.native_ref.as_deref().filter(|source| {
            source.split_once(':').is_some_and(|(ordinal, rest)| {
                ordinal.parse::<usize>().is_ok() && rest.starts_with("sldprt:brep:edge#")
            })
        }) {
            if let Some(source) = cadmpeg_core::text::NonBlankString::new(source) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("sldprt:profile_edge"),
                    NativeOption::Text(Dimension::Literal(source)),
                );
            }
        }
        sketch_entities.push(SketchEntity {
            roles: points.roles(entity.id()),
            construction: if entity.construction_read() {
                Some(entity.construction)
            } else {
                (entity.construction || outside || reading.is_some()).then_some(true)
            },
            native_options,
            native_ref: entity.native_ref.clone().and_then(native_record_id),
            ..SketchEntity::new(entity.id().clone(), record.id.clone(), definition)
        });
    }
    sketch_entities.extend(endpoint_points.iter().filter_map(|point| {
        Some(SketchEntity {
            roles: points.roles(point.id()),
            native_ref: point.native_ref.clone().and_then(native_record_id),
            ..SketchEntity::new(
                point.id().clone(),
                record.id.clone(),
                EntityDefinition::Free(point.geometry.planar_curve()?),
            )
        })
    }));
    sketch_entities.extend(points.minted(&record.id));
    name_fit_points(entities, &mut sketch_entities);
    let mut constraints = Vec::new();
    let mut minted = Minted::default();
    let at = match holder {
        Holder::Ordered(_) => Anchor::Input,
        Holder::Unordered | Holder::Block => Anchor::Current,
    };
    let mut held = Relations {
        context,
        owner,
        points: &points,
        curves: first(
            entities
                .iter()
                .zip(&forms)
                .filter_map(|(entity, form)| Some((entity.id(), form.as_ref()?))),
        ),
        records: cadmpeg_core::decode::unique_entries(
            entities
                .iter()
                .filter_map(|entity| Some((entity.native_ref.as_deref()?, entity.id()))),
        ),
        at: &at,
    };
    for (dimension, operands) in &sized {
        let operands = operands.as_ref();
        let operands = operands.and_then(|operands| places_of(&points, operands));
        out.dimensions.push(ops::dimensions::RowDimension {
            relation: dimension.id.clone(),
            sketch: record.id.clone(),
            owner: owner.clone(),
            class: dimension.class.clone(),
            name: dimension.name.clone(),
            measure: dimension.measure,
            operands,
        });
    }
    for (constraint, (name, stated)) in relations.iter().zip(&stated) {
        if let Some(row) = row(constraint) {
            if let Some(operands) = places_of(&points, &row.operands) {
                out.rows.push(Row {
                    relation: constraint.id.clone(),
                    owner: owner.clone(),
                    code: row.code,
                    operands,
                    size: row.size.clone(),
                });
            }
        }
        let (statement, binding, unbound) = held.relation(constraint, (name, stated), &minted);
        if statement == Statement::OnePoint {
            out.single_point.push(constraint.id.clone());
            continue;
        }
        if unbound {
            out.unbound.push(constraint.id.clone());
        }
        if points.unplaced(&stated.places()) {
            out.unplaced.push(constraint.id.clone());
        }
        if let Some(binding) = binding {
            minted.bind(binding, constraint.driving, context, out);
        }
        constraints.extend(
            statement.constraints(
                constraint.id.clone(),
                &record.id,
                native_options(constraint.definition.kind()),
                constraint
                    .native_ref
                    .clone()
                    .and_then(native_record_id)
                    .as_ref(),
            ),
        );
    }
    out.driven.extend(minted.parameters);
    let dimension_circles = settle(entities, readings, &mut constraints);
    let left_out = dimension_circles
        .iter()
        .filter(|(_, circle)| circle.outcome.left_out())
        .map(|(_, circle)| &circle.entity)
        .collect::<HashSet<_>>();
    sketch_entities.retain(|kept| !left_out.contains(&kept.id));
    let uses = record
        .profiles
        .iter()
        .flatten()
        .map(|usage| &usage.entity)
        .collect::<HashSet<_>>();
    let repeated = helpers::repeats(
        entities,
        context.outside_profile,
        |id| needed.contains(&id) || uses.contains(&id),
        &mut constraints,
    );
    let built = helpers::built_lines(
        entities,
        |id| needed.contains(&id) || uses.contains(&id),
        &mut constraints,
    );
    let pairs = repeated
        .iter()
        .map(|repeat| (&repeat.dropped, &repeat.kept))
        .chain(built.iter().map(|line| (&line.dropped, &line.kept)))
        .collect::<HashMap<_, _>>();
    let gone = pairs.keys().copied().collect::<HashSet<_>>();
    let tied = repeated
        .iter()
        .flat_map(|repeat| &repeat.tied)
        .collect::<HashSet<_>>();
    out.merged.extend(
        sketch_entities
            .iter()
            .filter_map(|entity| Some((entity.clone(), (*pairs.get(&entity.id)?).clone()))),
    );
    sketch_entities.retain(|kept| !gone.contains(&kept.id));
    for kept in &mut sketch_entities {
        kept.roles.retain(|role| !gone.contains(&role.of));
    }
    let slots = &context.records.read.row_relations.slots;
    let paths = texts.iter().map(|stored| {
        let path = stored.path.as_ref()?;
        let drawn = slots.get(&(record.id.clone(), path.kind, path.slot))?;
        let curve = pairs.get(drawn).copied().unwrap_or(drawn);
        let curve = sketch_entities.iter().find(|entity| &entity.id == curve)?;
        text::laid_along(curve, &path.characters)
    });
    let paths = paths.collect::<Vec<_>>();
    outside_profile.retain(|id| !gone.contains(id));
    out.native_entities.retain(|id| !gone.contains(id));
    out.unbound.retain(|id| !tied.contains(id));
    out.unplaced.retain(|id| !tied.contains(id));
    let stored_ids = entities
        .iter()
        .map(|entity| entity.id())
        .collect::<HashSet<_>>();
    let sketch_helpers = helpers::sketch_helpers(
        entities,
        sketch_entities
            .iter()
            .filter(|entity| !stored_ids.contains(&&entity.id)),
        &uses,
        &constraints,
    );
    out.helpers.records.extend(sketch_helpers.records);
    out.helpers.point_types.extend(sketch_helpers.point_types);
    out.helpers.curves.extend(sketch_helpers.curves);
    out.helpers
        .selector_zero
        .extend(sketch_helpers.selector_zero);
    out.helper_points.extend(
        entities
            .iter()
            .filter(|entity| matches!(entity.geometry.definition(), Geometry::Point { .. }))
            .filter_map(|entity| {
                let helper = entity.helper.filter(|helper| helper.no_position())?;
                Some((entity.id().clone(), helper))
            }),
    );
    let deleted = entities.iter();
    let deleted = deleted.filter(|entity| entity.helper == Some(sketches::Helper::Deleted));
    out.deleted
        .extend(deleted.map(|entity| entity.id().clone()));
    out.point_records.extend(
        entities
            .iter()
            .filter(|entity| matches!(entity.geometry.definition(), Geometry::Point { .. }))
            .map(|entity| (entity.id().clone(), entity.helper)),
    );
    out.helpers.derived.extend(sketch_helpers.derived);
    out.helpers.relations.extend(sketch_helpers.relations);
    out.repeated.extend(repeated);
    out.built_lines.extend(built);
    out.records.push(Sketch {
        name: record.name.clone(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
        ..Sketch::new(
            record.id.clone(),
            owner.clone(),
            match holder {
                Holder::Block => SketchPlane::Block,
                Holder::Ordered(_) | Holder::Unordered => {
                    SketchPlane::Placed(Box::new(placement(record.placement, holder)))
                }
            },
            SketchSolve::new(EvaluationStatus::Current),
        )
    });
    out.stored.insert(
        record.id.clone(),
        Stored {
            configuration: record.configuration.clone(),
            frame: record.resolved_placement(),
            inward: record.placement.inward_normal(),
            loops: record
                .profiles
                .iter()
                .map(|uses| {
                    let entities = uses.iter().map(|usage| usage.entity.clone());
                    entities.collect()
                })
                .collect(),
        },
    );
    out.entities.extend(sketch_entities);
    for (stored, path) in texts.iter().zip(paths) {
        text::restate(stored, path, out);
    }
    out.outside_profile.extend(outside_profile);
    out.dimension_circles.extend(
        dimension_circles
            .into_iter()
            .filter(|(construction, circle)| !construction || circle.outcome.left_out())
            .map(|(_, circle)| circle),
    );
    out.native_relations.extend(
        constraints
            .iter()
            .filter(|constraint| matches!(constraint.relation, SketchRelation::Native { .. }))
            .map(|constraint| constraint.id.clone()),
    );
    out.constraints.extend(constraints);
    Ok(())
}

/// The operands of `dimension`. A distance names the center of a circle or an arc.
fn dimension_places(dimension: &RowDimension) -> Option<Vec<(ArrayKind, RowPlace)>> {
    let centered = dimension.class.ends_with("Dist");
    let operands = dimension.operands.as_ref()?;
    let operands = operands.iter().map(|(kind, place)| match place {
        RowPlace::Own(SketchLocus::Entity(arc)) if centered && *kind == ArrayKind::Arc => (
            ArrayKind::Point,
            RowPlace::Own(SketchLocus::Center(arc.clone())),
        ),
        place => (*kind, place.clone()),
    });
    Some(operands.collect())
}

/// The operands with the entity that states each place of the sketch.
fn places_of(
    points: &CurvePoints<'_>,
    operands: &[(ArrayKind, RowPlace)],
) -> Option<Vec<(ArrayKind, Place)>> {
    let operands = operands.iter().map(|(kind, place)| {
        let place = match place {
            RowPlace::Own(locus) => Place::Own(match locus.place() {
                (entity, None) => entity.clone(),
                (curve, Some(point)) => points.at(curve, point)?.0.clone(),
            }),
            RowPlace::Outside(projection) => Place::Outside(projection.clone()),
        };
        Some((*kind, place))
    });
    operands.collect()
}

impl Sketches {
    /// State the relations of the rows that name entities outside their sketch in place of the
    /// native ones, and leave out the rows that state a projection.
    pub(super) fn state_rows(&mut self, stated: super::ops::outside::Stated) {
        let mut relations = stated.relations.into_iter().collect::<HashMap<_, _>>();
        let projected = stated.derived.iter().map(|(row, ..)| row);
        let projected = projected.chain(&stated.members).collect::<HashSet<_>>();
        self.native_relations
            .retain(|row| !relations.contains_key(row) && !projected.contains(row));
        let constraints = std::mem::take(&mut self.constraints);
        for constraint in constraints {
            if projected.contains(&constraint.id) {
                continue;
            }
            match relations.remove(&constraint.id) {
                Some(statement) => self.constraints.extend(statement.constraints(
                    constraint.id,
                    &constraint.sketch,
                    NativeOptions::new(),
                    constraint.native_ref.as_ref(),
                )),
                None => self.constraints.push(constraint),
            }
        }
        self.unnamed_references = stated.unnamed;
        self.past_arcs = stated.past_arcs;
        let rows = stated.derived.iter().map(|(row, ..)| row.clone());
        self.stated_rows = rows.chain(stated.members).collect();
        self.derived = stated
            .derived
            .into_iter()
            .map(|(_, entity, derivation)| (entity, derivation))
            .collect();
    }

    /// Keep how each parameter that a radial dimension binds is shown.
    pub(super) fn measure(&mut self) {
        let radial = self.constraints.iter();
        let radial = radial.filter_map(|constraint| match &constraint.relation {
            SketchRelation::Radial {
                measure,
                value: Dimension::Parameter(parameter),
                ..
            } => {
                let display = match measure {
                    RadialMeasure::Diameter => DimensionDisplay::Diameter,
                    _ => DimensionDisplay::Radius,
                };
                Some((parameter.clone(), display))
            }
            _ => None,
        });
        self.measured.extend(radial);
    }

    /// Define each entity that a projection of model geometry places by that projection.
    pub(super) fn derive_entities(&mut self) {
        let derived = std::mem::take(&mut self.derived);
        let mut derived = derived.into_iter().collect::<HashMap<_, _>>();
        for entity in &mut self.entities {
            let EntityDefinition::Free(curve) = &entity.definition else {
                continue;
            };
            if let Some(derivation) = derived.remove(&entity.id) {
                entity.definition = EntityDefinition::Defined {
                    form: Box::new(EntityForm::Derived(Box::new(derivation))),
                    solved: Some(curve.clone()),
                };
            }
        }
    }
}

fn entity_kind(geometry: &sketches::SketchGeometry) -> &str {
    match geometry.definition() {
        Geometry::Native { native_kind } => native_kind.as_str(),
        Geometry::Interpolated { .. } => "interpolated",
        Geometry::Point { .. } => "point",
        Geometry::Line { .. } => "line",
        Geometry::Circle { .. } => "circle",
        Geometry::Arc { .. } => "arc",
        Geometry::Ellipse { .. } => "ellipse",
        Geometry::Nurbs { .. } => "nurbs",
    }
}

fn placement(
    placement: sketches::SketchPlacement,
    holder: Holder<'_>,
) -> Construction<kinds::Frame> {
    let resolved = frame(placement);
    let (support, anchor) = match holder {
        Holder::Ordered(support) => (support, Anchor::Input),
        Holder::Unordered | Holder::Block => (None, Anchor::Current),
    };
    let on_support = support
        .filter(|(_, entity)| {
            resolved
                .as_ref()
                .is_some_and(|frame| in_principal_plane(frame, *entity))
        })
        .and_then(|(datum, _)| {
            selection(vec![Picked::new(PickTarget::Datum {
                feature: datum.clone(),
                part: None,
            })])
            .ok()
        });
    let input = match on_support {
        Some(selection) => ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        },
        None => ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(Selection::new(anchor, Picks::Unread))),
            value: None,
            reversed: None,
        },
    };
    Construction {
        inputs: vec![input],
        resolved,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: std::collections::BTreeMap::new(),
    }
}

fn in_principal_plane(frame: &FrameValue, entity: PrincipalEntity) -> bool {
    let origin = frame.origin.get();
    let scale = [origin.x, origin.y, origin.z]
        .iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    entity
        .plane_distance(origin, frame.z_axis, SUPPORT_NORMAL_SINE)
        .is_some_and(|(sense, distance)| {
            sense == Sense::Forward && distance.abs() <= EPS_SKETCH_INCIDENCE * scale
        })
}

pub(super) fn selection(picks: Vec<Picked>) -> Result<OrderedSelection, &'static str> {
    Ok(Selection::new(
        Anchor::Input,
        Picks::Named(Members::new(picks)?),
    ))
}

fn endpoint_points(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[&sketches::SketchEntity],
) -> Result<Vec<sketches::SketchEntity>, ResourceLimit> {
    let mut carried = entities
        .iter()
        .filter(|entity| matches!(entity.geometry.definition(), Geometry::Point { .. }))
        .filter_map(|entity| Some((entity.projection_instance(), entity.native_ref.as_deref()?)))
        .collect::<HashSet<_>>();
    let mut ids = entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<HashSet<_>>();
    let mut points = Vec::<sketches::SketchEntity>::new();
    for curve in entities {
        let [first, second] = curve.endpoint_refs.as_slice() else {
            continue;
        };
        let evaluated = if let Some([start, end]) = ends(&curve.geometry) {
            [start, end]
        } else if let Some(planar) = curve.geometry.planar_curve() {
            let Some([start, end]) = planar.evaluated_ends(ctx)? else {
                continue;
            };
            [[start.u, start.v], [end.u, end.v]]
        } else {
            continue;
        };
        let [start, end] = evaluated;
        for (native, [u, v], side) in [(first, start, "start"), (second, end, "end")] {
            if carried.contains(&(curve.projection_instance(), native.as_str())) {
                continue;
            }
            let Ok(id) = SketchEntityId::mint(format!("{}/{side}-point", curve.id())) else {
                continue;
            };
            if ids.contains(&id) {
                continue;
            }
            let Ok(geometry) = sketches::SketchGeometry::try_from(Geometry::Point {
                position: cadmpeg_ir::math::Point2::new(u, v),
            }) else {
                continue;
            };
            carried.insert((curve.projection_instance(), native.as_str()));
            ids.insert(id.clone());
            points.push(
                sketches::SketchEntity::new(id, curve.sketch.clone(), geometry)
                    .with_projection_instance(curve.projection_instance().map(str::to_owned))
                    .with_native_ref(Some(native.clone())),
            );
        }
    }
    Ok(points)
}

fn reading<'a>(
    index: usize,
    entities: &[&sketches::SketchEntity],
    earlier: &[Option<Reading>],
    record: &sketches::Sketch,
    geometry: &'a cadmpeg_ir::brep::Topology,
    topology: &std::cell::OnceCell<cadmpeg_ir::index::records::TopologyRecords<'a>>,
) -> Result<Option<Reading>, ResourceLimit> {
    let Some(circle) = dimension_circle(match entities.get(index) {
        Some(entity) => entity,
        None => return Ok(None),
    }) else {
        return Ok(None);
    };
    let (center, radius) = circle;
    let stored = entities
        .iter()
        .filter(|candidate| !built(candidate))
        .filter_map(|candidate| Some((*candidate, candidate.geometry.circular()?)))
        .collect::<Vec<_>>();
    let repeated = stored
        .iter()
        .filter(|(_, at)| same_carrier(*at, circle))
        .copied()
        .collect::<Vec<_>>();
    if let Some(candidate) = one_carrier(&repeated) {
        return Ok(Some(Reading::Repeats(candidate)));
    }
    let repeats_built = entities[..index]
        .iter()
        .zip(earlier)
        .find(|(candidate, reading)| {
            !matches!(reading, Some(Reading::Repeats(_) | Reading::OnCurve(_)))
                && dimension_circle(candidate).is_some_and(|at| same_carrier(at, circle))
        });
    if let Some((circle, _)) = repeats_built {
        return Ok(Some(Reading::RepeatsBuilt(circle.id().clone())));
    }
    let placement = record.resolved_placement();
    if let Some(frame) = placement {
        let (_, normal, _) = frame;
        let at = model_point(frame, [center.u, center.v]);
        let normal = [normal.x, normal.y, normal.z];
        for surface in &geometry.surfaces {
            if !on_cylinder(surface, normal, at, radius) {
                continue;
            }
            let topology =
                topology.get_or_init(|| cadmpeg_ir::index::records::TopologyRecords::new(geometry));
            let mut has_face = false;
            let mut meets = false;
            for face in geometry.faces.iter().filter(|f| f.surface == surface.id) {
                has_face = true;
                if face_meets_plane(geometry, topology, &face.id, normal, at)? {
                    meets = true;
                    break;
                }
            }
            if !has_face || meets {
                return Ok(None);
            }
        }
    }
    let of_radius = stored
        .iter()
        .filter(|(_, (_, size))| (size - radius).abs() <= LINEAR_RESOLUTION_MM)
        .copied()
        .collect::<Vec<_>>();
    let through = of_radius
        .iter()
        .filter(|(candidate, _)| passes_through(&candidate.geometry, center))
        .copied()
        .collect::<Vec<_>>();
    if let Some(candidate) = one_carrier(&through) {
        return Ok(Some(Reading::OnCurve(candidate)));
    }
    Ok(Some(if placement.is_none() {
        Reading::Unplaced
    } else if of_radius.is_empty() {
        Reading::NoCurveOfRadius
    } else {
        Reading::Unwitnessed
    }))
}

fn one_carrier(candidates: &[(&sketches::SketchEntity, (Point2, f64))]) -> Option<Candidate> {
    let (first, at) = candidates.first()?;
    candidates
        .iter()
        .all(|(_, other)| same_carrier(*other, *at))
        .then(|| Candidate {
            curve: first.id().clone(),
            among: candidates.len(),
        })
}

fn same_carrier(a: (Point2, f64), b: (Point2, f64)) -> bool {
    same_circle(a, b, LINEAR_RESOLUTION_MM)
}

fn passes_through(geometry: &sketches::SketchGeometry, point: Point2) -> bool {
    geometry.circular().is_some() && geometry.passes_through(point, LINEAR_RESOLUTION_MM)
}

fn settle(
    entities: &[&sketches::SketchEntity],
    readings: Vec<Option<Reading>>,
    constraints: &mut [SketchConstraint<Planar>],
) -> Vec<(bool, DimensionCircle)> {
    let mut circles = Vec::new();
    let mut index = RelationNames::default();
    for (entity, reading) in entities.iter().zip(readings) {
        let Some(reading) = reading else {
            continue;
        };
        let id = entity.id();
        let naming = index.naming(constraints, id);
        let listed = |at: &[usize]| {
            at.iter()
                .map(|at| constraints[*at].id.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        let outcome = match &reading {
            _ if naming.is_empty() => Outcome::Unnamed,
            Reading::Repeats(Candidate { curve, .. })
            | Reading::OnCurve(Candidate { curve, .. }) => {
                let kept = naming
                    .iter()
                    .copied()
                    .filter(|at| !moves(&reading, &constraints[*at].relation, id))
                    .collect::<Vec<_>>();
                if kept.is_empty() {
                    let redirected = listed(&naming);
                    for at in &naming {
                        redirect(&mut constraints[*at].relation, id, curve);
                        index.refresh(*at, &constraints[*at].relation);
                    }
                    Outcome::Redirected(redirected)
                } else {
                    Outcome::Kept(listed(&kept))
                }
            }
            _ => Outcome::Construction,
        };
        circles.push((
            entity.construction,
            DimensionCircle {
                entity: id.clone(),
                reading,
                outcome,
            },
        ));
    }
    circles
}

#[derive(Default)]
struct RelationNames {
    strings: Vec<HashSet<String>>,
    positions: HashMap<String, BTreeSet<usize>>,
    unknown: BTreeSet<usize>,
}

impl RelationNames {
    fn naming(
        &mut self,
        constraints: &[SketchConstraint<Planar>],
        id: &SketchEntityId,
    ) -> Vec<usize> {
        if self.strings.is_empty() {
            self.strings.resize_with(constraints.len(), HashSet::new);
            for (at, constraint) in constraints.iter().enumerate() {
                self.refresh(at, &constraint.relation);
            }
        }
        match self.positions.get(id.as_str()) {
            Some(found) => found.union(&self.unknown).copied().collect(),
            None => self.unknown.iter().copied().collect(),
        }
    }

    fn names(&self, at: usize, id: &SketchEntityId) -> bool {
        self.unknown.contains(&at) || self.strings[at].contains(id.as_str())
    }

    fn refresh(&mut self, at: usize, relation: &SketchRelation<Planar>) {
        for old in self.strings[at].drain() {
            if let Some(found) = self.positions.get_mut(&old) {
                found.remove(&at);
            }
        }
        let strings = &mut self.strings[at];
        relations::for_each_entity(relation, |id| {
            strings.insert(id.as_str().to_owned());
        });
        self.unknown.remove(&at);
        for text in &self.strings[at] {
            self.positions.entry(text.clone()).or_default().insert(at);
        }
    }
}

fn moves(reading: &Reading, relation: &SketchRelation<Planar>, entity: &SketchEntityId) -> bool {
    match relation {
        SketchRelation::Radial { of, .. } => of == entity,
        SketchRelation::Equal { members } => match reading {
            Reading::Repeats(Candidate { curve, .. })
            | Reading::OnCurve(Candidate { curve, .. }) => {
                !members.contains(&Operand::Entity(curve.clone()))
            }
            _ => false,
        },
        SketchRelation::Native {
            operands, values, ..
        } => {
            matches!(reading, Reading::Repeats(_))
                && !values.is_empty()
                && operands.contains(&Operand::Entity(entity.clone()))
        }
        _ => false,
    }
}

fn redirect(relation: &mut SketchRelation<Planar>, from: &SketchEntityId, to: &SketchEntityId) {
    relations::for_each_entity_mut(relation, |id| {
        if id == from {
            *id = to.clone();
        }
    });
    if let SketchRelation::Native { operands, .. } | SketchRelation::Equal { members: operands } =
        relation
    {
        let mut deduped = Vec::with_capacity(operands.len());
        for operand in operands.drain(..) {
            if !deduped.contains(&operand) {
                deduped.push(operand);
            }
        }
        *operands = deduped;
    }
}

fn face_meets_plane(
    geometry: &cadmpeg_ir::brep::Topology,
    topology: &cadmpeg_ir::index::records::TopologyRecords<'_>,
    face: &cadmpeg_ir::ids::FaceId,
    normal: [f64; 3],
    at: [f64; 3],
) -> Result<bool, ResourceLimit> {
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    let mut visited = false;
    let mut incomplete = false;
    let mut visit_point = |point: cadmpeg_ir::math::Point3| {
        let z = (point.x - at[0]) * normal[0]
            + (point.y - at[1]) * normal[1]
            + (point.z - at[2]) * normal[2];
        min_z = min_z.min(z);
        max_z = max_z.max(z);
        visited = true;
    };
    for loop_rec in geometry.loops.iter().filter(|l| &l.face == face) {
        match &loop_rec.boundary {
            cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } => {
                match topology
                    .vertices(vertex.as_str())
                    .and_then(|v| topology.points(v.point.as_str()))
                {
                    Some(point) => visit_point(point.position().get()),
                    None => incomplete = true,
                }
            }
            cadmpeg_ir::topology::LoopBoundary::Ring(ring) => {
                for coedge in ring.coedges() {
                    let Some(edge) = topology.coedges(coedge.as_str()).map(|c| &c.edge) else {
                        incomplete = true;
                        continue;
                    };
                    match super::states::between::edge_samples(topology, edge)? {
                        Some(points) if !points.is_empty() => {
                            points.into_iter().for_each(&mut visit_point);
                        }
                        _ => incomplete = true,
                    }
                }
            }
        }
    }
    let meets = visited && min_z <= LINEAR_RESOLUTION_MM && max_z >= -LINEAR_RESOLUTION_MM;
    Ok(!visited || meets || incomplete)
}

pub(super) fn model_point((origin, normal, u_axis): Frame, at: [f64; 2]) -> [f64; 3] {
    let v_axis = [
        normal.y * u_axis.z - normal.z * u_axis.y,
        normal.z * u_axis.x - normal.x * u_axis.z,
        normal.x * u_axis.y - normal.y * u_axis.x,
    ];
    [
        origin.x + at[0] * u_axis.x + at[1] * v_axis[0],
        origin.y + at[0] * u_axis.y + at[1] * v_axis[1],
        origin.z + at[0] * u_axis.z + at[1] * v_axis[2],
    ]
}

fn on_cylinder(
    surface: &cadmpeg_ir::geometry::Surface,
    normal: [f64; 3],
    at: [f64; 3],
    radius: f64,
) -> bool {
    cylinder_through(surface, normal, at)
        .is_some_and(|size| (size - radius).abs() <= LINEAR_RESOLUTION_MM)
}

pub(super) fn off_plane(surface: &cadmpeg_ir::geometry::Surface, (_, normal, _): Frame) -> bool {
    match surface.geometry.solved() {
        Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane)) => {
            let axis = plane.frame().axis().as_raw();
            let alignment = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
            (alignment.abs() - 1.0).abs() > EPS_AXIS_ALONG_NORMAL
        }
        Some(_) => true,
        None => false,
    }
}

pub(super) fn cylinder_through(
    surface: &cadmpeg_ir::geometry::Surface,
    normal: [f64; 3],
    at: [f64; 3],
) -> Option<f64> {
    let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(cylinder)) =
        surface.geometry.solved()
    else {
        return None;
    };
    let axis = cylinder.frame().axis().as_raw();
    let alignment = axis.x * normal[0] + axis.y * normal[1] + axis.z * normal[2];
    if (alignment.abs() - 1.0).abs() > EPS_AXIS_ALONG_NORMAL {
        return None;
    }
    let origin = cylinder.origin().get();
    let offset = [at[0] - origin.x, at[1] - origin.y, at[2] - origin.z];
    let along = offset[0] * axis.x + offset[1] * axis.y + offset[2] * axis.z;
    let off_axis = [
        offset[0] - along * axis.x,
        offset[1] - along * axis.y,
        offset[2] - along * axis.z,
    ];
    (off_axis[0].hypot(off_axis[1]).hypot(off_axis[2]) <= LINEAR_RESOLUTION_MM)
        .then(|| cylinder.radius().get())
}

fn built(entity: &sketches::SketchEntity) -> bool {
    entity
        .geometry_ref
        .as_deref()
        .is_some_and(|carrier| carrier.starts_with(RELATION_INSTANCE_ID_PREFIX))
}

fn dimension_circle(entity: &sketches::SketchEntity) -> Option<(Point2, f64)> {
    let circle = matches!(entity.geometry.definition(), Geometry::Circle { .. }) && built(entity);
    circle.then(|| entity.geometry.circular())?
}

fn needed_state_zero<'a>(
    sketch: &SketchId,
    entities: &[&'a sketches::SketchEntity],
    forms: &'a [Option<PlanarCurve>],
    readings: &[Option<Reading>],
    outside_profile: &HashSet<SketchEntityId>,
) -> HashSet<&'a SketchEntityId> {
    let mut live = HashMap::new();
    let mut state_zero = HashMap::new();
    for ((entity, form), reading) in entities.iter().zip(forms).zip(readings) {
        let Some(form) = form
            .as_ref()
            .filter(|form| !matches!(form, PlanarCurve::Point(_)))
        else {
            continue;
        };
        if entity.construction || (!entity.construction_read() && reading.is_some()) {
            continue;
        }
        if outside_profile.contains(entity.id()) {
            state_zero.insert(entity.id(), form);
        } else {
            live.insert(entity.id(), form);
        }
    }
    profile_check::needed(sketch, &live, &state_zero)
}

#[cfg(test)]
mod tests {
    use super::{endpoint_points, Records};
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn a_frame_whose_normal_opposes_a_principal_plane_is_not_on_that_plane() {
        use cadmpeg_ir::design::selection::PrincipalEntity;
        use cadmpeg_ir::math::{Point3, Vector3};

        let frame = |normal: Vector3, u_axis: Vector3| {
            super::curves::frame(
                crate::design_read::sketches::SketchPlacement::try_resolved(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    u_axis,
                )
                .unwrap(),
            )
            .unwrap()
        };
        let front = frame(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
        let reversed = frame(Vector3::new(0.0, 0.0, -1.0), Vector3::new(-1.0, 0.0, 0.0));
        assert!(super::in_principal_plane(&front, PrincipalEntity::XyPlane));
        assert!(!super::in_principal_plane(
            &reversed,
            PrincipalEntity::XyPlane
        ));
    }

    #[test]
    fn block_entities_keep_translation_rotation_scale_and_native_refusals() {
        use crate::design_read::nodes::{Node, Role};
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ops::sketch::{
            BlockInstance, EntityDefinition, EntityForm, PlanarCurve, SketchPlane,
        };
        use cadmpeg_ir::transform::Transform;

        let (mut ir, read) = crate::design_v11::tests::state_zero::read_fixture(10.0);
        crate::design_v11::tests::state_zero::project_extrude(
            &mut ir,
            &read,
            &std::collections::HashSet::new(),
        );
        let host = ir.design.sketches[0].id.clone();
        let definition = mint::<SketchId>("sldprt:model:sketch#definition");
        let owner = Node {
            id: mint::<cadmpeg_ir::design::ids::FeatureId>("sldprt:model:feature#definition"),
            name: None,
            suppressed: false,
            native_ref: String::new(),
            role: Role::Block(Some(definition.clone())),
            references: Vec::new(),
            repeats: None,
        };
        let block = owner.id.clone();
        let mut stated = crate::design_read::DesignRead::default();
        stated.nodes.push(owner.clone());
        stated.sketches.push(crate::design_read::sketches::Sketch {
            id: host.clone(),
            name: None,
            configuration: None,
            placement: crate::design_read::sketches::SketchPlacement::try_resolved(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        });
        let mut read_entities = Vec::<SketchEntity>::new();
        let mut out = super::Sketches::default();
        let mut record = ir.design.sketches[0].clone();
        record.id = host.clone();
        out.records.push(record.clone());
        record.id = definition.clone();
        record.plane = SketchPlane::Block;
        out.records.push(record);
        let corners = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)];
        for index in 0..4 {
            let (u, v) = corners[index];
            let (x, y) = corners[(index + 1) % 4];
            let source = SketchEntity::new(
                SketchEntityId::mint(format!("sldprt:model:sketch-entity#edge{index}")).unwrap(),
                definition.clone(),
                SketchGeometryDefinition::Line {
                    start: Point2::new(u, v),
                    end: Point2::new(x, y),
                }
                .try_into()
                .unwrap(),
            );
            let entity = cadmpeg_ir::design::ops::sketch::SketchEntity::new(
                source.id().clone(),
                definition.clone(),
                EntityDefinition::Free(source.geometry.planar_curve().unwrap()),
            );
            out.entities.push(entity);
            read_entities.push(source);
        }
        for (key, rows) in [
            (
                "a",
                [
                    [1.0, 0.0, 0.0, 10.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
            ),
            (
                "b",
                [
                    [0.0, -2.0, 0.0, 0.0],
                    [2.0, 0.0, 0.0, 20.0],
                    [0.0, 0.0, 2.0, 0.0],
                ],
            ),
            (
                "mirror",
                [
                    [-1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
            ),
            (
                "missing",
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
            ),
        ] {
            let mut feature = owner.clone();
            feature.id =
                cadmpeg_ir::design::ids::FeatureId::mint(format!("sldprt:model:feature#{key}"))
                    .unwrap();
            feature.role = Role::Instance {
                block: (key != "missing").then(|| (25, block.clone())),
                placement: Transform::affine(rows),
                host: None,
                origin: None,
            };
            for index in 0..4 {
                let source = &read_entities[index];
                let SketchGeometryDefinition::Line { start, end } = source.geometry.definition()
                else {
                    panic!()
                };
                let placed = |p: cadmpeg_ir::scalar::FinitePoint2| {
                    let p = p.get();
                    Point2::new(
                        rows[0][0] * p.u + rows[0][1] * p.v + rows[0][3],
                        rows[1][0] * p.u + rows[1][1] * p.v + rows[1][3],
                    )
                };
                let entity = SketchEntity::new(
                    SketchEntityId::mint(format!(
                        "sldprt:model:sketch-entity#{}:instance:{key}:entity:edge{index}",
                        host.as_str().split_once('#').unwrap().1
                    ))
                    .unwrap(),
                    host.clone(),
                    SketchGeometryDefinition::Line {
                        start: placed(*start),
                        end: placed(*end),
                    }
                    .try_into()
                    .unwrap(),
                )
                .with_projection_instance(Some(feature.id.as_str().to_owned()))
                .with_projection_source(source.id().clone());
                let mut stated = out.entities[index].clone();
                stated.id = entity.id().clone();
                stated.sketch = host.clone();
                stated.definition = EntityDefinition::Free(entity.geometry.planar_curve().unwrap());
                out.entities.push(stated);
                read_entities.push(entity);
            }
            stated.nodes.push(feature);
        }
        stated.sketch_entities = read_entities;
        super::block_instances(&Records::of(&stated), &mut out);
        assert_eq!(out.block_instances.len(), 3);
        let mirror = out
            .block_instances
            .iter()
            .find(|(id, _)| id.as_str().ends_with("#mirror"))
            .map(|(_, id)| out.entities.iter().find(|entity| entity.id == *id).unwrap())
            .unwrap();
        assert!(
            matches!(&mirror.definition, EntityDefinition::Defined { form, .. }
                if matches!(&**form, EntityForm::BlockInstance(BlockInstance { angle: None, scale: None, .. }))),
            "a mirrored instance states no rotation and scale"
        );
        for (key, orientation) in [("a", 1.0), ("b", 1.0), ("mirror", -1.0)] {
            let id = out
                .block_instances
                .iter()
                .find(|(id, _)| id.as_str().ends_with(&format!("#{key}")))
                .unwrap()
                .1;
            let form = |entity: &cadmpeg_ir::design::ops::sketch::SketchEntity<_>| match &entity
                .definition
            {
                EntityDefinition::Defined { form, .. } => Some(EntityForm::clone(form)),
                EntityDefinition::Free(_) => None,
            };
            let line = |entity: &SketchEntityId| {
                let entity = out.entities.iter().find(|at| at.id == *entity).unwrap();
                let (EntityDefinition::Free(curve)
                | EntityDefinition::Defined {
                    solved: Some(curve),
                    ..
                }) = &entity.definition
                else {
                    panic!("a curve")
                };
                let PlanarCurve::Line { start, end } = curve else {
                    panic!("a line")
                };
                [start.get(), end.get()]
            };
            let placement = out
                .entities
                .iter()
                .find(|entity| entity.id == *id)
                .and_then(|entity| match form(entity)? {
                    EntityForm::BlockInstance(block) => block.placement,
                    _ => None,
                })
                .expect("a placement");
            assert_eq!(placement.orientation(), Some(orientation), "{key}");
            let mut copies = 0;
            for entity in &out.entities {
                let Some(EntityForm::Instanced { instance, of }) = form(entity) else {
                    continue;
                };
                if instance == *id {
                    copies += 1;
                    assert_eq!(
                        line(&of).map(|point| placement.apply_point(point)),
                        line(&entity.id),
                        "{key}"
                    );
                }
            }
            assert_eq!(copies, 4, "{key}");
        }
        for (key, start, end) in [
            ("a", Point2::new(10.0, 0.0), Point2::new(14.0, 0.0)),
            ("b", Point2::new(0.0, 20.0), Point2::new(0.0, 28.0)),
        ] {
            let edge = out
                .entities
                .iter()
                .find(|entity| {
                    entity
                        .id
                        .as_str()
                        .ends_with(&format!(":instance:{key}:entity:edge0"))
                })
                .unwrap();
            let EntityDefinition::Defined {
                solved:
                    Some(PlanarCurve::Line {
                        start: actual_start,
                        end: actual_end,
                    }),
                ..
            } = &edge.definition
            else {
                panic!()
            };
            assert_eq!(actual_start.get(), start);
            assert_eq!(actual_end.get(), end);
        }

        for (key, expected_angle, expected_scale, insertion) in [
            ("a", 0.0, 1.0, Point2::new(10.0, 0.0)),
            (
                "b",
                std::f64::consts::FRAC_PI_2,
                2.0,
                Point2::new(0.0, 20.0),
            ),
        ] {
            let id = out
                .block_instances
                .iter()
                .find(|(id, _)| id.as_str().ends_with(&format!("#{key}")))
                .unwrap()
                .1;
            let entity = out.entities.iter().find(|entity| entity.id == *id).unwrap();
            let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
                panic!()
            };
            let EntityForm::BlockInstance(block) = &**form else {
                panic!()
            };
            assert_eq!(
                block.angle,
                Some(Dimension::Literal(
                    cadmpeg_ir::scalar::Angle::new(expected_angle).unwrap()
                ))
            );
            assert_eq!(
                block.scale,
                Some(Dimension::Literal(
                    cadmpeg_ir::scalar::FiniteReal::new(expected_scale).unwrap()
                ))
            );
            let point = out
                .entities
                .iter()
                .find(|entity| entity.roles.iter().any(|role| role.of == *id))
                .unwrap();
            assert_eq!(
                point.definition,
                EntityDefinition::Free(PlanarCurve::Point(
                    cadmpeg_ir::scalar::FinitePoint2::new(insertion).unwrap()
                ))
            );
            assert_eq!(out.entities.iter().filter(|entity| matches!(&entity.definition,
                EntityDefinition::Defined { form, solved: Some(_) } if matches!(&**form, EntityForm::Instanced { instance, .. } if instance == id))).count(), 4);
        }
    }
    #[test]
    fn coincident_block_instances_keep_separate_endpoint_points() {
        let sketch = mint::<SketchId>("synthetic:test:sketch#one");
        let line = |instance: &str| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:entity#{instance}")).unwrap(),
                sketch.clone(),
                SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                }
                .try_into()
                .unwrap(),
            )
            .with_projection_instance(Some(instance.to_owned()))
            .with_endpoint_refs(vec!["start".to_owned(), "end".to_owned()])
        };
        let first = line("first");
        let second = line("second");
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let points = endpoint_points(&ctx, &[&first, &second]).unwrap();
        assert_eq!(points.len(), 4);
        for instance in ["first", "second"] {
            assert_eq!(
                points
                    .iter()
                    .filter(|point| point.projection_instance() == Some(instance))
                    .count(),
                2
            );
        }
    }

    #[test]
    fn non_clamped_spline_gets_endpoint_points() {
        let sketch = mint::<SketchId>("synthetic:test:sketch#nonclamped");
        let nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 2.0),
                Point2::new(4.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let spline = SketchEntity::new(
            SketchEntityId::mint("synthetic:test:entity#spline".to_owned()).unwrap(),
            sketch,
            crate::design_read::sketches::SketchGeometry::nurbs(nurbs),
        )
        .with_endpoint_refs(vec!["start".to_owned(), "end".to_owned()]);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let points = endpoint_points(&ctx, &[&spline]).unwrap();
        assert_eq!(points.len(), 2);
    }

    #[test]
    fn dimension_circle_is_not_witnessed_by_cylinder_away_from_sketch_plane() {
        use cadmpeg_ir::geometry::analytic::CylinderSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::SurfaceId;
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::Length;

        let sketch_id = mint::<SketchId>("synthetic:test:sketch#cyl");
        let mut sketch = crate::design_read::sketches::Sketch {
            id: sketch_id.clone(),
            name: None,
            configuration: None,
            native_ref: None,
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            placement: crate::design_read::sketches::SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        };
        let _ = &mut sketch;
        let circle = SketchEntity::new(
            SketchEntityId::mint("synthetic:test:entity#dimc".to_owned()).unwrap(),
            sketch_id,
            crate::design_read::sketches::SketchGeometry::try_from(
                SketchGeometryDefinition::Circle {
                    center: Point2::new(0.0, 0.0),
                    radius: Length::new(5.0).unwrap(),
                },
            )
            .unwrap(),
        )
        .with_geometry_ref(Some(format!("{}1", super::RELATION_INSTANCE_ID_PREFIX)));
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 50.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .unwrap();
        let surface_id = mint::<SurfaceId>("synthetic:test:surface#far");
        let surface = Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
        );
        let mut topology = cadmpeg_ir::brep::Topology::default();
        topology.surfaces.push(surface);
        let shell_id = mint::<cadmpeg_ir::ids::ShellId>("synthetic:test:shell#1");
        let face_id = mint::<cadmpeg_ir::ids::FaceId>("synthetic:test:face#far");
        let loop_id = mint::<cadmpeg_ir::ids::LoopId>("synthetic:test:loop#far");
        let v_id = mint::<cadmpeg_ir::ids::VertexId>("synthetic:test:vertex#far");
        let p_id = mint::<cadmpeg_ir::ids::PointId>("synthetic:test:point#far");
        topology.points.push(cadmpeg_ir::topology::Point::new(
            p_id.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(5.0, 0.0, 50.0)).unwrap(),
            None,
        ));
        topology
            .vertices
            .push(cadmpeg_ir::topology::Vertex::new(v_id.clone(), p_id));
        topology.faces.push(cadmpeg_ir::topology::Face::new(
            face_id.clone(),
            shell_id,
            surface_id,
            cadmpeg_ir::topology::Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::Unspecified {
                loops: vec![loop_id.clone()],
            },
        ));
        topology.loops.push(cadmpeg_ir::topology::Loop {
            id: loop_id,
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Vertex {
                vertex: v_id,
                pcurves: Vec::new(),
            },
        });
        let result = super::reading(
            0,
            &[&circle],
            &[None],
            &sketch,
            &topology,
            &std::cell::OnceCell::new(),
        )
        .unwrap();
        assert!(
            matches!(result, Some(super::Reading::NoCurveOfRadius)),
            "expected NoCurveOfRadius, got {result:?}"
        );
        // When a cylinder face has no resolved point, the check treats it as unknown (witness kept).
        topology.points.clear();
        let unknown = super::reading(
            0,
            &[&circle],
            &[None],
            &sketch,
            &topology,
            &std::cell::OnceCell::new(),
        )
        .unwrap();
        assert!(
            unknown.is_none(),
            "expected unknown witness, got {unknown:?}"
        );
    }
}

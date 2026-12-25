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
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition as DesignDefinition, FeatureOperation, OperationFamily,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    BlockInstance, DefiningRole, EntityDefinition, EntityForm, EntityRole, Operand, Planar,
    PlanarCurve, RadialMeasure, Sketch, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, DimensionDisplay};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::units::FinitePoint2;

use super::parameters::Entries;
use super::profile_check;

mod curves;
mod helpers;
mod points;
pub(super) mod records;
mod relations;
pub(super) mod spatial;
mod text;

use curves::{ends, frame, planar_curve};
pub(super) use helpers::{
    leave_out, name_hole_positions, selector_zero_position_note, BuiltLine, Helpers, LeftOut,
    Repeated,
};
use points::Points;
use records::{first, only, Records};
use relations::{native_name, native_options, Minted, Relations};

use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::sketches::{self, SketchGeometryDefinition as Geometry};
use crate::design_read::spatial_sketches;
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::BLOCK_PROFILE_SKETCH_KEY;
use crate::resolved_features::transforms::Frame;
use crate::resolved_features::RELATION_INSTANCE_ID_PREFIX;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// Distance within which a stored point lies on a plane,
/// in millimetres per millimetre of the larger coordinate.
const EPS_SKETCH_INCIDENCE: f64 = 1.0e-9;

/// Relative tolerance for a stored block insertion point on its host plane.
const EPS_BLOCK_INSERTION_PLANE: f64 = 1.0e-8;
/// Tolerance for a proven block basis aligned with its host plane.
const EPS_BLOCK_ROTATION_FRAME: f64 = 1.0e-9;

/// How far from one the cosine between a cylinder's axis and a sketch normal
/// may be for the axis to lie along the normal.
const EPS_AXIS_ALONG_NORMAL: f64 = 1.0e-8;

/// The sketch records of the part, and what their dimensions state of the
/// parameters they bind.
#[derive(Default)]
pub(super) struct Sketches {
    pub(super) records: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    /// The block instances projected as sketch entities, by feature.
    pub(super) block_instances: HashMap<FeatureId, SketchEntityId>,
    /// The `Driven` parameters minted for reference dimensions.
    pub(super) driven: Vec<DesignParameter>,
    /// The tree parameters a reference dimension binds.
    pub(super) references: HashSet<ParameterId>,
    /// The quantity of each parameter a dimension binds.
    pub(super) bound: HashMap<ParameterId, Quantity>,
    /// The parameters a radius or diameter dimension binds, by what it
    /// measures.
    pub(super) measured: HashMap<ParameterId, DimensionDisplay>,
    /// The sketch features left `Unresolved`, with the reason.
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    /// The entities stated construction because their curve record has
    /// state `0`, whose construction the decoder does not mark.
    pub(super) outside_profile: Vec<SketchEntityId>,
    /// The circles built from a dimension record that the design leaves
    /// out, or states construction although the decoder does not mark them.
    pub(super) dimension_circles: Vec<DimensionCircle>,
    /// The features, members of no timeline, that own the sketches no
    /// timeline feature restates.
    pub(super) outside: Vec<Feature>,
    /// The entities with no planar curve, stated by their native kind.
    pub(super) native_entities: Vec<SketchEntityId>,
    /// The texts, each of which drops the glyph outlines it stores.
    pub(super) texts: Vec<SketchEntityId>,
    /// The texts with no anchor, stated by their native kind.
    pub(super) unplaced_texts: Vec<SketchEntityId>,
    /// The texts that state no font or no cap height, with the cause.
    pub(super) unstyled_texts: Vec<(SketchEntityId, &'static str)>,
    /// The dimensions that bind no parameter of the design.
    pub(super) unbound: Vec<SketchConstraintId>,
    /// The relations on a curve's start, end, or center that state the curve
    /// itself, where no position of that point is stored.
    pub(super) unplaced: Vec<SketchConstraintId>,
    /// The points of curves where two or more point entities lie that the
    /// curve records name alike, each named with its curve and those point
    /// entities.
    pub(super) ambiguous: Vec<String>,
    /// The relations that name one point entity for both operands of a
    /// coincidence, which the point states.
    pub(super) single_point: Vec<SketchConstraintId>,
    /// The relations stated by their native kind.
    pub(super) native_relations: Vec<SketchConstraintId>,
    /// The helpers that the design leaves out where nothing else names them.
    pub(super) helpers: Helpers,
    /// The state `0` curves left out for the state `1` curve they repeat.
    pub(super) repeated: Vec<Repeated>,
    /// The lines built for relations left out for the line record between
    /// the same points; their relations name the line record.
    pub(super) built_lines: Vec<BuiltLine>,
    /// Each curve left out for the stored curve it repeats, with that curve: for
    /// the readers of features that name the left-out curve or count its
    /// record.
    pub(super) merged: Vec<(SketchEntity<Planar>, SketchEntityId)>,
    /// The point records that are no position of a hole
    /// ([`sketches::Helper::no_position`]), each with its helper kind.
    pub(super) helper_points: HashMap<SketchEntityId, sketches::Helper>,
    /// Each point that a record of a sketch states, with its helper kind. A
    /// point the decoder makes for a curve end, a relation or a block
    /// insertion is not in it.
    pub(super) point_records: HashMap<SketchEntityId, Option<sketches::Helper>>,
    /// What the decoder read of each planar sketch besides its records.
    pub(super) stored: HashMap<SketchId, Stored>,
    /// The spatial sketches, each the operation of its owner.
    pub(super) spatial: Vec<spatial::Restated>,
}

impl Sketches {
    /// The loss of the block instance `node`: the instance remains native, or its sketch entity
    /// states no rotation and scale.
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
                        angle: Some(_),
                        scale: Some(_),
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
        } else if placement.is_some_and(|placement| {
            let rows = placement.affine_rows();
            rows[0][0] * rows[1][1] - rows[0][1] * rows[1][0] < 0.0
        }) {
            "the mirrored placement has no block-instance representation"
        } else if stated.is_some() {
            "the placement is not a rotation and scale in the plane of the host sketch"
        } else {
            "the host sketch entity binding is unresolved"
        };
        let state = if stated.is_some() {
            "the sketch states the block instance without its rotation and scale"
        } else {
            "the block instance remains native"
        };
        Some(
            SldprtLossCode::DesignSketchBlockInstanceNative
                .note(format!("{}: {state}: {reason}.", node.id)),
        )
    }
}

/// The frame and the profile loops of a planar sketch, each loop by its curves.
pub(super) struct Stored {
    pub(super) configuration: Option<String>,
    pub(super) frame: Option<Frame>,
    /// Whether the record of the frame marks a normal that points into the
    /// face the sketch lies on.
    pub(super) inward: bool,
    pub(super) loops: Vec<Vec<SketchEntityId>>,
}

/// A circle built from a dimension record that the design does not keep as
/// decoded: what its sketch and the solid say of it, and what the design
/// does with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DimensionCircle {
    entity: SketchEntityId,
    reading: Reading,
    outcome: Outcome,
}

/// What the sketch and the solid say of a built circle.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reading {
    /// It has the center and radius of this stored circle or arc.
    Repeats(Candidate),
    /// Its center lies on this stored circle or arc, which has its radius,
    /// and no cylindrical face of the solid is found on it.
    OnCurve(Candidate),
    /// It has the center and radius of this earlier built circle.
    RepeatsBuilt(SketchEntityId),
    /// No stored curve of its sketch has its radius, and no cylindrical face
    /// of the solid lies on it.
    NoCurveOfRadius,
    /// A stored curve of its radius lies elsewhere in its sketch, and no
    /// cylindrical face of the solid lies on it.
    Unwitnessed,
    /// Its sketch has no resolved frame to compare with the solid.
    Unplaced,
}

/// The stored curve a built circle is read on: the first of `among` stored
/// curves on one carrier, in record order. The file does not say which of
/// several the dimension measured.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    curve: SketchEntityId,
    among: usize,
}

/// What the design does with a built circle.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// Left out; these dimensions, which named it, name the stored curve.
    Redirected(Vec<String>),
    /// Left out; no relation of the sketch names it.
    Unnamed,
    /// Stated construction although it is read on a stored curve: these
    /// relations name it and do not move to that curve.
    Kept(Vec<String>),
    /// Stated construction.
    Construction,
}

impl Outcome {
    fn left_out(&self) -> bool {
        matches!(self, Self::Redirected(_) | Self::Unnamed)
    }
}

impl DimensionCircle {
    /// The circle, the reading and the outcome, for a loss note.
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

    /// Whether the design leaves out a value of its own here: the circle
    /// states a curve that no stored curve of its sketch states, or one that
    /// more than one stored curve states, or its dimension does not name the
    /// curve it was read on.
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

/// What the projection reads besides the sketch records.
pub(super) struct Context<'a> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    pub(super) records: &'a Records<'a>,
    pub(super) entries: &'a Entries<'a>,
    pub(super) scope: &'a ProductDefinitionId,
    /// The datum feature of the built-in plane each sketch feature's profile
    /// names, with that plane's principal entity.
    pub(super) supports: &'a HashMap<FeatureId, (FeatureId, PrincipalEntity)>,
    /// The entities read from a curve record of state `0`.
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    /// The surfaces of the current geometry.
    pub(super) surfaces: &'a [cadmpeg_ir::geometry::Surface],
    /// The linear tolerance of the document.
    pub(super) linear: f64,
}

/// Type each `Unresolved` sketch feature of `features` whose sketch the
/// decoder typed.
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
    let mut enclosed = HashMap::new();
    for feature in features.iter() {
        if let Some(record) = enclosed_profile(feature, context.records) {
            *enclosed.entry(&record.id).or_insert(0usize) += 1;
        }
    }
    for feature in features.iter() {
        let Some(record) = enclosed_profile(feature, context.records) else {
            continue;
        };
        if enclosed.get(&record.id) == Some(&1)
            && !out.records.iter().any(|sketch| sketch.id == record.id)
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

/// The frame in which the placement of a block instance reads. A sketch the
/// decoder assembled from the instances is placed by them. Any other host is
/// the owning profile's sketch, whose coordinates the placement states.
#[derive(Clone, Copy)]
struct BlockHostFrame {
    origin: cadmpeg_ir::math::Point3,
    x_axis: cadmpeg_ir::math::Vector3,
    y_axis: cadmpeg_ir::math::Vector3,
    z_axis: cadmpeg_ir::math::Vector3,
}

impl BlockHostFrame {
    fn local() -> Self {
        Self {
            origin: cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            x_axis: cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            y_axis: cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
            z_axis: cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        }
    }
}

/// State a placed block's definition where the source reader established
/// its owning profile and the two sketches are present in the design.
fn block_instances(records: &Records<'_>, out: &mut Sketches) {
    let present = out
        .records
        .iter()
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let mut projections = HashMap::new();
    for entity in &records.read.sketch_entities {
        if let Some(id) = entity.projection_instance() {
            projections.entry(id).or_insert_with(Vec::new).push(entity);
        }
    }
    'instances: for instance in &records.read.nodes {
        if let Some(shown) = projections.get(instance.id.as_str()) {
            'projected: {
                let stated = records.read;
                let feature = instance;
                let Role::Instance {
                    block: Some((_, block)),
                    placement: Some(placement),
                    ..
                } = &feature.role
                else {
                    break 'projected;
                };
                let Some(definition) = stated
                    .nodes
                    .iter()
                    .find(|node| &node.id == block)
                    .and_then(Node::owned_sketch)
                    .filter(|(_, block)| *block)
                    .map(|(id, _)| id)
                else {
                    break 'projected;
                };
                if !out
                    .records
                    .iter()
                    .any(|record| record.id == *definition && record.plane == SketchPlane::Block)
                {
                    break 'projected;
                }
                let Some(first) = shown.first() else {
                    break 'projected;
                };
                if shown.iter().any(|entity| entity.sketch != first.sketch)
                    || first.sketch == *definition
                {
                    break 'projected;
                }
                let Some(host) = stated
                    .sketches
                    .iter()
                    .find(|record| record.id == first.sketch)
                    .filter(|record| present.contains(&record.id))
                else {
                    break 'projected;
                };
                let frame = if host.id.as_str().contains(BLOCK_PROFILE_SKETCH_KEY) {
                    frame(host.placement).map(|stored| BlockHostFrame {
                        origin: stored.origin.get(),
                        x_axis: *stored.x_axis.as_raw(),
                        y_axis: *stored.y_axis.as_raw(),
                        z_axis: *stored.z_axis.as_raw(),
                    })
                } else {
                    Some(BlockHostFrame::local())
                };
                let Some(frame) = frame else {
                    break 'projected;
                };
                let rows = placement.affine_rows();
                let u = cadmpeg_ir::math::Vector3::new(rows[0][0], rows[1][0], rows[2][0]);
                let v = cadmpeg_ir::math::Vector3::new(rows[0][1], rows[1][1], rows[2][1]);
                let scale = u.norm();
                if !scale.is_finite() || scale <= 0.0 {
                    break 'projected;
                }
                let mut normalized = rows;
                for row in &mut normalized {
                    for value in &mut row[..3] {
                        *value /= scale;
                    }
                }
                if !cadmpeg_ir::transform::Transform::affine(normalized)
                    .is_some_and(|value| value.is_proper_rigid())
                    || u.cross(v).dot(frame.z_axis) <= 0.0
                {
                    break 'projected;
                }
                let origin = cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]);
                let delta = origin.vector_from(frame.origin);
                if u.dot(frame.z_axis).abs() > EPS_SKETCH_INCIDENCE * scale
                    || v.dot(frame.z_axis).abs() > EPS_SKETCH_INCIDENCE * scale
                    || delta.dot(frame.z_axis).abs() > EPS_SKETCH_INCIDENCE * (1.0 + delta.norm())
                {
                    break 'projected;
                }
                let Some(insertion) = cadmpeg_ir::units::FinitePoint2::new(
                    cadmpeg_ir::math::Point2::new(delta.dot(frame.x_axis), delta.dot(frame.y_axis)),
                ) else {
                    break 'projected;
                };
                let Some(angle) =
                    cadmpeg_ir::scalar::Angle::new(u.dot(frame.y_axis).atan2(u.dot(frame.x_axis)))
                else {
                    break 'projected;
                };
                let Some(scale) = cadmpeg_ir::scalar::FiniteReal::new(scale) else {
                    break 'projected;
                };
                let key = |id: &str| id.rsplit_once('#').map_or(id, |(_, key)| key).to_owned();
                let mut bindings = Vec::new();
                let mut sources = HashMap::new();
                for source in stated
                    .sketch_entities
                    .iter()
                    .filter(|source| source.sketch == *definition)
                {
                    let id = format!(
                        "sldprt:model:sketch-entity#{}:instance:{}:entity:{}",
                        key(host.id.as_str()),
                        key(feature.id.as_str()),
                        key(source.id().as_str())
                    );
                    sources
                        .entry(id)
                        .and_modify(|entry| *entry = None)
                        .or_insert(Some(source));
                }
                for entity in shown {
                    let Some(Some(source)) = sources.get(entity.id().as_str()) else {
                        break;
                    };
                    let Some(index) = out
                        .entities
                        .iter()
                        .position(|stated| stated.id == *entity.id())
                    else {
                        break;
                    };
                    let Some(curve) = planar_curve(&entity.geometry) else {
                        break;
                    };
                    bindings.push((index, source.id().clone(), curve));
                }
                if bindings.len() != shown.len() {
                    break 'projected;
                }
                let Ok(id) = SketchEntityId::mint(format!(
                    "sldprt:model:sketch-entity#block:{}",
                    key(feature.id.as_str())
                )) else {
                    break 'projected;
                };
                let Ok(point_id) = SketchEntityId::mint(format!(
                    "sldprt:model:sketch-entity#block-insertion:{}",
                    key(feature.id.as_str())
                )) else {
                    break 'projected;
                };
                if bindings
                    .iter()
                    .any(|(_, source, _)| !out.entities.iter().any(|entity| entity.id == *source))
                {
                    break 'projected;
                }
                let template = out.entities[bindings[0].0].clone();
                let mut instance = template.clone();
                instance.id = id.clone();
                instance.roles.clear();
                instance.native = None;
                instance.native_ref = native_record_id(feature.native_ref.clone());
                instance.definition = EntityDefinition::Defined {
                    form: Box::new(EntityForm::BlockInstance(BlockInstance {
                        block: definition.clone(),
                        angle: Some(Dimension::Literal(angle)),
                        scale: Some(Dimension::Literal(scale)),
                        placement: None,
                    })),
                    solved: None,
                };
                let mut point = template;
                point.id = point_id;
                point.native = None;
                point.native_ref = None;
                point.roles = vec![EntityRole {
                    of: id.clone(),
                    role: DefiningRole::Insertion,
                }];
                point.definition = EntityDefinition::Free(PlanarCurve::Point(insertion));
                for (index, of, curve) in bindings {
                    out.entities[index].definition = EntityDefinition::Defined {
                        form: Box::new(EntityForm::Instanced {
                            instance: id.clone(),
                            of,
                        }),
                        solved: Some(curve),
                    };
                }
                out.entities.extend([point, instance]);
                out.block_instances.insert(feature.id.clone(), id);
                continue 'instances;
            }
        }
        let Role::Instance {
            block: Some((_, block)),
            host: Some(host),
            origin,
            placement,
            ..
        } = &instance.role
        else {
            continue;
        };
        let Some((host_sketch, false)) = records.node(host).and_then(Node::owned_sketch) else {
            continue;
        };
        let Some((block_sketch, true)) = records.node(block).and_then(Node::owned_sketch) else {
            continue;
        };
        if !present.contains(host_sketch) || !present.contains(block_sketch) {
            continue;
        }
        let Some((_, key)) = instance.id.as_str().split_once('#') else {
            continue;
        };
        let Ok(id) = SketchEntityId::mint(format!("sldprt:model:sketch-entity#block:{key}")) else {
            continue;
        };
        let copies = records
            .planar(host_sketch)
            .into_iter()
            .flat_map(|sketch| &sketch.entities)
            .filter(|entity| entity.projection_instance() == Some(instance.id.as_str()))
            .collect::<Vec<_>>();
        let mappings = copies
            .iter()
            .map(|copy| {
                let native = copy.native_ref.as_ref()?;
                let definitions = records
                    .planar(block_sketch)?
                    .entities
                    .iter()
                    .filter(|entity| entity.native_ref.as_ref() == Some(native))
                    .collect::<Vec<_>>();
                let [definition] = definitions.as_slice() else {
                    return None;
                };
                let placed = out.entities.iter().position(|entity| {
                    &entity.id == copy.id()
                        && &entity.sketch == host_sketch
                        && matches!(entity.definition, EntityDefinition::Free(_))
                })?;
                let EntityDefinition::Free(curve) = &out.entities[placed].definition else {
                    return None;
                };
                out.entities
                    .iter()
                    .any(|entity| &entity.id == definition.id() && &entity.sketch == block_sketch)
                    .then(|| (placed, definition.id().clone(), curve.clone()))
            })
            .collect::<Option<Vec<_>>>();
        let Some(mut mappings) = mappings else {
            continue;
        };
        let points = copies
            .iter()
            .filter_map(|copy| {
                ends(&copy.geometry)?;
                let [start, end] = copy.endpoint_refs.as_slice() else {
                    return None;
                };
                Some([(copy, start, "start"), (copy, end, "end")])
            })
            .flatten()
            .filter_map(|(copy, native, side)| {
                let point_id = format!("{}/{side}-point", copy.id());
                out.entities
                    .iter()
                    .position(|entity| {
                        &entity.sketch == host_sketch && entity.id.as_str() == point_id
                    })
                    .map(|index| (index, native))
            })
            .map(|(index, native)| {
                let native = native_record_id(native.clone())?;
                let EntityDefinition::Free(curve @ PlanarCurve::Point(_)) =
                    &out.entities[index].definition
                else {
                    return None;
                };
                if out.entities[index].native_ref.as_ref() != Some(&native) {
                    return None;
                }
                let mut definitions = out.entities.iter().filter(|entity| {
                    &entity.sketch == block_sketch
                        && entity.native_ref.as_ref() == Some(&native)
                        && matches!(
                            &entity.definition,
                            EntityDefinition::Free(PlanarCurve::Point(_))
                                | EntityDefinition::Defined {
                                    solved: Some(PlanarCurve::Point(_)),
                                    ..
                                }
                        )
                });
                let definition = definitions.next()?;
                if definitions.next().is_some() {
                    return None;
                }
                Some((index, definition.id.clone(), curve.clone()))
            })
            .collect::<Option<Vec<_>>>();
        let Some(points) = points else {
            continue;
        };
        mappings.extend(points);
        if mappings
            .iter()
            .map(|(index, _, _)| index)
            .collect::<HashSet<_>>()
            .len()
            != mappings.len()
        {
            continue;
        }
        for (index, of, curve) in mappings {
            let entity = &mut out.entities[index];
            entity.definition = EntityDefinition::Defined {
                form: Box::new(EntityForm::Instanced {
                    instance: id.clone(),
                    of,
                }),
                solved: Some(curve),
            };
        }
        let frame = records
            .planar(host_sketch)
            .and_then(|record| record.record)
            .and_then(sketches::Sketch::resolved_placement);
        let point = origin.and_then(|origin| {
            let (base, normal, u_axis) = frame?;
            let normal = normal.get().unit()?;
            let u_axis = u_axis.get().unit()?;
            let delta = origin.get().vector_from(base.get());
            if delta.dot(normal).abs() > EPS_BLOCK_INSERTION_PLANE * (1.0 + delta.norm()) {
                return None;
            }
            FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                delta.dot(u_axis),
                delta.dot(normal.cross(u_axis)),
            ))
        });
        let orientation = point.and_then(|_| {
            let (_, normal, u_axis) = frame?;
            let normal = normal.get().unit()?;
            let u_axis = u_axis.get().unit()?;
            let transform = (*placement)?;
            let mut normalized = transform.affine_rows();
            let scale = cadmpeg_ir::math::Vector3::new(
                normalized[0][0],
                normalized[1][0],
                normalized[2][0],
            )
            .norm();
            if !scale.is_finite() || scale <= 0.0 {
                return None;
            }
            for row in &mut normalized {
                for value in &mut row[..3] {
                    *value /= scale;
                }
            }
            if !cadmpeg_ir::transform::Transform::affine(normalized)?.is_proper_rigid() {
                return None;
            }
            let x = transform
                .apply_vector(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))?
                .unit()?;
            let y = transform
                .apply_vector(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))?
                .unit()?;
            if x.dot(normal).abs() > EPS_BLOCK_ROTATION_FRAME
                || y.dot(normal).abs() > EPS_BLOCK_ROTATION_FRAME
                || x.cross(y).dot(normal) < 1.0 - EPS_BLOCK_ROTATION_FRAME
            {
                return None;
            }
            let angle = x.dot(normal.cross(u_axis)).atan2(x.dot(u_axis));
            Some((
                cadmpeg_ir::scalar::Angle::new(angle)?,
                cadmpeg_ir::scalar::FiniteReal::new(scale)?,
            ))
        });
        let (angle, scale) = orientation.map_or((None, None), |(angle, scale)| {
            (
                Some(Dimension::Literal(angle)),
                Some(Dimension::Literal(scale)),
            )
        });
        out.entities.push(SketchEntity {
            id: id.clone(),
            sketch: host_sketch.clone(),
            definition: EntityDefinition::Defined {
                form: Box::new(EntityForm::BlockInstance(BlockInstance {
                    block: block_sketch.clone(),
                    angle,
                    scale,
                    placement: None,
                })),
                solved: None,
            },
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: native_record_id(instance.native_ref.clone()),
        });
        out.block_instances.insert(instance.id.clone(), id.clone());
        if let (Some(point), Ok(point_id)) = (
            point,
            SketchEntityId::mint(format!("sldprt:model:sketch-entity#block-insertion:{key}")),
        ) {
            out.entities.push(SketchEntity {
                id: point_id,
                sketch: host_sketch.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(point)),
                roles: vec![EntityRole {
                    of: id,
                    role: DefiningRole::Insertion,
                }],
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: native_record_id(instance.native_ref.clone()),
            });
        }
    }
}

/// The nodes that become members of the root sketch group.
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

/// The owners of the sketches of `context` that no feature of `features`
/// restates, each sketch restated as its owner's operation. The owner is the
/// node that binds the sketch, where no feature of `features` has its id,
/// else a feature minted for the sketch.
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
    for record in &records.read.sketches {
        if restated.contains(&record.id) {
            continue;
        }
        let (source, block) = records
            .planar(&record.id)
            .and_then(|sketch| sketch.owner)
            .map_or((None, false), |(owner, block)| (Some(owner), block));
        let id = source
            .map(|node| node.id.clone())
            .filter(|id| !timeline.contains(id))
            .unwrap_or_else(|| {
                minted_owner(
                    &cadmpeg_ir::identity_namespace!("sldprt", "design", "sketch-owner"),
                    record.id.as_str(),
                )
            });
        let holder = if block {
            Holder::Block
        } else {
            Holder::Unordered
        };
        restate(&id, record, context, holder, out)?;
        owners.push(Feature {
            unstated: None,
            name: source
                .and_then(|node| node.name.clone())
                .or_else(|| record.name.clone()),
            suppressed: source.map(|node| Dimension::Literal(node.suppressed)),
            definition: DesignDefinition {
                operation: FeatureOperation::Sketch(record.id.clone()),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: source.and_then(|node| native_record_id(node.native_ref.clone())),
            id,
        });
    }
    let restated = out
        .spatial
        .iter()
        .map(|restated| restated.sketch.id.clone())
        .collect::<HashSet<_>>();
    for record in &records.read.spatial_sketches {
        if restated.contains(&record.id) {
            continue;
        }
        let source = records.spatial(&record.id).and_then(|sketch| sketch.owner);
        let id = source
            .map(|node| node.id.clone())
            .filter(|id| !timeline.contains(id))
            .unwrap_or_else(|| {
                minted_owner(
                    &cadmpeg_ir::identity_namespace!("sldprt", "design", "spatial-sketch-owner"),
                    record.id.as_str(),
                )
            });
        spatial::restate(&id, record, context, &Anchor::Current, out);
        owners.push(Feature {
            unstated: None,
            name: source
                .and_then(|node| node.name.clone())
                .or_else(|| record.name.clone()),
            suppressed: source.map(|node| Dimension::Literal(node.suppressed)),
            definition: DesignDefinition {
                operation: FeatureOperation::SpatialSketch(record.id.clone()),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: source.and_then(|node| native_record_id(node.native_ref.clone())),
            id,
        });
    }
    Ok(owners)
}

/// The id of the feature minted in `namespace` to own the sketch `sketch`.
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
            // A sketch feature whose points lie in model space is read as a
            // spatial sketch.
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

/// Restate `record` as the sketch of the feature `owner`, which `holder`
/// places.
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
    let mut sketch_entities = Vec::with_capacity(entities.len());
    let mut outside_profile = Vec::new();
    let forms = entities
        .iter()
        .map(|entity| planar_curve(&entity.geometry))
        .collect::<Vec<_>>();
    let mut readings = Vec::with_capacity(entities.len());
    for index in 0..entities.len() {
        let reading = reading(index, entities, &readings, record, context.surfaces);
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
    let endpoint_points = endpoint_points(&stored);
    let stored = stored
        .into_iter()
        .chain(&endpoint_points)
        .collect::<Vec<_>>();
    let kinds = relations
        .iter()
        .map(|constraint| constraint.definition.kind());
    let points = Points::new(context.ctx, &stored, kinds, context.linear)?;
    out.ambiguous.extend(points.ambiguous());
    for ((entity, form), reading) in entities
        .iter()
        .zip(forms.iter().cloned())
        .zip(readings.iter())
    {
        let definition = match form {
            Some(form) => EntityDefinition::Free(form),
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
            id: entity.id().clone(),
            sketch: record.id.clone(),
            definition,
            roles: points.roles(entity.id()),
            construction: if entity.construction_read() {
                Some(entity.construction)
            } else {
                (entity.construction || outside || reading.is_some()).then_some(true)
            },
            centerline: None,
            native: None,
            native_options,
            source_settings: NativeOptions::new(),
            native_ref: entity.native_ref.clone().and_then(native_record_id),
        });
    }
    sketch_entities.extend(endpoint_points.iter().filter_map(|point| {
        Some(SketchEntity {
            id: point.id().clone(),
            sketch: record.id.clone(),
            definition: EntityDefinition::Free(planar_curve(&point.geometry)?),
            roles: points.roles(point.id()),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: point.native_ref.clone().and_then(native_record_id),
        })
    }));
    sketch_entities.extend(points.minted(&record.id));
    let mut constraints = Vec::new();
    let mut minted = Minted::default();
    let mut references = Vec::new();
    let mut bound = Vec::new();
    let at = match holder {
        Holder::Ordered(_) => Anchor::Input,
        Holder::Unordered | Holder::Block => Anchor::Current,
    };
    let statement =
        Relations {
            context,
            owner,
            points: &points,
            positions: first(entities.iter().filter_map(
                |entity| match entity.geometry.definition() {
                    Geometry::Point { position } => Some((entity.id(), [position.u, position.v])),
                    _ => None,
                },
            )),
            records: only(
                entities
                    .iter()
                    .filter_map(|entity| Some((entity.native_ref.as_deref()?, entity.id()))),
            ),
            at: &at,
        };
    for constraint in relations {
        let (relation, binding, unbound) = statement.relation(constraint, &minted);
        if let SketchRelation::Coincident {
            a: Operand::Entity(a),
            b: Operand::Entity(b),
        } = &relation
        {
            if a == b {
                out.single_point.push(constraint.id.clone());
                continue;
            }
        }
        if unbound {
            out.unbound.push(constraint.id.clone());
        }
        if points.unplaced(constraint.definition.kind()) {
            out.unplaced.push(constraint.id.clone());
        }
        if let Some((parameter, quantity, parameter_minted)) = binding {
            if constraint.driving == Some(false) && context.entries.contains(&parameter) {
                references.push(parameter.clone());
            }
            bound.push((parameter, quantity));
            if let Some(parameter) = parameter_minted {
                minted.push(parameter);
            }
        }
        constraints.push(SketchConstraint {
            id: constraint.id.clone(),
            sketch: record.id.clone(),
            relation,
            name: None,
            active: None,
            native_options: native_options(constraint.definition.kind()),
            source_settings: NativeOptions::new(),
            native_ref: constraint.native_ref.clone().and_then(native_record_id),
        });
    }
    out.bound.extend(bound);
    out.driven.extend(minted.parameters);
    out.references.extend(references);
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
        loops: Vec::new(),
        id: record.id.clone(),
        owner: owner.clone(),
        name: record.name.clone(),
        plane: match holder {
            Holder::Block => SketchPlane::Block,
            Holder::Ordered(_) | Holder::Unordered => {
                SketchPlane::Placed(Box::new(placement(record.placement, holder)))
            }
        },
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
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
    for stored in texts {
        text::restate(stored, out);
    }
    out.outside_profile.extend(outside_profile);
    out.dimension_circles.extend(
        dimension_circles
            .into_iter()
            .filter(|(construction, circle)| !construction || circle.outcome.left_out())
            .map(|(_, circle)| circle),
    );
    out.measured.extend(
        constraints
            .iter()
            .filter_map(|constraint| match &constraint.relation {
                SketchRelation::Radial {
                    measure,
                    value: Dimension::Parameter(parameter),
                    ..
                } => Some((
                    parameter.clone(),
                    match measure {
                        RadialMeasure::Diameter => DimensionDisplay::Diameter,
                        _ => DimensionDisplay::Radius,
                    },
                )),
                _ => None,
            }),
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

/// The native kind of `geometry`.
fn entity_kind(geometry: &sketches::SketchGeometry) -> &str {
    match geometry.definition() {
        Geometry::Native { native_kind } => native_kind.as_str(),
        Geometry::Point { .. } => "point",
        Geometry::Line { .. } => "line",
        Geometry::Circle { .. } => "circle",
        Geometry::Arc { .. } => "arc",
        Geometry::Ellipse { .. } => "ellipse",
        Geometry::Nurbs { .. } => "nurbs",
    }
}

/// The plane of a sketch whose stored placement is `placement`, on the
/// support of `holder` where the stored frame lies in that plane.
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
            selection(vec![pick(PickTarget::Datum {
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
            reference: Some(InputReference::Picks(Selection {
                at: anchor,
                picks: Picks::Unread,
                native: None,
            })),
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

/// Whether `frame`'s plane is the principal plane `entity`: its normal is the
/// plane's axis, in the axis's sense, and its origin lies on it.
fn in_principal_plane(frame: &FrameValue, entity: PrincipalEntity) -> bool {
    let axis = match entity {
        PrincipalEntity::XyPlane => 2,
        PrincipalEntity::XzPlane => 1,
        PrincipalEntity::YzPlane => 0,
        _ => return false,
    };
    let normal = frame.z_axis.as_raw();
    let normal = [normal.x, normal.y, normal.z];
    let origin = frame.origin.get();
    let origin = [origin.x, origin.y, origin.z];
    let scale = origin
        .iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    (normal[axis] - 1.0).abs() <= EPS_SKETCH_INCIDENCE
        && origin[axis].abs() <= EPS_SKETCH_INCIDENCE * scale
}

/// One pick of `target`, by its target alone.
pub(super) fn pick(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// An ordered selection of `picks`, anchored in the feature's input state.
pub(super) fn selection(picks: Vec<Picked>) -> Result<OrderedSelection, &'static str> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks)?),
        native: None,
    })
}

/// A point for each endpoint record that a curve of `entities` names and
/// that no point entity of them carries, at the first curve end that names
/// the record.
fn endpoint_points(entities: &[&sketches::SketchEntity]) -> Vec<sketches::SketchEntity> {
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
        let Some([start, end]) = ends(&curve.geometry) else {
            continue;
        };
        let [first, second] = curve.endpoint_refs.as_slice() else {
            continue;
        };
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
    points
}

/// What the sketch and the solid say of `entities[index]` where it is a
/// circle built from a dimension record that the design does not keep as
/// decoded; `None` for another entity and for a built circle a cylindrical
/// face of the solid witnesses. A stored circle or arc the circle repeats
/// comes first, then an earlier built circle it repeats, of those `earlier`
/// does not read on a stored curve, then the faces of the solid, then a
/// stored circle or arc its center lies on; the stored candidates count
/// where they share one carrier.
fn reading(
    index: usize,
    entities: &[&sketches::SketchEntity],
    earlier: &[Option<Reading>],
    record: &sketches::Sketch,
    surfaces: &[cadmpeg_ir::geometry::Surface],
) -> Option<Reading> {
    let circle = dimension_circle(entities.get(index)?)?;
    let (center, radius) = circle;
    let stored = entities
        .iter()
        .filter(|candidate| !built(candidate))
        .filter_map(|candidate| Some((*candidate, carrier(&candidate.geometry)?)))
        .collect::<Vec<_>>();
    let repeated = stored
        .iter()
        .filter(|(_, at)| same_carrier(*at, circle))
        .copied()
        .collect::<Vec<_>>();
    if let Some(candidate) = one_carrier(&repeated) {
        return Some(Reading::Repeats(candidate));
    }
    let repeats_built = entities[..index]
        .iter()
        .zip(earlier)
        .find(|(candidate, reading)| {
            !matches!(reading, Some(Reading::Repeats(_) | Reading::OnCurve(_)))
                && dimension_circle(candidate).is_some_and(|at| same_carrier(at, circle))
        });
    if let Some((circle, _)) = repeats_built {
        return Some(Reading::RepeatsBuilt(circle.id().clone()));
    }
    let placement = record.resolved_placement();
    if let Some(frame) = placement {
        let (_, normal, _) = frame;
        let at = model_point(frame, center);
        if surfaces
            .iter()
            .any(|surface| on_cylinder(surface, [normal.x, normal.y, normal.z], at, radius))
        {
            return None;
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
        return Some(Reading::OnCurve(candidate));
    }
    Some(if placement.is_none() {
        Reading::Unplaced
    } else if of_radius.is_empty() {
        Reading::NoCurveOfRadius
    } else {
        Reading::Unwitnessed
    })
}

/// The first curve of `candidates`, each with its carrier, and how many
/// there are, where all lie on one carrier; `None` where there are none or
/// their carriers differ.
fn one_carrier(candidates: &[(&sketches::SketchEntity, ([f64; 2], f64))]) -> Option<Candidate> {
    let (first, at) = candidates.first()?;
    candidates
        .iter()
        .all(|(_, other)| same_carrier(*other, *at))
        .then(|| Candidate {
            curve: first.id().clone(),
            among: candidates.len(),
        })
}

/// Whether two circles or arcs, each as its center and radius, lie on one
/// carrier.
fn same_carrier((a, a_radius): ([f64; 2], f64), (b, b_radius): ([f64; 2], f64)) -> bool {
    near(a, b) && (a_radius - b_radius).abs() <= LINEAR_RESOLUTION_MM
}

/// Whether two points of a sketch are one within the linear resolution.
fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) <= LINEAR_RESOLUTION_MM
}

/// Whether `point` lies on the circle or arc `geometry`.
fn passes_through(geometry: &sketches::SketchGeometry, point: [f64; 2]) -> bool {
    let Some((center, radius)) = carrier(geometry) else {
        return false;
    };
    let offset = [point[0] - center[0], point[1] - center[1]];
    if (offset[0].hypot(offset[1]) - radius).abs() > LINEAR_RESOLUTION_MM {
        return false;
    }
    let Geometry::Arc {
        start_angle,
        end_angle,
        ..
    } = geometry.definition()
    else {
        return true;
    };
    let at_end = ends(geometry).is_some_and(|ends| ends.iter().any(|end| near(*end, point)));
    let tau = std::f64::consts::TAU;
    let turn = (offset[1].portable_atan2(offset[0]) - start_angle.get()).rem_euclid(tau);
    at_end || turn <= (end_angle.get() - start_angle.get()).rem_euclid(tau)
}

/// The built circles of `entities` with a reading, each with whether the
/// decoder marks it construction and what the design does with it: the
/// dimensions that name a circle read on a stored curve name that curve
/// instead, where every relation that names the circle `moves` there.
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
        fn collect(value: serde_json::Value, strings: &mut HashSet<String>) {
            match value {
                serde_json::Value::String(text) => {
                    strings.insert(text);
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        collect(item, strings);
                    }
                }
                serde_json::Value::Object(fields) => {
                    for (_, field) in fields {
                        collect(field, strings);
                    }
                }
                _ => {}
            }
        }
        for old in self.strings[at].drain() {
            if let Some(found) = self.positions.get_mut(&old) {
                found.remove(&at);
            }
        }
        let Ok(value) = cadmpeg_core::serde_erase::to_json_value(relation) else {
            // Unserializable relations may name any entity.
            self.unknown.insert(at);
            return;
        };
        self.unknown.remove(&at);
        collect(value, &mut self.strings[at]);
        for text in &self.strings[at] {
            self.positions.entry(text.clone()).or_default().insert(at);
        }
    }
}

/// Whether `relation`, which names the built circle `entity`, moves to the
/// stored curve `reading` gives: a radial dimension of the circle moves to
/// either curve; a native relation with a value moves only to a curve the
/// circle repeats. Such a relation measures from the circle's center, which
/// a curve the center lies on does not share.
fn moves(reading: &Reading, relation: &SketchRelation<Planar>, entity: &SketchEntityId) -> bool {
    match relation {
        SketchRelation::Radial { of, .. } => of == entity,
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

/// Make the dimension `relation`, which `moves` from `from`, name `to`.
fn redirect(relation: &mut SketchRelation<Planar>, from: &SketchEntityId, to: &SketchEntityId) {
    match relation {
        SketchRelation::Radial { of, .. } => *of = to.clone(),
        SketchRelation::Native { operands, .. } => {
            let mut renamed = Vec::with_capacity(operands.len());
            for operand in operands.drain(..) {
                let operand = match operand {
                    Operand::Entity(id) if &id == from => Operand::Entity(to.clone()),
                    other => other,
                };
                if !renamed.contains(&operand) {
                    renamed.push(operand);
                }
            }
            *operands = renamed;
        }
        _ => {}
    }
}

/// The model point at `at` in the sketch frame `frame`, whose second axis
/// is the normal across the first.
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

/// Whether `surface` is a cylinder of `radius` whose axis lies along
/// `normal` through `at`.
fn on_cylinder(
    surface: &cadmpeg_ir::geometry::Surface,
    normal: [f64; 3],
    at: [f64; 3],
    radius: f64,
) -> bool {
    cylinder_through(surface, normal, at)
        .is_some_and(|size| (size - radius).abs() <= LINEAR_RESOLUTION_MM)
}

/// Whether `surface` is solved and is no plane parallel to the plane of
/// the sketch frame `frame`.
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

/// The distance from `at` to the surface of `geometry`, where the decoder
/// solves that distance for the kind of surface.
pub(super) fn surface_distance(
    geometry: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    at: [f64; 3],
) -> Option<f64> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    let offset =
        |origin: cadmpeg_ir::math::Point3| [at[0] - origin.x, at[1] - origin.y, at[2] - origin.z];
    let along = |offset: [f64; 3], axis: cadmpeg_ir::math::Vector3| {
        offset[0] * axis.x + offset[1] * axis.y + offset[2] * axis.z
    };
    match geometry {
        SolvedSurfaceGeometry::Plane(plane) => {
            let axis = *plane.frame().axis().as_raw();
            let offset = offset(plane.origin().get());
            Some(along(offset, axis).abs())
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let axis = *cylinder.frame().axis().as_raw();
            let offset = offset(cylinder.origin().get());
            let run = along(offset, axis);
            let across = [
                offset[0] - run * axis.x,
                offset[1] - run * axis.y,
                offset[2] - run * axis.z,
            ];
            let radius = cylinder.radius().get();
            Some((across[0].hypot(across[1]).hypot(across[2]) - radius).abs())
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let offset = offset(sphere.center().get());
            let radius = sphere.radius().get();
            Some((offset[0].hypot(offset[1]).hypot(offset[2]) - radius).abs())
        }
        _ => None,
    }
}

/// The radius of `surface` where it is a cylinder whose axis lies along
/// `normal` through `at`.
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

/// Whether the decoder built `entity` from a relation record: its geometry
/// carrier is the relation instance.
fn built(entity: &sketches::SketchEntity) -> bool {
    entity
        .geometry_ref
        .as_deref()
        .is_some_and(|carrier| carrier.starts_with(RELATION_INSTANCE_ID_PREFIX))
}

/// The center and radius of a circle the decoder built from a dimension
/// record.
fn dimension_circle(entity: &sketches::SketchEntity) -> Option<([f64; 2], f64)> {
    match entity.geometry.definition() {
        Geometry::Circle { center, radius } if built(entity) => {
            Some(([center.u, center.v], radius.get()))
        }
        _ => None,
    }
}

/// The center and radius of a circle or an arc.
fn carrier(geometry: &sketches::SketchGeometry) -> Option<([f64; 2], f64)> {
    match geometry.definition() {
        Geometry::Circle { center, radius } | Geometry::Arc { center, radius, .. } => {
            Some(([center.u, center.v], radius.get()))
        }
        _ => None,
    }
}

/// The curves of `entities` read from a curve record of state `0`, with
/// their construction bit clear, where the sketch's other non-construction
/// curves close only through them (`profile_check::needed`). A built circle
/// the design leaves out or states construction (`reading`) is none of the
/// other curves.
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

/// A solid extrude of the closed profile of `sketch`, after helpers that
/// those loops do not name are left out. The entity ids that remain, the
/// extrude's profile picks, and the loss when a projected helper leaves.
#[cfg(test)]
pub(crate) fn solid_extrude_leaves_unprofiled_helpers(
    sketch: &sketches::Sketch,
    entities: &[sketches::SketchEntity],
) -> (
    Vec<SketchEntityId>,
    Vec<SketchEntityId>,
    Option<cadmpeg_ir::report::loss::LossNote>,
) {
    let uses = sketch
        .profiles
        .iter()
        .flatten()
        .map(|usage| &usage.entity)
        .collect::<HashSet<_>>();
    let refs = entities.iter().collect::<Vec<_>>();
    let constraints: &[SketchConstraint<Planar>] = &[];
    let helpers = helpers::sketch_helpers(
        &refs,
        std::iter::empty::<&SketchEntity<Planar>>(),
        &uses,
        constraints,
    );
    let ir = |entity: &sketches::SketchEntity| {
        let definition = match planar_curve(&entity.geometry) {
            Some(form) => EntityDefinition::Free(form),
            None => EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(native_name(entity_kind(
                    &entity.geometry,
                )))),
                solved: None,
            },
        };
        SketchEntity {
            id: entity.id().clone(),
            sketch: entity.sketch.clone(),
            definition,
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    };
    let profile: OrderedSelection = Selection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(
                uses.iter()
                    .map(|id| pick(PickTarget::SketchEntity((*id).clone())))
                    .collect(),
            )
            .expect("profile members are distinct"),
        ),
        native: None,
    };
    let mut design = cadmpeg_ir::document::Design {
        sketch_entities: entities.iter().map(ir).collect(),
        features: vec![Feature {
            id: FeatureId::mint("synthetic:test:feature#extrude").expect("identity grammar"),
            name: None,
            suppressed: None,
            definition: DesignDefinition {
                operation: FeatureOperation::Extrude(Box::new(
                    cadmpeg_ir::design::ops::swept::Extrude {
                        profile,
                        loops: None,
                        direction: None,
                        origin: None,
                        span: None,
                        draft: None,
                        fit: None,
                        outside: None,
                        sheet_cut: None,
                        output: cadmpeg_ir::design::options::SolidOutput {
                            body: Some(cadmpeg_ir::design::options::BodyForm::Solid),
                            boolean: None,
                        },
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    },
                )),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        }],
        ..cadmpeg_ir::document::Design::default()
    };
    let left_out = leave_out(&mut design, &helpers);
    let note = super::sketch_helper_left_out_note(&left_out);
    let remaining = design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect();
    let picks = match &design.features[0].definition.operation {
        FeatureOperation::Extrude(extrude) => match &extrude.profile.picks {
            Picks::Named(members) => members
                .as_slice()
                .iter()
                .filter_map(|picked| match &picked.target {
                    PickTarget::SketchEntity(id) => Some(id.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    (remaining, picks, note)
}

#[cfg(test)]
mod tests {
    use super::{
        block_instances, endpoint_points, EntityDefinition, EntityForm, Records, Sketch,
        SketchPlane, SketchSolve, Sketches,
    };
    use crate::design_read::nodes::{Node, Role};
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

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
            EntityDefinition, EntityForm, PlanarCurve, SketchPlane,
        };
        use cadmpeg_ir::transform::Transform;

        let (mut ir, read) = crate::design_v11::tests::state_zero::read_fixture(10.0);
        crate::design_v11::tests::state_zero::project_extrude(
            &mut ir,
            &read,
            &std::collections::HashSet::new(),
        );
        let host = ir.design.sketches[0].id.clone();
        let definition = SketchId::mint("sldprt:model:sketch#definition").unwrap();
        let owner = Node {
            id: cadmpeg_ir::design::ids::FeatureId::mint("sldprt:model:feature#definition")
                .unwrap(),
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
            let entity = cadmpeg_ir::design::ops::sketch::SketchEntity {
                id: source.id().clone(),
                sketch: definition.clone(),
                definition: EntityDefinition::Free(super::planar_curve(&source.geometry).unwrap()),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
                native_ref: None,
            };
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
                let placed = |p: cadmpeg_ir::units::FinitePoint2| {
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
                .with_projection_instance(Some(feature.id.as_str().to_owned()));
                let mut stated = out.entities[index].clone();
                stated.id = entity.id().clone();
                stated.sketch = host.clone();
                stated.definition =
                    EntityDefinition::Free(super::planar_curve(&entity.geometry).unwrap());
                out.entities.push(stated);
                read_entities.push(entity);
            }
            stated.nodes.push(feature);
        }
        stated.sketch_entities = read_entities;
        super::block_instances(&Records::of(&stated), &mut out);
        assert_eq!(out.block_instances.len(), 2);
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
                    cadmpeg_ir::units::FinitePoint2::new(insertion).unwrap()
                ))
            );
            assert_eq!(out.entities.iter().filter(|entity| matches!(&entity.definition,
                EntityDefinition::Defined { form, solved: Some(_) } if matches!(&**form, EntityForm::Instanced { instance, .. } if instance == id))).count(), 4);
        }
    }
    /// The message of the loss that `out` charges for the instance `node`.
    fn reason(out: &Sketches, node: &crate::design_read::nodes::Node) -> Option<String> {
        out.instance_loss(node).map(|loss| loss.message)
    }

    #[test]
    fn owned_block_instance_states_its_definition_and_insertion_without_inventing_rotation() {
        use cadmpeg_ir::design::evaluation::EvaluationStatus;
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::options::NativeOptions;
        let host = FeatureId::mint("synthetic:test:feature#host").unwrap();
        let block = FeatureId::mint("synthetic:test:feature#block").unwrap();
        let instance = FeatureId::mint("synthetic:test:feature#instance").unwrap();
        let host_sketch = SketchId::mint("synthetic:test:sketch#host").unwrap();
        let block_sketch = SketchId::mint("synthetic:test:sketch#block").unwrap();
        let node = |id, role| Node {
            id,
            name: None,
            suppressed: false,
            native_ref: "synthetic:native:feature#one".into(),
            role,
            references: Vec::new(),
            repeats: None,
        };
        let mut read = crate::design_read::DesignRead {
            nodes: vec![
                node(host.clone(), Role::Sketch(Some(host_sketch.clone()))),
                node(block.clone(), Role::Block(Some(block_sketch.clone()))),
                node(
                    instance,
                    Role::Instance {
                        block: Some((23, block.clone())),
                        host: Some(host.clone()),
                        origin: cadmpeg_ir::units::FinitePoint3::new(
                            cadmpeg_ir::math::Point3::new(12.0, 5.0, 0.0),
                        ),
                        placement: None,
                    },
                ),
            ],
            sketches: vec![crate::design_read::sketches::Sketch {
                id: host_sketch.clone(),
                name: None,
                configuration: None,
                placement: crate::design_read::sketches::SketchPlacement::try_resolved(
                    cadmpeg_ir::math::Point3::new(2.0, 3.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                profiles: crate::design_read::sketches::SketchProfiles::default(),
                native_ref: None,
            }],
            ..Default::default()
        };
        let record = |id, owner| Sketch {
            loops: Vec::new(),
            id,
            owner,
            name: None,
            plane: SketchPlane::Block,
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        };
        let mut out = Sketches {
            records: vec![
                record(host_sketch.clone(), host),
                record(block_sketch.clone(), block),
            ],
            ..Default::default()
        };
        block_instances(&Records::of(&read), &mut out);
        let [entity, insertion] = out.entities.as_slice() else {
            panic!("a block instance and its insertion point")
        };
        assert_eq!(entity.sketch, host_sketch);
        let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
            panic!("unplaced block")
        };
        let EntityForm::BlockInstance(placed) = form.as_ref() else {
            panic!("block instance")
        };
        assert_eq!(placed.block, block_sketch);
        assert!(placed.angle.is_none() && placed.scale.is_none());
        assert!(
            matches!(&insertion.definition, EntityDefinition::Free(super::PlanarCurve::Point(point)) if point.get() == Point2::new(10.0, 2.0))
        );
        assert!(
            matches!(&insertion.roles[..], [role] if role.of == entity.id && role.role == super::DefiningRole::Insertion)
        );
        read.sketch_entities.push(
            SketchEntity::new(
                SketchEntityId::mint("synthetic:test:entity#placed-copy").unwrap(),
                host_sketch.clone(),
                SketchGeometryDefinition::Point {
                    position: Point2::new(1.0, 2.0),
                }
                .try_into()
                .unwrap(),
            )
            .with_projection_instance(Some(read.nodes[2].id.as_str().to_owned())),
        );
        assert!(
            out.block_instances.contains_key(&read.nodes[2].id),
            "the sketch states the unplaced instance"
        );
        assert!(reason(&out, &read.nodes[2])
            .is_some_and(|text| text.ends_with("the placement is unresolved.")));
        // A mirrored placement and one that leaves the host plane state no rotation and scale.
        let mut placed_read = read.clone();
        placed_read.sketch_entities.clear();
        for (rows, expected) in [
            (
                [
                    [-1.0, 0.0, 0.0, 12.0],
                    [0.0, 1.0, 0.0, 5.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
                Some("the mirrored placement has no block-instance representation."),
            ),
            (
                [
                    [1.0, 0.0, 0.0, 12.0],
                    [0.0, 0.0, -1.0, 5.0],
                    [0.0, 1.0, 0.0, 0.0],
                ],
                Some("the placement is not a rotation and scale in the plane of the host sketch."),
            ),
            (
                [
                    [1.0, 0.0, 0.0, 12.0],
                    [0.0, 1.0, 0.0, 5.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
                None,
            ),
        ] {
            let Role::Instance { placement, .. } = &mut placed_read.nodes[2].role else {
                panic!("an instance")
            };
            *placement = cadmpeg_ir::transform::Transform::affine(rows);
            let mut out = Sketches {
                records: out.records.clone(),
                ..Default::default()
            };
            block_instances(&Records::of(&placed_read), &mut out);
            assert!(out.block_instances.contains_key(&placed_read.nodes[2].id));
            let text = reason(&out, &placed_read.nodes[2]);
            assert_eq!(text.is_some(), expected.is_some(), "{text:?}");
            assert!(expected.is_none_or(|end| text.is_some_and(|text| text.ends_with(end))));
        }
        out.entities.clear();
        out.block_instances.clear();
        block_instances(&Records::of(&read), &mut out);
        assert!(
            out.entities.is_empty(),
            "an incomplete binding keeps the instance native"
        );
        assert!(out.block_instances.is_empty());
        let definition_id = SketchEntityId::mint("synthetic:test:entity#definition").unwrap();
        let copy_id = read.sketch_entities[0].id().clone();
        let source = "synthetic:native:curve#one".to_owned();
        read.sketch_entities[0].native_ref = Some(source.clone());
        read.sketch_entities.push(
            SketchEntity::new(
                definition_id.clone(),
                block_sketch.clone(),
                SketchGeometryDefinition::Point {
                    position: Point2::new(0.0, 0.0),
                }
                .try_into()
                .unwrap(),
            )
            .with_native_ref(Some(source)),
        );
        let placed_curve = super::PlanarCurve::Point(
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
        );
        let output_entity = |id, sketch, curve| cadmpeg_ir::design::ops::sketch::SketchEntity {
            id,
            sketch,
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        };
        out.entities = vec![
            output_entity(copy_id.clone(), host_sketch.clone(), placed_curve.clone()),
            output_entity(
                definition_id.clone(),
                block_sketch.clone(),
                placed_curve.clone(),
            ),
        ];
        block_instances(&Records::of(&read), &mut out);
        assert!(
            out.block_instances.contains_key(&read.nodes[2].id),
            "the sketch states the instance, so the feature leaves the timeline"
        );
        let EntityDefinition::Defined {
            form,
            solved: Some(curve),
        } = &out.entities[0].definition
        else {
            panic!("placed copy must be instanced")
        };
        let EntityForm::Instanced { instance, of } = form.as_ref() else {
            panic!("placed copy must identify its block")
        };
        assert_eq!(of, &definition_id);
        assert_eq!(curve, &placed_curve);
        assert!(out.entities.iter().any(|entity| &entity.id == instance
            && entity.sketch == host_sketch
            && matches!(&entity.definition, EntityDefinition::Defined { form, .. }
                if matches!(form.as_ref(), EntityForm::BlockInstance(_)))));
        let endpoint_native = "synthetic:native:point#start".to_owned();
        let line_geometry = SketchGeometryDefinition::Line {
            start: Point2::new(1.0, 2.0),
            end: Point2::new(3.0, 2.0),
        }
        .try_into()
        .unwrap();
        read.sketch_entities[0].geometry = line_geometry;
        read.sketch_entities[0].endpoint_refs = vec![
            endpoint_native.clone(),
            "synthetic:native:point#end".to_owned(),
        ];
        let endpoint_id = SketchEntityId::mint(format!("{copy_id}/start-point")).unwrap();
        let source_point_id =
            SketchEntityId::mint("synthetic:test:entity#definition-point").unwrap();
        let point_entity = |id, sketch| {
            let mut entity = output_entity(id, sketch, placed_curve.clone());
            entity.native_ref = cadmpeg_ir::native::native_record_id(endpoint_native.clone());
            entity
        };
        out.entities = vec![
            output_entity(copy_id.clone(), host_sketch.clone(), placed_curve.clone()),
            output_entity(
                definition_id.clone(),
                block_sketch.clone(),
                placed_curve.clone(),
            ),
            point_entity(endpoint_id.clone(), host_sketch.clone()),
            point_entity(source_point_id.clone(), block_sketch.clone()),
        ];
        block_instances(&Records::of(&read), &mut out);
        assert!(matches!(&out.entities[2].definition,
            EntityDefinition::Defined { form, solved: Some(curve) }
                if matches!(form.as_ref(), EntityForm::Instanced { of, .. } if of == &source_point_id)
                    && curve == &placed_curve));
        out.entities = vec![
            output_entity(copy_id.clone(), host_sketch.clone(), placed_curve.clone()),
            output_entity(
                definition_id.clone(),
                block_sketch.clone(),
                placed_curve.clone(),
            ),
            point_entity(endpoint_id, host_sketch.clone()),
        ];
        block_instances(&Records::of(&read), &mut out);
        assert_eq!(out.entities.len(), 3);
        assert!(matches!(
            &out.entities[0].definition,
            EntityDefinition::Free(_)
        ));
        assert!(matches!(
            &out.entities[2].definition,
            EntityDefinition::Free(_)
        ));
        read.sketch_entities.push(read.sketch_entities[0].clone());
        out.entities = vec![
            output_entity(copy_id.clone(), host_sketch.clone(), placed_curve.clone()),
            output_entity(
                definition_id.clone(),
                block_sketch.clone(),
                placed_curve.clone(),
            ),
        ];
        block_instances(&Records::of(&read), &mut out);
        assert_eq!(out.entities.len(), 2);
        assert!(
            matches!(&out.entities[0].definition, EntityDefinition::Free(curve) if curve == &placed_curve)
        );
        read.sketch_entities.pop();
        read.sketch_entities.push(
            SketchEntity::new(
                SketchEntityId::mint("synthetic:test:entity#ambiguous").unwrap(),
                block_sketch.clone(),
                read.sketch_entities[1].geometry.clone(),
            )
            .with_native_ref(read.sketch_entities[1].native_ref.clone()),
        );
        out.entities = vec![
            output_entity(copy_id, host_sketch.clone(), placed_curve.clone()),
            output_entity(definition_id, block_sketch.clone(), placed_curve.clone()),
        ];
        block_instances(&Records::of(&read), &mut out);
        assert_eq!(out.entities.len(), 2);
        assert!(
            matches!(&out.entities[0].definition, EntityDefinition::Free(curve) if curve == &placed_curve)
        );
        read.sketch_entities.clear();
        let Role::Instance { placement, .. } = &mut read.nodes[2].role else {
            panic!("instance")
        };
        *placement = cadmpeg_ir::transform::Transform::affine([
            [0.0, -1.0, 0.0, 12.0],
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        out.entities.clear();
        block_instances(&Records::of(&read), &mut out);
        let EntityDefinition::Defined { form, .. } = &out.entities[0].definition else {
            panic!("block")
        };
        let EntityForm::BlockInstance(placed) = form.as_ref() else {
            panic!("block instance")
        };
        assert!(
            matches!(&placed.angle, Some(super::Dimension::Literal(angle)) if (angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12)
        );
        assert!(
            matches!(&placed.scale, Some(super::Dimension::Literal(scale)) if scale.get() == 1.0)
        );
        let Role::Instance { origin, .. } = &mut read.nodes[2].role else {
            panic!("instance")
        };
        *origin =
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(12.0, 5.0, 1.0));
        out.entities.clear();
        block_instances(&Records::of(&read), &mut out);
        assert_eq!(out.entities.len(), 1);
        out.records.pop();
        out.entities.clear();
        block_instances(&Records::of(&read), &mut out);
        assert!(out.entities.is_empty());
    }

    #[test]
    fn coincident_block_instances_keep_separate_endpoint_points() {
        let sketch = SketchId::mint("synthetic:test:sketch#one").unwrap();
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
        let points = endpoint_points(&[&first, &second]);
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
}

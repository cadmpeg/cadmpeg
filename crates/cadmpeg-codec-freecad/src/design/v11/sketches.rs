// SPDX-License-Identifier: Apache-2.0
//! The sketches of a `FreeCAD` document as v11 planar sketches (§6.1).
//!
//! A `Sketcher::SketchObject` stores each constraint by its type code and
//! its operands as `(GeoId, PointPos)` pairs, which `Sketch.cpp` reads by
//! position: which operands are set and which name a point decide the form.
//! [`StoredSketches`] keeps that stored form, and the statement reads the
//! relations from those rows. Each design record keeps the id of the
//! decoded record it restates.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::design::sketch_curve::SketchLocus;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, ConstructionKind, FrameAxis, InputReference, InputRole,
    PostStep, Relation, ScalarDimension, SourceMode, Subject,
};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, LinkState, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DefiningRole, Derivation, DerivationMode, DistanceAxis,
    EntityDefinition, EntityForm, EntityRole, Operand, Planar, PlanarCurve, RadialMeasure, Sketch,
    SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve, SolveState,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, PrincipalEntity,
    Selection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

use crate::design::sketch_curve::ReadEntity;
use crate::design::stored::StoredParameter;

use super::attached_geometry::{self, AttachedGeometry};
use super::text_outlines::{Outline, TextOutlines};
use super::Source;
use crate::design::{
    EXTERNAL_GEOMETRY_DEFINING_FLAG, EXTERNAL_GEOMETRY_FROZEN_FLAG, EXTERNAL_GEOMETRY_MISSING_FLAG,
};
use crate::loss::FreecadLossCode;
use crate::native::{LinkTarget, ObjectRecord, PropertyRecord};

mod missing_fact;
mod perpendicular;

/// The sketches of a document, read from their geometry, constraint, and
/// link records.
#[derive(Debug, Default)]
pub(crate) struct StoredSketches {
    /// Each sketch, in the order of its object.
    pub(crate) sketches: Vec<StoredSketch>,
    /// Each external geometry's link and flags, by the id of its entity.
    pub(crate) externals: BTreeMap<SketchEntityId, StoredExternal>,
}

/// One sketch as its object stores it.
#[derive(Debug)]
pub(crate) struct StoredSketch {
    /// The sketch's id.
    pub(crate) id: SketchId,
    /// The feature of the sketch object.
    pub(crate) feature: FeatureId,
    /// The sketch object's id.
    pub(crate) native_ref: Option<String>,
    /// The frame the placement stores, where its axes normalize.
    pub(crate) frame: Option<FrameValue>,
    /// The geometry elements, in stored order, including the axes and the
    /// origin the decoder adds.
    pub(crate) entities: Vec<ReadEntity>,
    /// The constraints, in stored order.
    pub(crate) constraints: Vec<StoredConstraint>,
}

/// A constraint as the sketch stores it.
#[derive(Debug)]
pub(crate) struct StoredConstraint {
    /// The constraint's id.
    pub(crate) id: SketchConstraintId,
    /// The `Type` code. Absent when the attribute is missing or not an integer.
    pub(crate) code: Option<i64>,
    /// `Type` was present and not an integer.
    pub(crate) type_malformed: bool,
    /// The set operands, in stored order.
    pub(crate) operands: Vec<StoredOperand>,
    /// The parameter that holds the constraint's `Value`.
    pub(crate) parameter: Option<ParameterId>,
    /// The stored `Value`.
    pub(crate) value: Option<f64>,
    /// The constraint's `Name`.
    pub(crate) name: Option<String>,
    /// Whether the solver applies the constraint.
    pub(crate) active: Option<bool>,
    /// The stored `Orientation`.
    pub(crate) orientation: Option<u32>,
    /// The stored metadata text.
    pub(crate) metadata: Option<String>,
    /// Whether the metadata states text.
    pub(crate) has_text: bool,
    /// Whether the constraint is shown.
    pub(crate) visible: Option<bool>,
    /// Whether the constraint is in virtual space.
    pub(crate) virtual_space: Option<bool>,
    /// The stored label distance.
    pub(crate) label_distance: Option<FiniteReal>,
    /// The stored label position.
    pub(crate) label_position: Option<FiniteReal>,
    /// The property that stores the constraint.
    pub(crate) native_ref: Option<String>,
    /// An internal alignment of a helper to its parent.
    pub(crate) alignment: Option<StoredAlignment>,
}

/// An internal alignment, as the role it gives its helper or as the
/// relation a deactivated or named one states.
#[derive(Debug)]
pub(crate) struct StoredAlignment {
    /// The helper entity.
    pub(crate) helper: SketchEntityId,
    /// The entity the helper belongs to.
    pub(crate) parent: SketchEntityId,
    /// The `InternalAlignmentType` name.
    pub(crate) name: &'static str,
    /// The pole or knot index.
    pub(crate) index: Option<u32>,
    /// The role an active, unnamed alignment gives its helper.
    pub(crate) role: DefiningRole,
}

/// One `(GeoId, PointPos)` operand of a constraint.
#[derive(Debug)]
pub(crate) struct StoredOperand {
    /// The `PointPos`: 0 the curve, 1 its start, 2 its end, 3 its center.
    pub(crate) position: i64,
    /// What the operand names.
    pub(crate) target: OperandTarget,
}

/// What a constraint operand names.
#[derive(Debug)]
pub(crate) enum OperandTarget {
    /// One of the sketch's own axes or its origin.
    Frame(PrincipalEntity),
    /// A sketch entity or a point on one.
    Locus(SketchLocus),
    /// A `GeoId`, stored here, that names no entity of the sketch.
    Unresolved(i64),
}

/// The link and flags of one external geometry.
#[derive(Debug)]
pub(crate) struct StoredExternal {
    /// The `ExternalGeometryExtension` flags, where the geometry is cached.
    pub(crate) flags: Option<u64>,
    /// The linked object and its subelements.
    pub(crate) link: Option<(String, Vec<String>)>,
    /// The property that stores the link, when distinct from the geometry record.
    pub(crate) link_property: Option<String>,
}

/// The design records of the document's sketches.
#[derive(Debug, Default)]
pub(super) struct Projected {
    pub(super) sketches: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) targets: Targets,
}

/// What the statement of one document's sketches reads.
pub(super) struct Scope<'a> {
    pub(super) ctx: &'a DecodeContext<'a>,
    /// The parameters read from the document, for an attachment offset's
    /// bindings.
    pub(super) parameters: HashMap<(&'a FeatureId, &'a str), &'a StoredParameter>,
    pub(super) by_object: HashMap<&'a str, &'a ObjectRecord>,
    pub(super) stored: &'a StoredSketches,
    pub(super) source: &'a Source<'a>,
    pub(super) objects: &'a [ObjectRecord],
    /// The container of each `PartDesign::Body`, by the Body's object.
    pub(super) bodies: HashMap<&'a str, ContainerId>,
    /// The members of the root `Group`.
    pub(super) grouped: &'a BTreeSet<Member>,
    /// The design containers of the document.
    pub(super) containers: &'a [Container],
    /// The stored shapes, where an attachment of the document needs them.
    pub(super) attached_geometry: Option<AttachedGeometry<'a>>,
}

/// What a link to an object of the document picks.
#[derive(Debug, Default)]
pub(super) struct Targets {
    /// The design features by the object they were read from, and whether
    /// each is a datum.
    features: HashMap<String, (FeatureId, bool)>,
    /// The origin planes, axes, and points by their object.
    origins: HashMap<String, PickTarget>,
    /// The sketches by the object they were read from.
    sketches: HashMap<String, SketchId>,
    /// The `PartDesign::Plane` objects.
    planes: HashSet<String>,
    plane_features: HashSet<FeatureId>,
    /// The ordered container of each feature a Body holds, and its index
    /// among the container's members.
    order: HashMap<FeatureId, (ContainerId, usize)>,
    /// The features of the root `Group`.
    grouped: HashSet<FeatureId>,
    /// The features a Body lists at or after its stated rollback (its
    /// `Tip`), which no current state holds (§5.2). `FreeCAD` computes them
    /// all the same.
    unbuilt: HashSet<FeatureId>,
    /// The features with no state or result of their own (§5.4): a sketch,
    /// a datum, a suppressed feature.
    stateless: HashSet<FeatureId>,
    /// The features that place occurrences, which have no result of their
    /// own (§5.3): a link to one has no design pick.
    placing: HashSet<FeatureId>,
}

impl Targets {
    /// Whether `target` precedes `holder` in the same ordered container.
    pub(super) fn precedes_in_container(&self, holder: &FeatureId, target: &FeatureId) -> bool {
        match (self.order.get(holder), self.order.get(target)) {
            (Some((home, at)), Some((container, index))) => container == home && index < at,
            _ => false,
        }
    }

    /// The principal target for an origin object (`XY_Plane`, `X_Axis`, ...).
    pub(super) fn origin(&self, object: &str) -> Option<&PickTarget> {
        self.origins.get(object)
    }
}

/// The sketch of each sketch feature among `features` and its records. Each
/// feature whose sketch is stated operates on it.
pub(super) fn project(
    scope: &Scope<'_>,
    texts: &mut TextOutlines,
    features: &mut [Feature],
    losses: &mut Vec<LossNote>,
) -> Result<Projected, ResourceLimit> {
    let sketches = scope
        .stored
        .sketches
        .iter()
        .map(|sketch| (&sketch.feature, sketch))
        .collect::<HashMap<_, _>>();
    let projected = |feature: &Feature| {
        matches!(
            feature.definition.operation,
            FeatureOperation::Unresolved {
                family: OperationFamily::Sketch,
                ..
            }
        )
        .then(|| sketches.get(&feature.id).copied())
        .flatten()
    };
    let mut targets = Targets {
        plane_features: HashSet::new(),
        features: features
            .iter()
            .filter_map(|feature| {
                let datum = matches!(
                    feature.definition.operation,
                    FeatureOperation::Unresolved {
                        family: OperationFamily::Datum,
                        ..
                    }
                );
                Some((
                    feature.native_ref.clone()?.as_str().to_owned(),
                    (feature.id.clone(), datum),
                ))
            })
            .collect(),
        origins: origins(scope),
        sketches: features
            .iter()
            .filter_map(|feature| {
                Some((
                    feature.native_ref.clone()?.as_str().to_owned(),
                    projected(feature)
                        .map(|sketch| &sketch.id)
                        .or_else(|| texts.sketch(&feature.id))?
                        .clone(),
                ))
            })
            .collect(),
        planes: scope
            .objects
            .iter()
            .filter(|object| object.type_name == "PartDesign::Plane")
            .map(|object| object.id().clone())
            .collect(),
        order: scope
            .containers
            .iter()
            .filter_map(|container| match container {
                Container::Ordered { id, members, .. } => Some((id, members)),
                Container::Unordered { .. } | Container::Unstated { .. } => None,
            })
            .flat_map(|(id, members)| {
                members
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, member)| match member {
                        Member::Feature(feature) => Some((feature.clone(), (id.clone(), index))),
                        Member::Container(_) => None,
                    })
            })
            .collect(),
        grouped: scope
            .grouped
            .iter()
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature.clone()),
                Member::Container(_) => None,
            })
            .collect(),
        unbuilt: scope
            .containers
            .iter()
            .filter_map(|container| match container {
                Container::Ordered {
                    members,
                    rollback: Some(Rollback::Before(first)),
                    ..
                } => Some(members.iter().skip_while(move |member| *member != first)),
                Container::Ordered { .. }
                | Container::Unordered { .. }
                | Container::Unstated { .. } => None,
            })
            .flatten()
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature.clone()),
                Member::Container(_) => None,
            })
            .collect(),
        stateless: features
            .iter()
            .filter(|feature| {
                feature.definition.operation.cannot_change_state()
                    || texts.sketch(&feature.id).is_some()
                    || matches!(feature.suppressed, Some(Dimension::Literal(true)))
            })
            .map(|feature| feature.id.clone())
            .collect(),
        placing: features
            .iter()
            .filter(|feature| feature.definition.operation.places_occurrences())
            .map(|feature| feature.id.clone())
            .collect(),
    };
    targets.plane_features = targets
        .planes
        .iter()
        .filter_map(|object| targets.features.get(object).map(|(plane, _)| plane.clone()))
        .collect();
    let mut out = Projected::default();
    for feature in features.iter_mut() {
        if let Some(outline) = texts.outlines.get_mut(&feature.id) {
            text(scope, &targets, feature, outline, &mut out, losses);
            continue;
        }
        let Some(record) = projected(feature) else {
            continue;
        };
        sketch(scope, &targets, feature, record, &mut out, losses)?;
        feature.definition.operation = FeatureOperation::Sketch(record.id.clone());
    }
    out.targets = targets;
    Ok(out)
}

/// States the text `feature` as the sketch of its outline, which holds the
/// text's placement.
fn text(
    scope: &Scope<'_>,
    targets: &Targets,
    feature: &mut Feature,
    outline: &mut Outline,
    out: &mut Projected,
    losses: &mut Vec<LossNote>,
) {
    let mut source_settings = NativeOptions::new();
    let mut placed = attachment(
        scope,
        targets,
        &Attached {
            feature: &feature.id,
            object: Some(&outline.object),
            label: format!("sketch {}", outline.sketch),
            sketch: true,
            frame: Some(outline.frame.clone()),
        },
        &mut source_settings,
        losses,
    );
    leading_offset(&mut placed, targets);
    out.entities.append(&mut outline.entities);
    out.sketches.push(Sketch {
        loops: std::mem::take(&mut outline.loops),
        id: outline.sketch.clone(),
        owner: feature.id.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(placed)),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: outline.status,
        },
        native_options: NativeOptions::new(),
        source_settings,
        native_ref: native_record_id(outline.object.clone()),
    });
    feature.definition.operation = FeatureOperation::Sketch(outline.sketch.clone());
    feature.placement = None;
}

fn sketch(
    scope: &Scope<'_>,
    targets: &Targets,
    feature: &mut Feature,
    record: &StoredSketch,
    out: &mut Projected,
    losses: &mut Vec<LossNote>,
) -> Result<(), ResourceLimit> {
    let entities = record
        .entities
        .iter()
        .filter(|entity| !builtin(&entity.id))
        .collect::<Vec<_>>();
    let by_id = entities
        .iter()
        .rev()
        .map(|&e| (&e.id, e))
        .collect::<HashMap<_, _>>();
    let roles = roles(&record.constraints);
    let mut loci = Vec::new();
    for constraint in &record.constraints {
        loci.extend(
            constraint
                .operands
                .iter()
                .filter_map(|operand| match &operand.target {
                    OperandTarget::Locus(locus) => Some(locus.clone()),
                    _ => None,
                }),
        );
        loci.extend(ends_measured(constraint, &by_id));
    }
    // A `FreeCAD` sketch stores the points of its curves in the curves.
    let points = CurvePoints::of(scope.ctx, &loci, &by_id)?;
    let minted = points.entities(&record.id);
    let view = View {
        entities: entities
            .iter()
            .map(|entity| (&entity.id, *entity))
            .collect(),
        minted: minted.iter().map(|entity| entity.id.clone()).collect(),
        points: &points,
        roles: &roles,
    };
    let sources = sources(scope, targets, &feature.id, &entities, losses);
    let unlinked = unlinked(targets, &feature.id);
    for entity in &entities {
        let (definition, construction) = definition(scope, entity, &unlinked, &sources, losses);
        let mut source_settings = NativeOptions::new();
        if let Some(property) = scope
            .stored
            .externals
            .get(&entity.id)
            .and_then(|external| external.link_property.as_ref())
            .and_then(|property| NonBlankString::new(property.clone()))
        {
            option(
                &mut source_settings,
                "external_link_property",
                NativeOption::Text(Dimension::Literal(property)),
            );
        }
        out.entities.push(SketchEntity {
            id: entity.id.clone(),
            sketch: record.id.clone(),
            definition,
            roles: roles.get(&entity.id).cloned().unwrap_or_default(),
            construction,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings,
            native_ref: entity.native_ref.clone().and_then(native_record_id),
        });
    }
    out.entities.extend(minted);
    for constraint in &record.constraints {
        let mut native_options = NativeOptions::new();
        let stated = if let Some(alignment) = &constraint.alignment {
            if states_role(constraint) {
                continue;
            }
            alignment_relation(alignment, &mut native_options)
        } else {
            let stated = relation(&view, constraint, &unlinked);
            if stated.native {
                let cause = missing_fact::missing_fact(&view, constraint);
                losses.push(FreecadLossCode::DesignSketchRelationNative.note(format!(
                    "sketch constraint {} {cause}; it states its native kind",
                    constraint.id
                )));
            }
            if stated.unplaced {
                losses.push(FreecadLossCode::DesignSketchLocusUnplaced.note(format!(
                    "sketch constraint {} names the start, end, or center of a curve that stores no position there; it states the curve",
                    constraint.id
                )));
            }
            if view.names_vertex(constraint) {
                losses.push(FreecadLossCode::DesignSketchLocusAssumed.note(format!(
                    "sketch constraint {} names the center position of a parabola; it states the vertex, which the parabola stores as its center",
                    constraint.id
                )));
            }
            stated
        };
        if let Some(orientation) = constraint.orientation.filter(|value| *value != 0) {
            option(
                &mut native_options,
                "orientation",
                NativeOption::Integer(Dimension::Literal(i64::from(orientation))),
            );
        }
        if let Some(value) = stated.angle_at_point {
            option(
                &mut native_options,
                "value",
                NativeOption::Angle(Dimension::Literal(value)),
            );
        }
        if let Some(metadata) = constraint.metadata.clone().and_then(NonBlankString::new) {
            option(
                &mut native_options,
                "metadata",
                NativeOption::Text(Dimension::Literal(metadata)),
            );
        }
        let mut source_settings = NativeOptions::new();
        for (key, value) in [
            ("visible", constraint.visible),
            ("virtual_space", constraint.virtual_space),
        ] {
            if let Some(value) = value {
                option(
                    &mut source_settings,
                    key,
                    NativeOption::Bool(Dimension::Literal(value)),
                );
            }
        }
        for (key, value) in [
            ("label_distance", constraint.label_distance),
            ("label_position", constraint.label_position),
        ] {
            if let Some(value) = value {
                option(
                    &mut source_settings,
                    key,
                    NativeOption::Real(Dimension::Literal(value)),
                );
            }
        }
        out.constraints.push(SketchConstraint {
            id: constraint.id.clone(),
            sketch: record.id.clone(),
            relation: stated.relation,
            name: if stated.bound {
                None
            } else {
                constraint.name.clone()
            },
            active: constraint.active.map(Dimension::Literal),
            native_options,
            source_settings,
            native_ref: constraint.native_ref.clone().and_then(native_record_id),
        });
        if let Some((id, relation)) = stated.ends {
            out.constraints.push(SketchConstraint {
                id,
                sketch: record.id.clone(),
                relation,
                name: None,
                active: constraint.active.map(Dimension::Literal),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: constraint.native_ref.clone().and_then(native_record_id),
            });
        }
    }
    let object = record.native_ref.as_deref();
    let mut source_settings = NativeOptions::new();
    let mut placed = attachment(
        scope,
        targets,
        &Attached {
            feature: &feature.id,
            object,
            label: format!("sketch {}", record.id),
            sketch: true,
            frame: record.frame.clone(),
        },
        &mut source_settings,
        losses,
    );
    leading_offset(&mut placed, targets);
    if placed.inputs.is_empty() && placed.after.is_empty() && placed.resolved.is_none() {
        placed.inputs.push(ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(Selection {
                at: unlinked,
                picks: Picks::Unread,
                native: None,
            })),
            value: None,
            reversed: None,
        });
    }
    out.sketches.push(Sketch {
        loops: Vec::new(),
        id: record.id.clone(),
        owner: feature.id.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(placed)),
        origin: None,
        solve: SketchSolve {
            state: object
                .and_then(|object| scope.source.property(object, "FullyConstrained"))
                .and_then(stored_bool)
                .map(|full| {
                    if full {
                        SolveState::Full
                    } else {
                        SolveState::NotFull
                    }
                }),
            status: object.map_or(EvaluationStatus::Current, |object| {
                scope.source.status(object)
            }),
        },
        native_options: NativeOptions::new(),
        source_settings,
        native_ref: record.native_ref.clone().and_then(native_record_id),
    });
    Ok(())
}

/// Whether `id` is one of the entities the decoder adds for the sketch's
/// own axes and origin, which are `Frame` operands (§6.1).
fn builtin(id: &SketchEntityId) -> bool {
    [
        ":reference-horizontal-axis",
        ":reference-vertical-axis",
        ":reference-root-point",
    ]
    .iter()
    .any(|suffix| id.as_str().ends_with(suffix))
}

/// The roles that the active, unnamed internal alignments of a sketch give
/// their helpers (`states_role`).
fn roles(constraints: &[StoredConstraint]) -> BTreeMap<SketchEntityId, Vec<EntityRole<Planar>>> {
    let mut roles = BTreeMap::<_, Vec<_>>::new();
    for constraint in constraints
        .iter()
        .filter(|constraint| states_role(constraint))
    {
        let Some(alignment) = &constraint.alignment else {
            continue;
        };
        roles
            .entry(alignment.helper.clone())
            .or_default()
            .push(EntityRole {
                of: alignment.parent.clone(),
                role: alignment.role.clone(),
            });
    }
    roles
}

/// Whether the entity role of an internal alignment states it: an active,
/// unnamed one. A deactivated or named one is a relation, which keeps its
/// state and its name (`alignment_relation`).
fn states_role(constraint: &StoredConstraint) -> bool {
    constraint.alignment.is_some()
        && constraint.active != Some(false)
        && constraint.name.as_deref().is_none_or(str::is_empty)
}

/// A deactivated or named internal alignment as the relation
/// `fcstd:internal_alignment` of its helper and its parent, with the
/// `InternalAlignmentType` name and the pole or knot index in
/// `native_options`.
fn alignment_relation(alignment: &StoredAlignment, native_options: &mut NativeOptions) -> Stated {
    if let Some(name) = NonBlankString::new(alignment.name.to_owned()) {
        option(
            native_options,
            "alignment",
            NativeOption::Text(Dimension::Literal(name)),
        );
    }
    if let Some(index) = alignment.index {
        option(
            native_options,
            "alignment_index",
            NativeOption::Integer(Dimension::Literal(i64::from(index))),
        );
    }
    Stated {
        relation: SketchRelation::Native {
            kind: cadmpeg_core::nonblank_literal!("fcstd:internal_alignment"),
            operands: vec![
                Operand::Entity(alignment.helper.clone()),
                Operand::Entity(alignment.parent.clone()),
            ],
            values: Vec::new(),
        },
        native: false,
        bound: false,
        unplaced: false,
        angle_at_point: None,
        ends: None,
    }
}

/// The end points of the line whose length or coordinate extent `stored`
/// measures: `FreeCAD` measures between them (`Sketch.cpp`).
fn ends_measured(
    stored: &StoredConstraint,
    entities: &HashMap<&SketchEntityId, &ReadEntity>,
) -> Vec<SketchLocus> {
    let [operand] = stored.operands.as_slice() else {
        return Vec::new();
    };
    match (&stored.code, &operand.target) {
        (Some(6..=8), OperandTarget::Locus(SketchLocus::Entity(id)))
            if entities
                .get(id)
                .is_some_and(|entity| matches!(entity.planar, Some(PlanarCurve::Line { .. }))) =>
        {
            vec![SketchLocus::Start(id.clone()), SketchLocus::End(id.clone())]
        }
        _ => Vec::new(),
    }
}

/// The entities of one sketch and the points its constraints name.
struct View<'a> {
    entities: BTreeMap<&'a SketchEntityId, &'a ReadEntity>,
    minted: BTreeSet<SketchEntityId>,
    points: &'a CurvePoints,
    roles: &'a BTreeMap<SketchEntityId, Vec<EntityRole<Planar>>>,
}

impl View<'_> {
    fn curve(&self, id: &SketchEntityId) -> Option<&PlanarCurve> {
        self.entities
            .get(id)
            .and_then(|entity| entity.planar.as_ref())
    }

    fn is_line(&self, id: &SketchEntityId) -> bool {
        matches!(self.curve(id), Some(PlanarCurve::Line { .. }))
    }

    fn is_arc(&self, id: &SketchEntityId) -> bool {
        matches!(self.curve(id), Some(PlanarCurve::Arc { .. }))
    }

    fn is_point(&self, id: &SketchEntityId) -> bool {
        self.minted.contains(id) || matches!(self.curve(id), Some(PlanarCurve::Point(_)))
    }

    fn has_role(&self, id: &SketchEntityId, role: impl Fn(&DefiningRole) -> bool) -> bool {
        self.roles
            .get(id)
            .is_some_and(|roles| roles.iter().any(|held| role(&held.role)))
    }

    /// The operand that `operand` names: an axis or the origin, an entity,
    /// or the point entity at a curve's start, end, or center.
    fn operand(&self, operand: &StoredOperand) -> Option<Operand<Planar>> {
        match &operand.target {
            OperandTarget::Frame(entity) => Some(Operand::Frame(*entity)),
            OperandTarget::Locus(SketchLocus::Entity(id)) => Some(Operand::Entity(id.clone())),
            OperandTarget::Locus(locus) => self.points.operand(locus),
            OperandTarget::Unresolved(_) => None,
        }
    }

    /// The point entity that `operand` names.
    fn point(&self, operand: &StoredOperand) -> Option<SketchEntityId> {
        match self.operand(operand)? {
            Operand::Entity(id) if self.is_point(&id) => Some(id),
            _ => None,
        }
    }

    /// The point entity at the start or the end of the line `line`.
    fn end(&self, line: &SketchEntityId, end: bool) -> Option<Operand<Planar>> {
        self.points.operand(&if end {
            SketchLocus::End(line.clone())
        } else {
            SketchLocus::Start(line.clone())
        })
    }

    /// Whether `operand` names a point on a curve that stores no position
    /// there.
    fn unplaced(&self, operand: &StoredOperand) -> bool {
        match &operand.target {
            OperandTarget::Locus(
                locus @ (SketchLocus::Start(_) | SketchLocus::End(_) | SketchLocus::Center(_)),
            ) => self.points.operand(locus).is_none(),
            _ => false,
        }
    }

    /// Whether `stored` names the center position of a parabola.
    fn names_vertex(&self, stored: &StoredConstraint) -> bool {
        stored.operands.iter().any(|operand| {
            matches!(
                &operand.target,
                OperandTarget::Locus(SketchLocus::Center(id))
                    if matches!(self.curve(id), Some(PlanarCurve::Parabola { .. }))
            )
        })
    }
}

/// The curve that `operand` names or lies on.
fn curve_of(operand: &StoredOperand) -> Option<Operand<Planar>> {
    match &operand.target {
        OperandTarget::Frame(entity) => Some(Operand::Frame(*entity)),
        OperandTarget::Locus(
            SketchLocus::Entity(id)
            | SketchLocus::Start(id)
            | SketchLocus::End(id)
            | SketchLocus::Center(id),
        ) => Some(Operand::Entity(id.clone())),
        OperandTarget::Unresolved(_) => None,
    }
}

/// A constraint's relation and what stating it cost.
struct Stated {
    relation: SketchRelation<Planar>,
    /// The relation is `Native` where §6.1 types the constraint's kind.
    native: bool,
    /// The relation's dimension binds the constraint's design parameter.
    bound: bool,
    /// The relation states a curve for a point whose position is not
    /// stored.
    unplaced: bool,
    /// The angle a pointwise tangency or perpendicularity stores.
    angle_at_point: Option<Angle>,
    /// A second relation that the constraint states, with its id: the ends
    /// that a perpendicularity at two ends makes one point.
    ends: Option<(SketchConstraintId, SketchRelation<Planar>)>,
}

/// The quantity of the value of a constraint of type `code`.
fn quantity(code: i64) -> Option<Quantity> {
    match code {
        6..=8 | 11 | 18 => Some(Quantity::LENGTH),
        9 => Some(Quantity::ANGLE),
        16 | 19 => Some(Quantity::REAL),
        _ => None,
    }
}

/// The relation that states the stored constraint `stored` (§6.1).
fn relation(view: &View<'_>, stored: &StoredConstraint, at: &Anchor) -> Stated {
    let value = stored
        .code
        .and_then(quantity)
        .zip(stored.parameter.as_ref());
    // A pointwise tangency or perpendicularity stores the angle at its
    // point, which the solver keeps.
    let at_point = stored
        .value
        .and_then(Angle::new)
        .filter(|angle| angle.get() != 0.0);
    let at_ends = perpendicular::at_ends(view, stored).and_then(|at_ends| {
        let id = SketchConstraintId::mint(format!("{}:ends", stored.id.as_str())).ok()?;
        Some((at_ends, id))
    });
    if let Some((at_ends, id)) = at_ends {
        return Stated {
            relation: at_ends.curves,
            native: false,
            bound: false,
            unplaced: false,
            angle_at_point: at_point,
            ends: Some((id, at_ends.ends)),
        };
    }
    let typed = stored.code.and_then(|code| {
        typed(
            view,
            code,
            stored,
            value.map(|(_, parameter)| parameter),
            at_point,
        )
    });
    if let Some((relation, angle_at_point)) = typed {
        return Stated {
            relation,
            native: false,
            bound: value.is_some(),
            unplaced: false,
            angle_at_point,
            ends: None,
        };
    }
    let kind = crate::design::constraint_kind_name(stored);
    let mut values = Vec::new();
    match value {
        Some((quantity, parameter)) => values.push(bound_scalar(quantity, parameter)),
        None if matches!(stored.code, Some(5 | 10)) => {
            values.extend(at_point.map(|angle| ScalarDimension::Angle(Dimension::Literal(angle))));
        }
        None => {}
    }
    let projected = stored
        .operands
        .iter()
        .map(|operand| {
            view.operand(operand)
                .or_else(|| curve_of(operand))
                .unwrap_or_else(|| {
                    let text = match operand.target {
                        OperandTarget::Unresolved(geo) => {
                            format!("GeoId {geo}, PointPos {}", operand.position)
                        }
                        _ => "geometry".to_owned(),
                    };
                    model_operand(at, text)
                })
        })
        .collect::<Vec<_>>();
    Stated {
        relation: SketchRelation::Native {
            kind: cadmpeg_core::nonblank_literal!("fcstd:{}", kind),
            operands: projected,
            values,
        },
        native: !matches!(stored.code, Some(0 | 16 | 20 | 21)),
        bound: value.is_some(),
        unplaced: stored.operands.iter().any(|operand| view.unplaced(operand)),
        angle_at_point: None,
        ends: None,
    }
}

/// The dimension of `quantity` that binds `parameter`.
fn bound_scalar(quantity: Quantity, parameter: &ParameterId) -> ScalarDimension {
    match quantity {
        Quantity::ANGLE => ScalarDimension::Angle(Dimension::Parameter(parameter.clone())),
        Quantity::REAL => ScalarDimension::Ratio(Dimension::Parameter(parameter.clone())),
        _ => ScalarDimension::Length(Dimension::Parameter(parameter.clone())),
    }
}

/// The dimension that binds `parameter`.
fn bind<T>(parameter: Option<&ParameterId>) -> Option<Dimension<T>> {
    parameter.cloned().map(Dimension::Parameter)
}

/// The typed relation of a constraint of type `code` whose value
/// `parameter` holds, and the angle a pointwise form stores, where §6.1
/// types the form `Sketch.cpp` reads.
fn typed(
    view: &View<'_>,
    code: i64,
    stored: &StoredConstraint,
    parameter: Option<&ParameterId>,
    at_point: Option<Angle>,
) -> Option<(SketchRelation<Planar>, Option<Angle>)> {
    let operands = stored.operands.as_slice();
    let at = |index: usize| {
        operands
            .get(index)
            .and_then(|operand| view.operand(operand))
    };
    let curve = |index: usize| operands.get(index).and_then(curve_of);
    let entity = |index: usize| match curve(index)? {
        Operand::Entity(id) => Some(id),
        Operand::Frame(_) | Operand::Model(_) => None,
    };
    let positions = operands
        .iter()
        .map(|operand| operand.position)
        .collect::<Vec<_>>();
    let relation = match (code, positions.as_slice()) {
        (1, [_, _]) => SketchRelation::Coincident {
            a: at(0)?,
            b: at(1)?,
        },
        (2, [_]) => SketchRelation::Horizontal { a: at(0)?, b: None },
        (2, [_, _]) => SketchRelation::Horizontal {
            a: at(0)?,
            b: Some(at(1)?),
        },
        (3, [_]) => SketchRelation::Vertical { a: at(0)?, b: None },
        (3, [_, _]) => SketchRelation::Vertical {
            a: at(0)?,
            b: Some(at(1)?),
        },
        (4, [0, 0]) => SketchRelation::Parallel {
            a: at(0)?,
            b: at(1)?,
        },
        (10, [0, 0]) => SketchRelation::Perpendicular {
            a: at(0)?,
            b: at(1)?,
        },
        (5, [0, 0]) => SketchRelation::Tangent {
            a: at(0)?,
            b: at(1)?,
            contact: None,
        },
        (5, [first, second, ..]) => {
            if operands
                .iter()
                .filter_map(|operand| view.point(operand))
                .any(|point| view.has_role(&point, |role| matches!(role, DefiningRole::Knot(_))))
            {
                return None;
            }
            let contact = match operands {
                [_, _, via] => Contact::Via(view.point(via)?),
                [a, b] if *first != 0 && *second != 0 => {
                    Contact::Ends([view.point(a)?, view.point(b)?])
                }
                [a, _] if *first != 0 => Contact::Via(view.point(a)?),
                [_, b] => Contact::Via(view.point(b)?),
                _ => return None,
            };
            return Some((
                SketchRelation::Tangent {
                    a: curve(0)?,
                    b: curve(1)?,
                    contact: Some(contact),
                },
                at_point,
            ));
        }
        (6, [0]) => {
            let id = entity(0)?;
            let length = bind(parameter)?;
            if view.is_line(&id) {
                SketchRelation::Distance {
                    a: view.end(&id, false)?,
                    b: view.end(&id, true)?,
                    along: Some(DistanceAxis::Aligned),
                    doubled: None,
                    value: length,
                }
            } else if view.is_arc(&id) {
                SketchRelation::Length {
                    of: vec![id],
                    value: length,
                }
            } else {
                return None;
            }
        }
        (6, [_, second]) => SketchRelation::Distance {
            a: at(0)?,
            b: at(1)?,
            along: (*second != 0).then_some(DistanceAxis::Aligned),
            doubled: None,
            value: bind(parameter)?,
        },
        (7 | 8, [_] | [_, _]) => {
            let (a, b) = match operands {
                [only] => match view.operand(only)? {
                    Operand::Entity(id) if view.is_line(&id) => {
                        (view.end(&id, false)?, view.end(&id, true)?)
                    }
                    Operand::Entity(id) if view.is_point(&id) => {
                        (Operand::Frame(PrincipalEntity::Origin), Operand::Entity(id))
                    }
                    _ => return None,
                },
                _ => (at(0)?, at(1)?),
            };
            SketchRelation::Distance {
                a,
                b,
                along: Some(if code == 7 {
                    DistanceAxis::Horizontal
                } else {
                    DistanceAxis::Vertical
                }),
                doubled: None,
                value: bind(parameter)?,
            }
        }
        (9, [_]) => {
            let id = entity(0)?;
            let angle = bind(parameter)?;
            if view.is_line(&id) {
                SketchRelation::Angle {
                    between: AngleOperands::Between([
                        Operand::Frame(PrincipalEntity::XAxis),
                        Operand::Entity(id),
                    ]),
                    sector: Some(directed(false)),
                    value: angle,
                }
            } else if view.is_arc(&id) {
                SketchRelation::Angle {
                    between: AngleOperands::Sweep(id),
                    sector: None,
                    value: angle,
                }
            } else {
                return None;
            }
        }
        (9, [first, second]) => SketchRelation::Angle {
            between: AngleOperands::Between([curve(0)?, curve(1)?]),
            sector: Some(directed(*second != 0 && ((*first == 2) != (*second == 2)))),
            value: bind(parameter)?,
        },
        (11 | 18, [0]) => SketchRelation::Radial {
            of: entity(0)?,
            measure: if code == 11 {
                RadialMeasure::Radius
            } else {
                RadialMeasure::Diameter
            },
            value: bind(parameter)?,
        },
        (12, [_, _]) => SketchRelation::Equal {
            members: vec![at(0)?, at(1)?],
        },
        (13, [_, _]) => SketchRelation::Coincident {
            a: at(0)?,
            b: at(1)?,
        },
        (14, [_, _, _]) => {
            let about = at(2)?;
            let supported = match &about {
                Operand::Entity(id) => view.is_line(id) || view.is_point(id),
                Operand::Frame(_) => true,
                Operand::Model(_) => false,
            };
            if !supported {
                return None;
            }
            SketchRelation::Symmetric {
                a: at(0)?,
                b: at(1)?,
                about,
            }
        }
        (17, [_]) => SketchRelation::Fixed { of: at(0)? },
        (19, [0]) => {
            let pole = entity(0)?;
            if !view.has_role(&pole, |role| matches!(role, DefiningRole::Pole(_))) {
                return None;
            }
            SketchRelation::Weight {
                pole,
                value: bind(parameter)?,
            }
        }
        _ => return None,
    };
    if matches!(&relation, SketchRelation::Coincident { a, b } if a == b) {
        return None;
    }
    Some((relation, None))
}

/// The directed angle `FreeCAD` measures between two directions:
/// counterclockwise from the first to the second, the second reversed where
/// `reversed` is true.
fn directed(reversed: bool) -> AngleSector {
    AngleSector::Directed {
        second_reversed: reversed,
        clockwise: false,
    }
}

/// The definition and construction flag of the decoded entity `entity`.
fn definition(
    scope: &Scope<'_>,
    entity: &ReadEntity,
    anchor: &Anchor,
    sources: &BTreeMap<&SketchEntityId, (OrderedSelection, Option<u32>)>,
    losses: &mut Vec<LossNote>,
) -> (EntityDefinition<Planar>, Option<bool>) {
    let curve = entity.planar.clone();
    if let Some(stored) = scope.stored.externals.get(&entity.id) {
        if stored.link.is_none() {
            losses.push(FreecadLossCode::DesignSketchSourceUnread.note(format!(
                "external geometry {} stores no link to its source; its source is unread",
                entity.id
            )));
        }
        let (source, piece) = sources.get(&entity.id).cloned().unwrap_or_else(|| {
            (
                Selection {
                    at: anchor.clone(),
                    picks: Picks::Unread,
                    native: None,
                },
                None,
            )
        });
        let link = stored.flags.map(|flags| {
            if flags & EXTERNAL_GEOMETRY_MISSING_FLAG != 0 {
                LinkState::Broken
            } else if flags & EXTERNAL_GEOMETRY_FROZEN_FLAG != 0 {
                LinkState::Locked
            } else {
                LinkState::Current
            }
        });
        let construction = stored
            .flags
            .is_none_or(|flags| flags & EXTERNAL_GEOMETRY_DEFINING_FLAG == 0);
        if curve.is_none() && matches!(source.picks, Picks::Unread) {
            losses.push(FreecadLossCode::DesignSketchEntityNative.note(format!(
                "external geometry {} stores no curve and has an unread source; it states its native kind",
                entity.id
            )));
            return (
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(entity.kind())),
                    solved: None,
                },
                Some(construction),
            );
        }
        return (
            EntityDefinition::Defined {
                form: Box::new(EntityForm::Derived(Box::new(Derivation {
                    mode: DerivationMode::Project,
                    source,
                    piece,
                    link,
                }))),
                solved: curve,
            },
            Some(construction),
        );
    }
    let definition = curve.map_or_else(
        || {
            losses.push(FreecadLossCode::DesignSketchEntityNative.note(format!(
                "sketch entity {} has no planar curve; it states its native kind",
                entity.id
            )));
            EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(entity.kind())),
                solved: None,
            }
        },
        EntityDefinition::Free,
    );
    (definition, Some(entity.construction))
}

/// The source selection of each external geometry of a sketch, and its
/// `piece` among the external geometries that link one source (§6.1,
/// Derived entities).
fn sources<'e>(
    scope: &Scope<'_>,
    targets: &Targets,
    holder: &FeatureId,
    entities: &[&'e ReadEntity],
    losses: &mut Vec<LossNote>,
) -> BTreeMap<&'e SketchEntityId, (OrderedSelection, Option<u32>)> {
    let mut by_link = BTreeMap::<&(String, Vec<String>), Vec<&SketchEntityId>>::new();
    for entity in entities {
        if let Some(link) = scope
            .stored
            .externals
            .get(&entity.id)
            .and_then(|stored| stored.link.as_ref())
        {
            by_link.entry(link).or_default().push(&entity.id);
        }
    }
    let mut out = BTreeMap::new();
    for (link, members) in by_link {
        let links = std::slice::from_ref(link);
        let selection = match picks(targets, holder, links, Reading::Shape) {
            Some(selection) => selection,
            None => {
                let native = native_source(scope, links, &unlinked(targets, holder));
                losses.push(FreecadLossCode::DesignSketchSourceUnread.note(format!(
                    "external geometry {} links an object that no design pick restates in a state the sketch reads; {}",
                    members
                        .iter()
                        .map(|member| member.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    if native.is_some() {
                        "its source is the native pick of the link"
                    } else {
                        "its source is unread"
                    }
                )));
                let Some(native) = native else {
                    continue;
                };
                native
            }
        };
        let shared = members.len() > 1;
        for (index, member) in members.into_iter().enumerate() {
            let piece = shared.then(|| u32::try_from(index).ok()).flatten();
            out.insert(member, (selection.clone(), piece));
        }
    }
    out
}

/// The selection of `links`, objects no design pick restates: a `Native`
/// pick of each subelement, or of the object, by its `FreeCAD` subelement
/// path `Object.Subelement` (§5.8). `None` where the document holds no such
/// object.
fn native_source(
    scope: &Scope<'_>,
    links: &[(String, Vec<String>)],
    at: &Anchor,
) -> Option<OrderedSelection> {
    let mut paths = Vec::new();
    for (object, subelements) in links {
        let name = scope
            .by_object
            .get(object.as_str())
            .map_or(object, |record| record.name());
        let subelements = subelements
            .iter()
            .filter(|sub| !sub.is_empty())
            .collect::<Vec<_>>();
        if subelements.is_empty() {
            paths.push(name.clone());
        }
        paths.extend(subelements.iter().map(|sub| format!("{name}.{sub}")));
    }
    let picked = paths
        .into_iter()
        .map(|path| {
            Some(pick(
                PickTarget::Native { within: None },
                Some(NativeName {
                    codec: cadmpeg_core::codec_id!("fcstd"),
                    value: NativeNameValue::Text(NonBlankString::new(path)?),
                }),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    Selection::named(at.clone(), picked).ok()
}

/// How a link reads the object it names.
#[derive(Clone, Copy)]
enum Reading {
    /// One principal plane of the object's placement: `FreeCAD`'s `ObjectXY`,
    /// `ObjectXZ`, and `ObjectYZ` modes, and the plane of `ParallelPlane`.
    Frame(PrincipalEntity),
    /// The plane the object's shape lies in: `FlatFace`.
    Plane,
    /// The object's shape.
    Shape,
}

/// The selection of the sketch `holder` of the objects and subelements
/// `links` name, in order, as `reading` reads each (`pick_link`), at the
/// anchor its picks need (`anchor`). `None` where one has no pick.
fn picks(
    targets: &Targets,
    holder: &FeatureId,
    links: &[(String, Vec<String>)],
    reading: Reading,
) -> Option<OrderedSelection> {
    let mut picked = Vec::new();
    for (object, subelements) in links {
        let subelements = subelements
            .iter()
            .filter(|sub| !sub.is_empty())
            .collect::<Vec<_>>();
        if subelements.is_empty() {
            picked.push(pick_link(targets, object, None, reading)?);
        }
        for sub in subelements {
            picked.push(pick_link(targets, object, Some(sub), reading)?);
        }
    }
    Selection::named(anchor(targets, holder, links)?, picked).ok()
}

/// The pick of the object `object`, or of its subelement `sub`, as `reading`
/// reads it: an origin entity as `Principal`, a sketch as the sketch, or as
/// a principal plane of its frame where `reading` reads a plane, a datum
/// feature as `Datum`, another feature as its result, and a subelement by
/// its native name. A frame reading picks the XY plane of an origin plane
/// and of a datum plane, which is the plane itself, and a plane of a
/// sketch's frame. `None` where the link names an object that no design
/// record restates, a feature that places occurrences, which has no result
/// of its own (§5.3), or one that `reading` has no pick of.
fn pick_link(
    targets: &Targets,
    object: &str,
    sub: Option<&String>,
    reading: Reading,
) -> Option<Picked> {
    if let Some(origin) = targets.origins.get(object) {
        let plane = matches!(
            origin,
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane
                    | PrincipalEntity::XzPlane
                    | PrincipalEntity::YzPlane,
                ..
            }
        );
        return match reading {
            _ if sub.is_some() => None,
            Reading::Frame(entity) if entity != PrincipalEntity::XyPlane || !plane => None,
            _ => Some(pick(origin.clone(), None)),
        };
    }
    let (feature, datum) = targets.features.get(object)?;
    if targets.placing.contains(feature) {
        return None;
    }
    if let Some(sub) = sub {
        if matches!(reading, Reading::Frame(_)) {
            return None;
        }
        return Some(pick(
            PickTarget::Native {
                within: Some(NativeOwner::Feature(feature.clone())),
            },
            Some(NativeName {
                codec: cadmpeg_core::codec_id!("fcstd"),
                value: NativeNameValue::Text(NonBlankString::new(sub.clone())?),
            }),
        ));
    }
    let target = if let Some(sketch) = targets.sketches.get(object) {
        match reading {
            Reading::Frame(entity) => PickTarget::SketchFrame {
                sketch: sketch.clone(),
                entity,
            },
            Reading::Plane => PickTarget::SketchFrame {
                sketch: sketch.clone(),
                entity: PrincipalEntity::XyPlane,
            },
            Reading::Shape => PickTarget::Sketch(sketch.clone()),
        }
    } else if *datum {
        if matches!(reading, Reading::Frame(entity) if entity != PrincipalEntity::XyPlane || !targets.planes.contains(object))
        {
            return None;
        }
        PickTarget::Datum {
            feature: feature.clone(),
            part: None,
        }
    } else {
        if matches!(reading, Reading::Frame(_)) {
            return None;
        }
        PickTarget::FeatureResult(feature.clone())
    };
    Some(pick(target, None))
}

pub(super) fn pick(target: PickTarget, native: Option<NativeName>) -> Picked {
    Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// The origin planes, axes, and point of each `App::Origin` of the
/// document, as `Principal` picks (§6.2, Origin features): of the Body
/// whose `Origin` it is, else of the definition.
fn origins(scope: &Scope<'_>) -> HashMap<String, PickTarget> {
    let mut owners = HashMap::new();
    for (body, container) in &scope.bodies {
        if let Some(origin) = scope.source.property(body, "Origin").and_then(|property| {
            property
                .links()
                .iter()
                .flatten()
                .find_map(LinkTarget::object)
        }) {
            owners.insert(origin, container);
        }
    }
    let mut out = HashMap::new();
    for origin in scope
        .objects
        .iter()
        .filter(|object| object.type_name == "App::Origin")
    {
        let container = owners.get(origin.id().as_str()).copied().cloned();
        let Some(features) = scope.source.property(origin.id(), "OriginFeatures") else {
            continue;
        };
        for object in features
            .links()
            .iter()
            .flatten()
            .filter_map(LinkTarget::object)
        {
            let role = scope
                .source
                .property(object, "Role")
                .and_then(stored_text)
                .unwrap_or(object);
            let entity = [
                ("XY_Plane", PrincipalEntity::XyPlane),
                ("XZ_Plane", PrincipalEntity::XzPlane),
                ("YZ_Plane", PrincipalEntity::YzPlane),
                ("X_Axis", PrincipalEntity::XAxis),
                ("Y_Axis", PrincipalEntity::YAxis),
                ("Z_Axis", PrincipalEntity::ZAxis),
                ("Origin", PrincipalEntity::Origin),
            ]
            .into_iter()
            .find_map(|(name, entity)| role.starts_with(name).then_some(entity));
            if let Some(entity) = entity {
                out.insert(
                    object.to_owned(),
                    PickTarget::Principal {
                        entity,
                        container: container.clone(),
                    },
                );
            }
        }
    }
    out
}

/// The anchor for a selection of `holder` that picks the objects `links`
/// name (§5.8). `FreeCAD` recomputes each reader after its linked objects.
/// A solid feature is read in the state after it; a sketch or datum has its
/// own geometry. A root Group member reads a sole Group result after that
/// feature, otherwise current geometry. A Body member reads an earlier
/// stateless member at Input and a stateful member after that member; a
/// feature of another Body or a Group result is read after that feature.
///
/// Returns `None` when no state holds all picks without holding the reader:
/// for example, a later member of the same Body, an unbuilt stateful member
/// read from the Group, or picks requiring incompatible containers.
pub(super) fn anchor(
    targets: &Targets,
    holder: &FeatureId,
    links: &[(String, Vec<String>)],
) -> Option<Anchor> {
    let mut linked = links
        .iter()
        .filter_map(|(object, _)| targets.features.get(object).map(|(feature, _)| feature))
        .filter(|feature| *feature != holder && !targets.placing.contains(*feature))
        .collect::<Vec<_>>();
    linked.sort();
    linked.dedup();
    let stateful = |feature: &FeatureId| !targets.stateless.contains(feature);
    let grouped_result =
        |feature: &FeatureId| targets.grouped.contains(feature) && stateful(feature);
    if targets.grouped.contains(holder) {
        if linked
            .iter()
            .any(|feature| targets.unbuilt.contains(*feature) && stateful(feature))
        {
            return None;
        }
        return match linked.as_slice() {
            [only] if grouped_result(only) => Some(Anchor::Pinned(Position::After(
                Member::Feature((*only).clone()),
            ))),
            several if several.iter().any(|feature| grouped_result(feature)) => None,
            _ => Some(Anchor::Current),
        };
    }
    let Some((home, at)) = targets.order.get(holder) else {
        return Some(Anchor::Input);
    };
    // Each feature read after itself, with its ordered container (`None`
    // for the `Group`) and its index there; and the index of the last
    // stateless feature of the holder's Body, read at its input.
    let mut after = Vec::new();
    let mut entering = None;
    for feature in linked {
        match targets.order.get(feature) {
            Some((container, index)) if container == home && index > at => return None,
            Some((container, index)) if container == home && !stateful(feature) => {
                entering = entering.max(Some(*index));
            }
            Some((container, index)) => after.push((feature, Some(container), *index)),
            None if grouped_result(feature) => after.push((feature, None, 0)),
            None => return None,
        }
    }
    let Some(&(_, container, _)) = after.first() else {
        return Some(Anchor::Input);
    };
    if after.iter().any(|(_, within, _)| *within != container) {
        return None;
    }
    let (latest, _, last) = after.iter().max_by_key(|(_, _, index)| *index)?;
    // A member of the `Group` is its own result, which holds no other
    // feature; the state after a feature of another Body holds no feature
    // of the holder's Body; the state after a feature of the holder's Body
    // holds each feature before it.
    let holds = match container {
        None => after.len() == 1 && entering.is_none(),
        Some(container) if container == home => entering.is_none_or(|index| index < *last),
        Some(_) => entering.is_none(),
    };
    holds.then(|| Anchor::Pinned(Position::After(Member::Feature((*latest).clone()))))
}

/// Whether no current state holds what a selection of `holder` picks where it
/// picks `feature`. `current` holds the features whose own result is in the
/// current state, which holds each feature that one of them depends on.
pub(super) fn is_outside_current(
    targets: &Targets,
    current: &BTreeSet<FeatureId>,
    holder: &FeatureId,
    feature: &FeatureId,
) -> bool {
    let holds = |feature: &FeatureId| {
        current.contains(feature)
            || (targets.order.contains_key(feature) && !targets.unbuilt.contains(feature))
    };
    !current.is_empty() && !holds(holder) && !holds(feature) && !targets.stateless.contains(feature)
}

/// The own result of `feature`, where it is a member of the root `Group` that
/// has one.
pub(super) fn own_result(targets: &Targets, feature: &FeatureId) -> Option<Anchor> {
    (targets.grouped.contains(feature)
        && !targets.placing.contains(feature)
        && !targets.stateless.contains(feature))
    .then(|| Anchor::Pinned(Position::After(Member::Feature(feature.clone()))))
}

/// The anchor of a selection of the sketch `holder` that picks no feature:
/// the current geometry for a member of the root `Group`, else the state
/// entering it.
fn unlinked(targets: &Targets, holder: &FeatureId) -> Anchor {
    if targets.grouped.contains(holder) {
        Anchor::Current
    } else {
        Anchor::Input
    }
}

/// The links of the support of `object`, one per subelement, as
/// `FreeCAD` reads each subelement of a link as one reference.
fn support_links(scope: &Scope<'_>, object: &str) -> Vec<(String, Vec<String>)> {
    crate::attachment::SUPPORT_NAMES
        .iter()
        .find_map(|name| scope.source.property(object, name))
        .map(|support| {
            support
                .links()
                .iter()
                .flatten()
                .filter_map(|link| {
                    let object = link.object()?;
                    let subelements = link
                        .subelements()
                        .iter()
                        .filter(|sub| !sub.is_empty())
                        .map(|sub| (object.to_owned(), vec![sub.clone()]))
                        .collect::<Vec<_>>();
                    Some(if subelements.is_empty() {
                        vec![(object.to_owned(), Vec::new())]
                    } else {
                        subelements
                    })
                })
                .flatten()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

impl Targets {
    /// Whether `target` is a plane: of an origin, of the frame of a sketch, or
    /// a datum plane.
    pub(super) fn is_plane(&self, target: &PickTarget) -> bool {
        match target {
            PickTarget::Principal { entity, .. } | PickTarget::SketchFrame { entity, .. } => {
                matches!(
                    entity,
                    PrincipalEntity::XyPlane | PrincipalEntity::XzPlane | PrincipalEntity::YzPlane
                )
            }
            PickTarget::Datum {
                feature,
                part: None,
            } => self.plane_features.contains(feature),
            _ => false,
        }
    }
}

/// An object that its attachment places.
pub(super) struct Attached<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) object: Option<&'a str>,
    /// What a loss calls the object.
    pub(super) label: String,
    pub(super) sketch: bool,
    /// The frame the object stores.
    pub(super) frame: Option<FrameValue>,
}

impl Attached<'_> {
    /// The code of a loss that a sketch charges as `sketch`.
    fn code(&self, sketch: FreecadLossCode) -> FreecadLossCode {
        if self.sketch {
            sketch
        } else {
            FreecadLossCode::FeatureOperandNotTransferred
        }
    }

    /// The word a loss uses for the object.
    fn noun(&self) -> &'static str {
        if self.sketch {
            "sketch"
        } else {
            "feature"
        }
    }
}

/// Whether an attachment mode and a support place `object`.
pub(super) fn is_attached(scope: &Scope<'_>, object: &str) -> bool {
    attachment_mode(scope, object).is_some() && !support_links(scope, object).is_empty()
}

fn attachment_mode<'a>(scope: &Scope<'a>, object: &str) -> Option<&'a str> {
    scope
        .source
        .property(object, "MapMode")
        .and_then(crate::attachment::map_mode_name)
        .filter(|mode| *mode != "Deactivated")
}

/// The frame of an attached object (§6.1 Placement): no input where its
/// attachment is off, else the inputs of its support in the
/// attachment mode (`support`), then `MapReversed` and the
/// `AttachmentOffset` steps (§5.9). An attachment mode with no support is
/// the source setting `fcstd:MapMode`, as `FreeCAD` places the
/// object by its placement whatever the mode.
pub(super) fn attachment(
    scope: &Scope<'_>,
    targets: &Targets,
    attached: &Attached<'_>,
    settings: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) -> Construction<kinds::Frame> {
    let mut construction = Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: attached.frame.clone(),
        resolved_in: BTreeMap::new(),
    };
    let Some(object) = attached.object else {
        return construction;
    };
    let property = |name| scope.source.property(object, name);
    let links = support_links(scope, object);
    let Some(mode) = attachment_mode(scope, object) else {
        return construction;
    };
    if links.is_empty() {
        if let Some(mode) = NonBlankString::new(mode.to_owned()) {
            option(
                settings,
                "MapMode",
                NativeOption::Text(Dimension::Literal(mode)),
            );
        }
        return construction;
    }
    construction.inputs = support(scope, targets, attached, &links, mode, losses);
    let reversed = property("MapReversed").and_then(stored_bool);
    let mut source_settings = NativeOptions::new();
    match (mode, reversed) {
        ("MidPoint", Some(reversed)) => option(
            &mut source_settings,
            "MapReversed",
            NativeOption::Bool(Dimension::Literal(reversed)),
        ),
        ("MidPoint" | "Translate", _) => {}
        (_, Some(true)) => construction
            .after
            .push(PostStep::Flip(Dimension::Literal(true))),
        _ => {}
    }
    let offset = property("AttachmentOffset");
    match offset.map(crate::placement::placement_matrix_unreported) {
        Some(Some(matrix)) if mode == "Translate" => {
            if matrix.transform() != Transform::identity() {
                losses.push(attached.code(FreecadLossCode::DesignSketchOffsetUnstated).note(format!(
                    "{} offsets its Translate attachment along axes the decoder does not state; its resolved frame holds the offset",
                    attached.label
                )));
            }
        }
        Some(Some(matrix)) => {
            let bindings = offset_bindings(scope, attached, object, offset, losses);
            construction
                .after
                .extend(offset_steps(matrix.rows(), &bindings));
        }
        Some(None) => losses.push(attached.code(FreecadLossCode::DesignSketchOffsetUnstated).note(format!(
            "{} stores an AttachmentOffset the decoder cannot read; its resolved frame holds the offset",
            attached.label
        ))),
        None => {}
    }
    construction.mode = NonBlankString::new(mode.to_owned()).map(|method| SourceMode {
        codec: cadmpeg_core::codec_id!("fcstd"),
        method: NativeNameValue::Text(method),
        native_options: NativeOptions::new(),
        source_settings,
    });
    construction
}

/// States a leading translation along Z as an `Offset` from the one plane
/// that the whole is `Coincident` with: §5.9 gives the two one spelling. The
/// decode records a digest of the design it states, so it states that spelling.
pub(super) fn leading_offset<K: ConstructionKind>(
    construction: &mut Construction<K>,
    targets: &Targets,
) {
    let Some(PostStep::Translate {
        axis: FrameAxis::Z,
        distance,
    }) = construction.after.first()
    else {
        return;
    };
    let distance = distance.clone();
    let mut coincident = construction.inputs.iter_mut().filter(|input| {
        matches!(
            input.role,
            Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            })
        )
    });
    let (Some(input), None) = (coincident.next(), coincident.next()) else {
        return;
    };
    let planar = matches!(
        &input.reference,
        Some(InputReference::Picks(Selection {
            picks: Picks::Named(picks),
            ..
        })) if matches!(picks.as_slice(), [one] if targets.is_plane(&one.target))
    );
    if !planar {
        return;
    }
    input.role = Some(InputRole {
        subject: Subject::Whole,
        relation: Relation::Offset,
    });
    input.value = Some(ScalarDimension::Length(distance));
    construction.after.remove(0);
}

/// The inputs that attach an object to the references `links` in the
/// attachment mode `mode` (§6.1 Placement; `Part/App/Attacher.cpp`):
/// - `ObjectXY`, `ObjectXZ`, `ObjectYZ`: a `Whole` `Coincident` input that
///   picks that plane of the reference's placement;
/// - `FlatFace`: a `Whole` `Coincident` input that picks the reference's
///   plane;
/// - `Translate` and `ThreePointsPlane`: a `Whole` `Coincident` input for
///   each reference, which the plane passes through;
/// - `ParallelPlane`: a `Whole` `Parallel` input that picks the XY plane of
///   the first reference's placement, and a `Whole` `Coincident` input that
///   picks the vertex;
/// - `Folding`: a `Whole` `Fold` input that picks the four edges;
/// - `NormalToEdge` and `TangentPlane`: the inputs that the stored geometry
///   and the stored frame prove (`attached_geometry::roles`). A reference
///   with no design pick is a native pick there and keeps its role.
///
/// Every other mode, and a reference these readings have no pick of, is one
/// input with no role that picks each reference's shape (§5.9, Unread
/// roles). A reference that no design pick restates in a state the sketch
/// reads (`anchor`) makes the support one input with no role whose
/// selection is the native pick of each reference (`native_source`).
fn support(
    scope: &Scope<'_>,
    targets: &Targets,
    attached: &Attached<'_>,
    links: &[(String, Vec<String>)],
    mode: &str,
    losses: &mut Vec<LossNote>,
) -> Vec<ConstructionInput> {
    let feature = attached.feature;
    let read = |link: &(String, Vec<String>), reading| {
        picks(targets, feature, std::slice::from_ref(link), reading)
    };
    let input = |role, selection| ConstructionInput {
        role,
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: None,
    };
    let whole = |relation, selection| {
        input(
            Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            selection,
        )
    };
    let unproven = if attached_geometry::needs_geometry(mode) {
        match attached_geometry::roles(scope, attached, links, mode)
            .and_then(|roles| proven_inputs(scope, targets, attached, links, roles, losses))
        {
            Ok(inputs) => return inputs,
            Err(reason) => Some(reason),
        }
    } else {
        None
    };
    // A reference with no design pick in a state the sketch reads makes the
    // support the native pick of each reference.
    let native = |losses: &mut Vec<LossNote>| {
        let native = native_source(scope, links, &unlinked(targets, feature));
        losses.push(
            attached
                .code(FreecadLossCode::DesignSketchSupportUnread)
                .note(format!(
            "{} is attached to an object that no design pick restates in a state the {} reads; {}{}",
            attached.label,
            attached.noun(),
            if native.is_some() {
                "its support is the native pick of each reference"
            } else {
                "its support is unread"
            },
            unproven.map_or_else(String::new, |reason| {
                format!(", with no role in mode {mode} because {reason}")
            })
        )),
        );
        vec![input(
            None,
            native.unwrap_or_else(|| Selection {
                at: unlinked(targets, feature),
                picks: Picks::Unread,
                native: None,
            }),
        )]
    };
    let Some(shapes) = links
        .iter()
        .map(|link| read(link, Reading::Shape))
        .collect::<Option<Vec<_>>>()
    else {
        return native(losses);
    };
    let typed =
        match (mode, links) {
            ("ObjectXY" | "ObjectXZ" | "ObjectYZ", [link]) => {
                let entity = match mode {
                    "ObjectXZ" => PrincipalEntity::XzPlane,
                    "ObjectYZ" => PrincipalEntity::YzPlane,
                    _ => PrincipalEntity::XyPlane,
                };
                read(link, Reading::Frame(entity))
                    .map(|selection| vec![whole(Relation::Coincident, selection)])
            }
            ("FlatFace", [link]) => read(link, Reading::Plane)
                .map(|selection| vec![whole(Relation::Coincident, selection)]),
            ("Translate", [_]) | ("ThreePointsPlane", [_, _] | [_, _, _]) => Some(
                shapes
                    .iter()
                    .map(|selection| whole(Relation::Coincident, selection.clone()))
                    .collect(),
            ),
            ("ParallelPlane", [plane, _]) => read(plane, Reading::Frame(PrincipalEntity::XyPlane))
                .map(|selection| {
                    vec![
                        whole(Relation::Parallel, selection),
                        whole(Relation::Coincident, shapes[1].clone()),
                    ]
                }),
            ("Folding", [_, _, _, _]) => picks(targets, feature, links, Reading::Shape)
                .map(|selection| vec![whole(Relation::Fold, selection)]),
            _ => None,
        };
    if let Some(typed) = typed {
        return typed;
    }
    let Some(selection) = picks(targets, feature, links, Reading::Shape) else {
        return native(losses);
    };
    losses.push(attached.code(FreecadLossCode::DesignSketchSupportUnread).note(match unproven {
        Some(reason) => format!(
            "{} is attached in mode {mode}, whose input roles are not proven because {reason}; its support input has no role",
            attached.label
        ),
        None => format!(
            "{} is attached in mode {mode}, which no input role of its references states; its support input has no role",
            attached.label
        ),
    }));
    vec![input(None, selection)]
}

/// The inputs of the proven `roles` of the references `links`. A reference
/// with no design pick in a state the object reads is its native pick, which
/// is charged.
fn proven_inputs(
    scope: &Scope<'_>,
    targets: &Targets,
    attached: &Attached<'_>,
    links: &[(String, Vec<String>)],
    roles: Vec<attached_geometry::ProvenRole>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ConstructionInput>, &'static str> {
    let at = unlinked(targets, attached.feature);
    let mut unpicked = Vec::new();
    let mut selections = Vec::new();
    for link in links {
        let one = std::slice::from_ref(link);
        let selection = match picks(targets, attached.feature, one, Reading::Shape) {
            Some(selection) => selection,
            None => {
                let name = scope
                    .by_object
                    .get(link.0.as_str())
                    .map_or(&link.0, |record| record.name());
                unpicked.push(format!("{name}.{}", link.1.join(".")));
                native_source(scope, one, &at).ok_or("a reference has no name")?
            }
        };
        selections.push(selection);
    }
    let inputs = roles
        .into_iter()
        .map(|role| {
            let selection = selections
                .get(role.reference)
                .ok_or("a role has no reference")?;
            Ok(ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: role.relation,
                }),
                reference: Some(InputReference::Picks(selection.clone())),
                value: role.value,
                reversed: role.reversed,
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    if !unpicked.is_empty() {
        losses.push(
            attached
                .code(FreecadLossCode::DesignSketchSupportUnread)
                .note(format!(
                    "{} is attached to {}, which no design pick restates in a state the {} reads; the input of that reference has its role and a native pick",
                    attached.label,
                    unpicked.join(", "),
                    attached.noun()
                )),
        );
    }
    Ok(inputs)
}

/// The parameters that bind the components of a sketch's `AttachmentOffset`
/// (§5.9 After).
#[derive(Debug, Default)]
struct OffsetBindings {
    /// The translations along X, Y, and Z.
    base: [Option<ParameterId>; 3],
    /// The rotations about Z (yaw), Y (pitch), and X (roll).
    rotation: [Option<ParameterId>; 3],
    /// The rotation is one about the axis whose rotation `rotation` binds:
    /// a bound `Rotation.Angle` about X, Y, or Z.
    about_axis: bool,
}

/// The parameter that binds each component of the `AttachmentOffset`
/// `offset` of the attached object `object`: `Base.x`, `.y`, and
/// `.z` bind the translations, `Rotation.Yaw`, `.Pitch`, and `.Roll` the
/// rotations, and `Rotation.Angle` the rotation about the axis the property
/// stores where that axis is X, Y, or Z and no other rotation component is
/// bound. Every other bound component stays a literal, charged.
fn offset_bindings(
    scope: &Scope<'_>,
    attached: &Attached<'_>,
    object: &str,
    offset: Option<&PropertyRecord>,
    losses: &mut Vec<LossNote>,
) -> OffsetBindings {
    let paths = scope
        .source
        .property(object, "ExpressionEngine")
        .map(|engine| {
            engine
                .values()
                .iter()
                .filter(|value| value.tag == "Expression")
                .filter_map(|value| {
                    let path = value.attributes.get("path")?;
                    let component = path.strip_prefix(".AttachmentOffset")?;
                    (component.is_empty() || component.starts_with('.')).then(|| {
                        (
                            path.as_str(),
                            component.trim_start_matches('.'),
                            value.attributes.get("expression").map(String::as_str),
                        )
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let parameter = |path: &str| {
        let name = format!("AttachmentOffset.{path}");
        scope
            .parameters
            .get(&(attached.feature, name.as_str()))
            .map(|parameter| parameter.id.clone())
    };
    let mut bindings = OffsetBindings::default();
    let mut unbound = Vec::new();
    let rotations = paths
        .iter()
        .map(|(_, component, _)| *component)
        .filter(|component| component.starts_with("Rotation"))
        .collect::<Vec<_>>();
    let euler = rotations.iter().all(|component| {
        matches!(
            *component,
            "Rotation.Yaw" | "Rotation.Pitch" | "Rotation.Roll"
        )
    });
    let axis = match rotations.as_slice() {
        ["Rotation.Angle"] => offset
            .and_then(crate::placement::placement_axis_angle)
            .and_then(|(axis, _)| match axis {
                [0.0, 0.0, 1.0] => Some(0),
                [0.0, 1.0, 0.0] => Some(1),
                [1.0, 0.0, 0.0] => Some(2),
                _ => None,
            }),
        _ => None,
    };
    for (path, component, expression) in &paths {
        let slot = match *component {
            "Base.x" => Some(&mut bindings.base[0]),
            "Base.y" => Some(&mut bindings.base[1]),
            "Base.z" => Some(&mut bindings.base[2]),
            "Rotation.Yaw" if euler => Some(&mut bindings.rotation[0]),
            "Rotation.Pitch" if euler => Some(&mut bindings.rotation[1]),
            "Rotation.Roll" if euler => Some(&mut bindings.rotation[2]),
            "Rotation.Angle" => axis.map(|axis| &mut bindings.rotation[axis]),
            _ => None,
        };
        // The parameter of a component that no step states keeps the
        // expression; the charge names the text of one with no parameter.
        match (slot, parameter(component)) {
            (Some(slot), Some(parameter)) => *slot = Some(parameter),
            (None, Some(parameter)) => unbound.push(format!("{path} (parameter {parameter})")),
            (_, None) => unbound.push(match expression {
                Some(expression) => format!("{path} = {expression}"),
                None => (*path).to_owned(),
            }),
        }
    }
    bindings.about_axis = axis.is_some() && bindings.rotation.iter().any(Option::is_some);
    if !unbound.is_empty() {
        losses.push(attached.code(FreecadLossCode::DesignSketchOffsetUnbound).note(format!(
            "{} binds AttachmentOffset {} by an expression that no offset step states; each step holds its stored value",
            attached.label,
            unbound.join(", ")
        )));
    }
    bindings
}

/// The steps of a `FreeCAD` `AttachmentOffset` whose matrix rows are `rows`
/// and whose components `bindings` binds: `Translate` along X, Y, and Z,
/// then `Rotate` about Z (yaw), Y (pitch), and X (roll), each the
/// parameter that binds it or the stored value, a zero value left out where
/// no step of its kind is bound (§5.9).
fn offset_steps(rows: [[f64; 4]; 4], bindings: &OffsetBindings) -> Vec<PostStep> {
    let mut steps = Vec::new();
    let translated = bindings.base.iter().any(Option::is_some);
    for ((axis, distance), parameter) in [
        (FrameAxis::X, rows[0][3]),
        (FrameAxis::Y, rows[1][3]),
        (FrameAxis::Z, rows[2][3]),
    ]
    .into_iter()
    .zip(&bindings.base)
    {
        let distance = match parameter {
            Some(parameter) => Some(Dimension::Parameter(parameter.clone())),
            None => Length::new(distance)
                .filter(|_| translated || distance != 0.0)
                .map(Dimension::Literal),
        };
        if let Some(distance) = distance {
            steps.push(PostStep::Translate { axis, distance });
        }
    }
    let rotated = bindings.rotation.iter().any(Option::is_some);
    let (yaw, pitch, roll) = if bindings.about_axis {
        (0.0, 0.0, 0.0)
    } else {
        crate::placement::yaw_pitch_roll(rows)
    };
    for ((axis, angle), parameter) in [
        (FrameAxis::Z, yaw),
        (FrameAxis::Y, pitch),
        (FrameAxis::X, roll),
    ]
    .into_iter()
    .zip(&bindings.rotation)
    {
        let angle = match parameter {
            Some(parameter) => Some(Dimension::Parameter(parameter.clone())),
            None => Angle::new(angle)
                .filter(|_| rotated || angle != 0.0)
                .map(Dimension::Literal),
        };
        if let Some(angle) = angle {
            steps.push(PostStep::Rotate { axis, angle });
        }
    }
    steps
}

/// The value of an `App::PropertyBool`.
pub(super) fn stored_bool(property: &PropertyRecord) -> Option<bool> {
    match property.values() {
        [value] if value.tag == "Bool" => crate::native::parse_bool(value.attributes.get("value")?),
        _ => None,
    }
}

/// The value of an `App::PropertyString`.
fn stored_text(property: &PropertyRecord) -> Option<&str> {
    match property.values() {
        [value] if value.tag == "String" => value.attributes.get("value").map(String::as_str),
        _ => None,
    }
}

/// Insert `value` under the `fcstd` key `key`.
fn option(options: &mut NativeOptions, key: &str, value: NativeOption) {
    if let Some(key) = CodecName::new(&cadmpeg_core::codec_id!("fcstd"), key) {
        options.insert(key, value);
    }
}

/// A `Model` operand anchored at `at` whose one pick names `text`.
fn model_operand(at: &Anchor, text: String) -> Operand<Planar> {
    let pick = NonBlankString::new(text).map(|text| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_core::codec_id!("fcstd"),
            value: NativeNameValue::Text(text),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    });
    Operand::Model(Box::new(Selection {
        at: at.clone(),
        picks: pick
            .and_then(|pick| Members::new(vec![pick]).ok())
            .map_or(Picks::Unread, Picks::Named),
        native: None,
    }))
}

/// The points at the start, end, or center of a curve that the constraints
/// of one sketch name: the point entity there, else a point minted for the
/// locus. A `FreeCAD` sketch stores no separate point records.
struct CurvePoints {
    by_locus: HashMap<SketchLocus, usize>,
    points: Vec<HeldPoint>,
}

struct HeldPoint {
    locus: SketchLocus,
    entity: SketchEntityId,
    position: FinitePoint2,
    minted: bool,
    role: DefiningRole,
}

impl CurvePoints {
    /// The points of `loci` on `entities`. An `Entity` locus names its
    /// entity and mints no point. The decode session's resource refusal
    /// ends a NURBS evaluation.
    fn of(
        ctx: &DecodeContext<'_>,
        loci: &[SketchLocus],
        entities: &HashMap<&SketchEntityId, &ReadEntity>,
    ) -> Result<Self, ResourceLimit> {
        let mut by_locus = HashMap::new();
        let mut points = Vec::<HeldPoint>::new();
        for locus in loci {
            let Some(role) = point_role(locus) else {
                continue;
            };
            if by_locus.contains_key(locus) {
                continue;
            }
            let Some(held) = hold(ctx, locus, role, entities)? else {
                continue;
            };
            by_locus.insert(locus.clone(), points.len());
            points.push(held);
        }
        Ok(Self { by_locus, points })
    }

    /// The point entity that `locus` names.
    fn operand(&self, locus: &SketchLocus) -> Option<Operand<Planar>> {
        self.points
            .get(*self.by_locus.get(locus)?)
            .map(|point| Operand::Entity(point.entity.clone()))
    }

    /// The minted point entities of the sketch `sketch`.
    fn entities(&self, sketch: &SketchId) -> Vec<SketchEntity<Planar>> {
        self.points
            .iter()
            .filter(|point| point.minted)
            .map(|point| SketchEntity {
                id: point.entity.clone(),
                sketch: sketch.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(point.position)),
                roles: vec![EntityRole {
                    of: locus_curve(&point.locus).clone(),
                    role: point.role.clone(),
                }],
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: None,
            })
            .collect()
    }
}

/// The role of the point `locus` names, where it names a start, an end, or
/// a center.
fn point_role(locus: &SketchLocus) -> Option<DefiningRole> {
    match locus {
        SketchLocus::Start(_) => Some(DefiningRole::Start),
        SketchLocus::End(_) => Some(DefiningRole::End),
        SketchLocus::Center(_) => Some(DefiningRole::Center),
        SketchLocus::Entity(_) => None,
    }
}

/// The curve a locus lies on.
fn locus_curve(locus: &SketchLocus) -> &SketchEntityId {
    match locus {
        SketchLocus::Entity(id)
        | SketchLocus::Start(id)
        | SketchLocus::End(id)
        | SketchLocus::Center(id) => id,
    }
}

/// The point `locus` names: the point entity when the curve is a point,
/// else a point minted at the closed-form position, where the curve has a
/// point there and no entity holds the minted id.
fn hold(
    ctx: &DecodeContext<'_>,
    locus: &SketchLocus,
    role: DefiningRole,
    entities: &HashMap<&SketchEntityId, &ReadEntity>,
) -> Result<Option<HeldPoint>, ResourceLimit> {
    let curve_id = locus_curve(locus);
    let Some(curve_entity) = entities.get(curve_id) else {
        return Ok(None);
    };
    if let Some(PlanarCurve::Point(position)) = curve_entity.planar.as_ref() {
        return Ok(Some(HeldPoint {
            locus: locus.clone(),
            entity: curve_id.clone(),
            position: *position,
            minted: false,
            role,
        }));
    }
    let Some(position) = point_on(ctx, curve_entity.planar.as_ref(), locus)? else {
        return Ok(None);
    };
    let name = match role {
        DefiningRole::Start => "start",
        DefiningRole::End => "end",
        DefiningRole::Center => "center",
        _ => return Ok(None),
    };
    // A parabola has no center: its center position is its vertex.
    let vertex = matches!(role, DefiningRole::Center)
        && matches!(curve_entity.planar, Some(PlanarCurve::Parabola { .. }));
    let role = if vertex {
        DefiningRole::Native(cadmpeg_core::nonblank_literal!("fcstd:parabola_vertex"))
    } else {
        role
    };
    let entity = SketchEntityId::mint(format!("{}:{}", curve_id.as_str(), name))
        .ok()
        .filter(|id| !entities.contains_key(id));
    Ok(entity.map(|entity| HeldPoint {
        locus: locus.clone(),
        entity,
        position,
        minted: true,
        role,
    }))
}

/// The position of the point `locus` names on `curve`.
fn point_on(
    ctx: &DecodeContext<'_>,
    curve: Option<&PlanarCurve>,
    locus: &SketchLocus,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let Some(curve) = curve else {
        return Ok(None);
    };
    match curve {
        PlanarCurve::Nurbs(curve) => nurbs_end(ctx, curve, locus),
        _ => Ok(closed_form_position(curve, locus)),
    }
}

/// The point of a NURBS curve at the end of its knot domain that `locus`
/// names.
fn nurbs_end(
    ctx: &DecodeContext<'_>,
    curve: &PcurveNurbs,
    locus: &SketchLocus,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let poles = curve.pole_rows();
    let knots = curve.knots().as_slice();
    let Some(parameter) =
        cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(curve.degree(), knots, poles.count())
            .and_then(|domain| locus_parameter(locus, domain.endpoints()))
    else {
        return Ok(None);
    };
    let points = poles.raw_points();
    let weights = poles.weights();
    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
        ctx,
        curve.degree(),
        knots,
        &points,
        weights.as_deref(),
        parameter,
    ))
}

/// The parameter of the end of a curve that `locus` names, of the curve
/// whose parameter range is `[start, end]`.
fn locus_parameter(locus: &SketchLocus, [start, end]: [f64; 2]) -> Option<f64> {
    match locus {
        SketchLocus::Start(_) => Some(start),
        SketchLocus::End(_) => Some(end),
        SketchLocus::Entity(_) | SketchLocus::Center(_) => None,
    }
}

/// The position of the point `locus` names on `curve`, a curve whose points
/// have a closed form. The major-axis direction stores `[cos, sin]` of the
/// axis angle.
fn closed_form_position(curve: &PlanarCurve, locus: &SketchLocus) -> Option<FinitePoint2> {
    let at = |origin: &FinitePoint2, [x, y]: [f64; 2]| {
        FinitePoint2::new(Point2 {
            u: origin.u + x,
            v: origin.v + y,
        })
    };
    let rotated = |axis: UnitVector2, [x, y]: [f64; 2]| {
        let [cos, sin] = axis.get();
        [x * cos - y * sin, x * sin + y * cos]
    };
    match (curve, locus) {
        (PlanarCurve::Line { start, .. }, SketchLocus::Start(_)) => Some(*start),
        (PlanarCurve::Line { end, .. }, SketchLocus::End(_)) => Some(*end),
        (
            PlanarCurve::Circle { center, .. }
            | PlanarCurve::Arc { center, .. }
            | PlanarCurve::Ellipse { center, .. }
            | PlanarCurve::Hyperbola { center, .. },
            SketchLocus::Center(_),
        ) => Some(*center),
        (PlanarCurve::Parabola { vertex, .. }, SketchLocus::Center(_)) => Some(*vertex),
        (
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            },
            _,
        ) => {
            let (sin, cos) = locus_parameter(locus, [start.get(), end.get()])?.portable_sin_cos();
            at(center, [radius.get() * cos, radius.get() * sin])
        }
        (
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range: Some([start, end]),
            },
            _,
        ) => {
            let (sin, cos) = locus_parameter(locus, [start.get(), end.get()])?.portable_sin_cos();
            at(
                center,
                rotated(*major, [radii[0].get() * cos, radii[1].get() * sin]),
            )
        }
        (
            PlanarCurve::Hyperbola {
                center,
                major,
                radii,
                range: Some([start, end]),
            },
            _,
        ) => {
            let parameter = locus_parameter(locus, [start.get(), end.get()])?;
            at(
                center,
                rotated(
                    *major,
                    [
                        radii[0].get() * parameter.portable_cosh(),
                        radii[1].get() * parameter.portable_sinh(),
                    ],
                ),
            )
        }
        (
            PlanarCurve::Parabola {
                vertex,
                axis,
                focal,
                range: Some([start, end]),
            },
            _,
        ) => {
            let y = locus_parameter(locus, [start.get(), end.get()])?;
            at(vertex, rotated(*axis, [y * y / (4.0 * focal.get()), y]))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

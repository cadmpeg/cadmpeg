// SPDX-License-Identifier: Apache-2.0
//! The kinds a construction input's reference holds (§5.9, What a relation
//! reads; part 10 "Constructions"). §5.9 tabulates what each relation reads
//! and the kinds of reference that cannot supply it, and what each `Built`
//! kind and each pick target supplies. A `Built` construction fits as a pick
//! of its kind would. A pick whose target does not state its kind (a body, a
//! feature, a feature result, a sketch) and a `Native` pick fit every
//! relation. The measuring origin, the second pick of an `AtParameter` or
//! `Coordinates` reference, is a point, and a `Fold` input picks four
//! straight edges.
//!
//! This module checks each `Built` reference and each pick whose target
//! states its kind against the §5.9 table (except the first pick of
//! `Coordinates`, which `constructions.rs` checks), that the measuring
//! origin may be a point, and that each pick of a `Fold` reference may be a
//! straight edge.

use cadmpeg_ir::design::construction::{InputReference, Kind, Relation};
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{DatumPart, PickTarget, Picked, PrincipalEntity};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Ruled;

use super::constructions::{datum_element, DatumFeature};
use super::index::DesignIndex;
use super::ops::picks;
use super::sketch_shape::EntityShape;

pub(super) fn check_input(
    index: &DesignIndex<'_>,
    relation: &Relation,
    reference: Option<&InputReference>,
    error: &mut dyn FnMut(Ruled<'_>),
) {
    match reference {
        Some(InputReference::Built(built)) => {
            let kind = built.view().kind();
            if !built_fits(relation, kind) {
                error(cadmpeg_ir::rule!("design.nested-construction-reference-input-does-not", 
                    "a nested {} construction is the reference of a {relation:?} input, which does not take one",
                    kind.name()
                ));
            }
        }
        Some(InputReference::Picks(selection)) => {
            let Some(picks) = picks::named(selection) else {
                return;
            };
            match relation {
                Relation::AtParameter => {
                    if let Some(first) = picks.first() {
                        if !pick_fits(index, relation, first) {
                            error(cadmpeg_ir::rule!("design.atparameter-reference-picks-target-cannot-supply", 
                                "an AtParameter reference picks a target that cannot supply what it reads"
                            ));
                        }
                    }
                    if let [_, origin] = picks {
                        if !may_be_point(index, origin) {
                            error(cadmpeg_ir::rule!("design.measuring-origin-second-pick-reference-not", 
                                "the measuring origin, the second pick of a {relation:?} reference, is not a point"
                            ));
                        }
                    }
                }
                Relation::Coordinates => {
                    if let [_, origin] = picks {
                        if !may_be_point(index, origin) {
                            error(cadmpeg_ir::rule!("design.measuring-origin-second-pick-reference-not", 
                                "the measuring origin, the second pick of a {relation:?} reference, is not a point"
                            ));
                        }
                    }
                }
                Relation::Fold => {
                    if picks.iter().any(|pick| !may_be_straight_edge(index, pick)) {
                        error(cadmpeg_ir::rule!(
                            "design.fold-reference-picks-something-other-straight",
                            "a Fold reference picks something other than a straight edge"
                        ));
                    }
                }
                _ => {
                    if picks.iter().any(|pick| !pick_fits(index, relation, pick)) {
                        error(cadmpeg_ir::rule!("design.reference-picks-target-cannot-supply-what", 
                            "a {relation:?} reference picks a target that cannot supply what it reads"
                        ));
                    }
                }
            }
        }
        None => {}
    }
}

/// Whether a nested construction of `kind` fits `relation` under the table
/// of §5.9. `Fold` is rejected separately by the single-pick rule on `Built`.
const fn built_fits(relation: &Relation, kind: Kind) -> bool {
    if matches!(relation, Relation::Fold) {
        return true;
    }
    let target = match kind {
        Kind::Point => TargetKind::Point,
        Kind::Axis => TargetKind::Axis,
        Kind::Plane => TargetKind::Plane,
        Kind::Frame => TargetKind::Frame,
        Kind::Curve => TargetKind::Curve,
        Kind::Direction => TargetKind::Direction,
    };
    target_kind_fits(relation, target)
}

/// The geometric kind a pick target states for the §5.9 relation table.
#[derive(Clone, Copy)]
enum TargetKind {
    Point,
    Axis,
    Plane,
    Frame,
    Curve,
    Surface,
    Direction,
}

impl TargetKind {
    const fn bit(self) -> u8 {
        match self {
            Self::Point => 1 << 0,
            Self::Axis => 1 << 1,
            Self::Plane => 1 << 2,
            Self::Frame => 1 << 3,
            Self::Curve => 1 << 4,
            Self::Surface => 1 << 5,
            Self::Direction => 1 << 6,
        }
    }

    const ALL: [Self; 6] = [
        Self::Point,
        Self::Axis,
        Self::Plane,
        Self::Frame,
        Self::Curve,
        Self::Surface,
    ];
}

#[derive(Clone, Copy)]
pub(super) struct KindSet(u8);

impl KindSet {
    const BODY: u8 = 1 << 7;
    pub(super) const EMPTY: Self = Self(0);
    const POINT: Self = Self(TargetKind::Point.bit());
    const AXIS: Self = Self(TargetKind::Axis.bit());
    const PLANE: Self = Self(TargetKind::Plane.bit());
    const FRAME: Self = Self(TargetKind::Frame.bit());
    const CURVE: Self = Self(TargetKind::Curve.bit());
    const SURFACE: Self = Self(TargetKind::Surface.bit());

    pub(super) const fn contains_body(self) -> bool {
        (self.0 & Self::BODY) != 0
    }

    const fn contains(self, kind: TargetKind) -> bool {
        (self.0 & kind.bit()) != 0
    }

    const fn of_target(kind: TargetKind) -> Self {
        Self(kind.bit())
    }
}

const fn principal_kind(entity: PrincipalEntity) -> TargetKind {
    use super::ops::picks::{is_line, is_plane, is_point, Class};
    let class = Class::Principal(entity);
    if is_point(class) {
        TargetKind::Point
    } else if is_line(class) {
        TargetKind::Axis
    } else if is_plane(class) {
        TargetKind::Plane
    } else {
        TargetKind::Frame
    }
}

const fn target_kind_fits(relation: &Relation, kind: TargetKind) -> bool {
    match relation {
        Relation::Coincident
        | Relation::Offset
        | Relation::Centroid
        | Relation::Radius
        | Relation::Limit => !matches!(kind, TargetKind::Direction),
        Relation::Midway | Relation::Projection | Relation::Native(_) => true,
        Relation::Parallel | Relation::Perpendicular | Relation::Angle => {
            !matches!(kind, TargetKind::Point)
        }
        Relation::Tangent | Relation::AtParameter => {
            !matches!(kind, TargetKind::Point | TargetKind::Direction)
        }
        Relation::Center | Relation::AxisOf | Relation::PrincipalNormal | Relation::Binormal => {
            matches!(kind, TargetKind::Curve | TargetKind::Surface)
        }
        Relation::Coordinates => matches!(kind, TargetKind::Frame),
        Relation::Fold => matches!(kind, TargetKind::Curve | TargetKind::Axis),
    }
}

/// The kinds `target` can name, or `None` when the target states none.
/// `PickTarget::Component` has no geometric kind (`Some(KindSet::EMPTY)`);
/// callers that admit a component for the relation table handle it directly.
pub(super) fn possible_kinds(
    index: Option<&DesignIndex<'_>>,
    target: &PickTarget,
) -> Option<KindSet> {
    match target {
        PickTarget::Entity(name) => {
            let kinds = name.kinds();
            if kinds.is_empty() {
                return None;
            }
            let mut set = KindSet::EMPTY;
            for kind in kinds {
                let class = super::ops::picks::Class::Name(kind);
                let bit = if super::ops::picks::is_body(class) {
                    KindSet::BODY
                } else if super::ops::picks::is_point(class) {
                    KindSet::POINT.0
                } else if super::ops::picks::is_line(class) {
                    KindSet::CURVE.0
                } else {
                    KindSet::SURFACE.0
                };
                set.0 |= bit;
            }
            Some(set)
        }
        PickTarget::SketchEntity(entity) => index.and_then(|index| {
            let shape = EntityShape::of(&index.sketch_entities.get(entity.as_str())?.definition);
            Some(KindSet::of_target(sketch_entity_kind(shape)?))
        }),
        PickTarget::SpatialSketchEntity(entity) => index.and_then(|index| {
            let shape = EntityShape::of(
                &index
                    .spatial_sketch_entities
                    .get(entity.as_str())?
                    .definition,
            );
            Some(KindSet::of_target(sketch_entity_kind(shape)?))
        }),
        PickTarget::Datum { feature, part } => match part {
            Some(DatumPart::Point(_)) => Some(KindSet::POINT),
            Some(DatumPart::Principal(entity)) => Some(KindSet::of_target(principal_kind(*entity))),
            None => match index.map(|index| datum_element(index, feature.as_str())) {
                Some(DatumFeature::Datum(DatumElement::Points(_))) => Some(KindSet::POINT),
                Some(DatumFeature::Datum(DatumElement::Axis(_))) => Some(KindSet::AXIS),
                Some(DatumFeature::Datum(DatumElement::Plane(_))) => Some(KindSet::PLANE),
                Some(DatumFeature::Datum(DatumElement::Frame(_))) => Some(KindSet::FRAME),
                Some(DatumFeature::Other) => Some(KindSet::EMPTY),
                Some(DatumFeature::Unstated) | None => None,
            },
        },
        PickTarget::SketchFrame { entity, .. } => Some(KindSet::of_target(principal_kind(*entity))),
        _ => match super::ops::picks::target_class(target) {
            super::ops::picks::Class::SketchRegion => Some(KindSet::SURFACE),
            super::ops::picks::Class::Principal(entity) => {
                Some(KindSet::of_target(principal_kind(entity)))
            }
            super::ops::picks::Class::Sketch | super::ops::picks::Class::Feature => {
                Some(KindSet(0x3f))
            }
            super::ops::picks::Class::Component => Some(KindSet::EMPTY),
            super::ops::picks::Class::FeatureResult
            | super::ops::picks::Class::ContainerResult
            | super::ops::picks::Class::Unknown
            | super::ops::picks::Class::Name(_)
            | super::ops::picks::Class::SketchEntity
            | super::ops::picks::Class::SpatialSketchEntity
            | super::ops::picks::Class::SketchFrame
            | super::ops::picks::Class::Datum => None,
        },
    }
}

/// Whether a pick fits `relation` under the table of §5.9. Targets whose
/// kind is not stated (a body, a feature, a feature result, a sketch, a
/// `Native` pick) fit every relation.
fn pick_fits(index: &DesignIndex<'_>, relation: &Relation, pick: &Picked) -> bool {
    if matches!(
        relation,
        Relation::Midway | Relation::Projection | Relation::Native(_)
    ) {
        return true;
    }
    if matches!(pick.target, PickTarget::Component) {
        return true;
    }
    if matches!(
        &pick.target,
        PickTarget::Datum {
            feature,
            part: None,
        } if matches!(datum_element(index, feature.as_str()), DatumFeature::Other)
    ) {
        return true;
    }
    match possible_kinds(Some(index), &pick.target) {
        None => true,
        Some(kinds) => {
            kinds.contains_body()
                || TargetKind::ALL
                    .into_iter()
                    .any(|kind| kinds.contains(kind) && target_kind_fits(relation, kind))
        }
    }
}

/// The kind a sketch entity states for the §5.9 table, or `None` where it
/// states none.
fn sketch_entity_kind(shape: EntityShape) -> Option<TargetKind> {
    Some(if shape.is_point()? {
        TargetKind::Point
    } else {
        TargetKind::Curve
    })
}

fn resolved_admits(pick: &Picked, admits: fn(&EntityRef) -> bool) -> bool {
    pick.resolved
        .as_ref()
        .is_none_or(|resolved| resolved.iter().all(admits))
}

struct TargetFit {
    kinds: KindSet,
    sketch_shape: fn(EntityShape) -> bool,
    resolved: fn(&EntityRef) -> bool,
}

const POINT_FIT: TargetFit = TargetFit {
    kinds: KindSet(KindSet::POINT.0 | KindSet::BODY),
    sketch_shape: EntityShape::may_be_point,
    resolved: |entity| matches!(entity, EntityRef::Vertex(_) | EntityRef::Body(_)),
};

const STRAIGHT_EDGE_FIT: TargetFit = TargetFit {
    kinds: KindSet(KindSet::CURVE.0 | KindSet::AXIS.0 | KindSet::BODY),
    sketch_shape: EntityShape::may_be_straight,
    resolved: |entity| {
        matches!(
            entity,
            EntityRef::Edge(_) | EntityRef::Curve(_) | EntityRef::Body(_)
        )
    },
};

fn may_fit(index: &DesignIndex<'_>, pick: &Picked, fit: &TargetFit) -> bool {
    let target = match &pick.target {
        PickTarget::SketchEntity(entity) => index
            .sketch_entities
            .get(entity.as_str())
            .is_none_or(|entity| (fit.sketch_shape)(EntityShape::of(&entity.definition))),
        PickTarget::SpatialSketchEntity(entity) => index
            .spatial_sketch_entities
            .get(entity.as_str())
            .is_none_or(|entity| (fit.sketch_shape)(EntityShape::of(&entity.definition))),
        _ => possible_kinds(Some(index), &pick.target)
            .is_none_or(|kinds| (kinds.0 & fit.kinds.0) != 0),
    };
    target && resolved_admits(pick, fit.resolved)
}

fn may_be_point(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    may_fit(index, pick, &POINT_FIT)
}

pub(super) fn may_be_straight_edge(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    may_fit(index, pick, &STRAIGHT_EDGE_FIT)
}

pub(super) fn collinear_points(points: &[Point3], tolerance: f64) -> Option<bool> {
    let (&first, rest) = points.split_first()?;
    let far = rest
        .iter()
        .copied()
        .max_by(|a, b| first.distance(*a).total_cmp(&first.distance(*b)))?;
    if first.distance(far) <= tolerance {
        return None;
    }
    let direction = far.vector_from(first).unit()?;
    Some(
        points
            .iter()
            .all(|point| point.vector_from(first).cross(direction).norm() <= tolerance),
    )
}

pub(super) fn curve_is_straight(geometry: &SolvedCurveGeometry, tolerance: f64) -> Option<bool> {
    let flat = geometry.flattened();
    match flat.as_deref().unwrap_or(geometry) {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let points: Vec<Point3> = nurbs
                .control_points()
                .into_iter()
                .map(cadmpeg_ir::scalar::FinitePoint3::get)
                .collect();
            collinear_points(&points, tolerance)
        }
        other => other.stated_line(),
    }
}

pub(super) fn curved(carrier: &SolvedCurveGeometry, tolerance: f64) -> bool {
    curve_is_straight(carrier, tolerance) == Some(false)
}

#[cfg(test)]
mod tests;

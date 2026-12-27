// SPDX-License-Identifier: Apache-2.0
//! The rules on constructions (§5.9, part 10 "Constructions").
//!
//! Each rule reads one construction, nested ones included, and the inputs
//! it states; an input whose role the decoder did not determine is kept and
//! checked against nothing. Where an input's reference is a rule selection
//! or an unread one, its pick count is not stated and is not checked.

use cadmpeg_ir::report::check::Ruled;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    AnyConstruction, ConstructionInput, ConstructionView, CurveValue, FrameValue, InputReference,
    Kind, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SpatialCurve};
use cadmpeg_ir::design::selection::{
    DatumPart, OrderedSelection, PickContext, PickTarget, Picked, Picks, PrincipalEntity,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::units::Tolerances;

use super::frames::values_frame;
use super::index::DesignIndex;
use super::sketch_shape::EntityShape;
use super::{Held, Holder};
use cadmpeg_ir::queries::design::MemberKey;

pub(super) fn check<'a>(index: &DesignIndex<'a>, held: &[Held<'a>], findings: &mut Vec<Finding>) {
    let tolerances = &index.records.ir.tolerances;
    let current = OnceCell::new();
    for record in held {
        let at = record.holder.record();
        for frame in &record.native_frames {
            if !frame.is_orthonormal(tolerances) {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.native-option-frame-orthonormal",
                        "a native option frame is not right-handed and orthonormal"
                    ),
                );
            }
        }
        let feature = record.holder.feature();
        let frame = |configuration: Option<&str>| match feature {
            Some(feature) => values_frame(&index.records, feature, configuration),
            None => Some(None),
        };
        let scope = match record.holder {
            Holder::Record { scope, .. } => scope.map(cadmpeg_ir::ids::ProductDefinitionId::as_str),
            Holder::Definition(_) | Holder::Owned { .. } => record
                .holder
                .feature()
                .and_then(|feature| index.scope_of(MemberKey::Feature(feature)))
                .map(cadmpeg_ir::ids::ProductDefinitionId::as_str),
        };
        for &construction in &record.constructions {
            check_construction(index, construction, scope, tolerances, at, findings);
            super::caches::constructions::check_construction(
                &index.records,
                construction,
                scope,
                &frame,
                &current,
                at,
                findings,
            );
        }
    }
    let mut placements = Vec::new();
    for feature in &index.records.ir.design.features {
        let at = feature.id.as_str();
        let primitive = match &feature.definition.operation {
            FeatureOperation::Primitive(primitive) => primitive.placement.as_ref(),
            _ => None,
        };
        placements.extend(
            feature
                .placement
                .as_deref()
                .into_iter()
                .chain(primitive)
                .map(|placement| (at, placement)),
        );
        if let FeatureOperation::Datum(datum) = &feature.definition.operation {
            check_datum_link(datum, at, findings);
        }
    }
    for container in &index.records.ir.design.containers {
        if let Container::Ordered {
            id,
            placement: Some(placement),
            ..
        } = container
        {
            placements.push((id.as_str(), &**placement));
        }
    }
    for (at, placement) in placements {
        if placement.inputs.is_empty()
            && placement.after.iter().all(literal_step)
            && placement
                .resolved
                .as_ref()
                .is_some_and(FrameValue::is_identity)
        {
            super::error(findings, at, cadmpeg_ir::rule!("design.placement-no-inputs-no-bound-step", "a placement with no inputs and no bound step resolves to the identity; it is absent"),
            );
        }
    }
    check_principal_datums(index, held, findings);
}

fn check_construction(
    index: &DesignIndex<'_>,
    construction: ConstructionView<'_>,
    scope: Option<&str>,
    tolerances: &Tolerances,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let kind = construction.kind();
    let mut error = |message: Ruled<'_>| super::error(findings, at, message);
    let inputs = construction.inputs();
    let after = construction.after();
    if inputs.is_empty() && after.is_empty() && !construction.has_resolved() {
        error(cadmpeg_ir::rule!(
            "design.construction-no-input-no-step-no",
            "a {} construction has no input, no step, and no resolved value",
            kind.name()
        ));
    }
    if construction.solution() == Some(0) {
        error(cadmpeg_ir::rule!(
            "design.construction-solution-0-counts-1",
            "a construction's solution is 0; it counts from 1"
        ));
    }
    for step in after {
        match step {
            PostStep::Flip(Dimension::Literal(false)) => {
                error(cadmpeg_ir::rule!(
                    "design.flip-step-literal-false-absent",
                    "a Flip step with a literal false is absent"
                ));
            }
            PostStep::AxisRotate { axis, .. }
                if axis
                    .iter()
                    .all(|component| matches!(component, Dimension::Literal(_))) =>
            {
                error(cadmpeg_ir::rule!(
                    "design.axisrotate-step-binds-no-axis-component",
                    "an AxisRotate step binds no axis component; it is a Fixed and a Rotate"
                ));
            }
            _ => {}
        }
    }
    let resolved_in = construction.resolved_in();
    if inputs.is_empty() && after.is_empty() && !resolved_in.is_empty() {
        error(cadmpeg_ir::rule!(
            "design.construction-no-inputs-no-steps-resolved",
            "a construction with no inputs and no steps has resolved_in values"
        ));
    }
    if let Some(scope) = scope {
        let active = index
            .records
            .scopes
            .get(scope)
            .and_then(|record| record.active_configuration.as_ref());
        for configuration in resolved_in {
            let records = &index.records;
            let other = records
                .configurations
                .get(configuration.as_str())
                .is_some_and(|record| {
                    record.scope.as_str() == scope
                        || (records.configurations.len() < records.ir.design.configurations.len()
                            && records
                                .scope_configurations
                                .get(scope)
                                .is_some_and(|group| {
                                    group.iter().any(|record| record.id == *configuration)
                                }))
                });
            if !other || active == Some(configuration) {
                error(cadmpeg_ir::rule!("design.resolved-names-not-configuration-construction-scope", 
                        "resolved_in names {}, which is not a configuration of the construction's scope other than its active one",
                        configuration.as_str()
                    ),
                );
            }
        }
    }
    for input in inputs {
        if input.reference.is_none() && input.value.is_none() {
            error(cadmpeg_ir::rule!(
                "design.construction-input-neither-reference-nor-value",
                "a {} construction has an input with neither a reference nor a value",
                kind.name()
            ));
        }
        let Some(role) = &input.role else {
            continue;
        };
        let (subject, relation) = (role.subject, &role.relation);
        if !subject_admitted(kind, subject) {
            error(cadmpeg_ir::rule!(
                "design.construction-subject",
                "a {} construction has a {subject:?} subject",
                kind.name()
            ));
        }
        if subject == Subject::ZAxis
            && matches!(
                relation,
                Relation::Parallel | Relation::Perpendicular | Relation::Tangent
            )
        {
            error(cadmpeg_ir::rule!(
                "design.zaxis-subject-carries-relation-whole-carries",
                "a ZAxis subject carries a {relation:?} relation; the whole carries it"
            ));
        }
        if !value_admitted(
            kind,
            subject,
            relation,
            input.value.as_ref(),
            input.reference.is_some(),
        ) {
            error(cadmpeg_ir::rule!(
                "design.input-construction-value-does-not-take",
                "a {relation:?} input of a {} construction has a value it does not take",
                kind.name()
            ));
        }
        if let Some(ScalarDimension::PlaneEquation { a, b, c, .. }) = &input.value {
            let zero = |value: &Dimension<cadmpeg_ir::scalar::FiniteReal>| matches!(value, Dimension::Literal(value) if value.get() == 0.0);
            if zero(a) && zero(b) && zero(c) {
                error(cadmpeg_ir::rule!(
                    "design.planeequation-literal-b-c-all-zero",
                    "a PlaneEquation's literal a, b, and c are all zero"
                ));
            }
        }
        if matches!(relation, Relation::Radius | Relation::Limit) && kind != Kind::Curve {
            error(cadmpeg_ir::rule!(
                "design.input-occurs-construction",
                "a {relation:?} input occurs on a {} construction",
                kind.name()
            ));
        }
        if matches!(relation, Relation::Fold)
            && (!matches!(kind, Kind::Plane | Kind::Frame) || subject != Subject::Whole)
        {
            error(cadmpeg_ir::rule!(
                "design.fold-input-not-whole-plane-frame",
                "a Fold input is not the Whole of a plane or frame"
            ));
        }
        if input.reversed.is_some() && !reversible(construction, subject, relation) {
            error(cadmpeg_ir::rule!(
                "design.input-states-reversed",
                "a {relation:?} input states reversed"
            ));
        }
        super::fit::check_input(index, relation, input.reference.as_ref(), &mut error);
        if matches!(input.value, Some(ScalarDimension::ParameterRatio(_)))
            && !parameter_ratio_admitted(index, relation, input.reference.as_ref())
        {
            error(cadmpeg_ir::rule!("design.parameterratio-value-not-atparameter-input-picks", "a ParameterRatio value is not on an AtParameter input that picks one edge or curve"),
            );
        }
        check_ratio_spelling(
            index,
            input.value.as_ref(),
            input.reference.as_ref(),
            &mut error,
        );
        match &input.reference {
            Some(InputReference::Picks(selection)) => {
                if let Picks::Named(picks) = &selection.picks {
                    let picks = picks.as_slice();
                    if !pick_count_admitted(relation, picks.len()) {
                        error(cadmpeg_ir::rule!(
                            "design.input-reference-holds-picks",
                            "a {relation:?} input's reference holds {} picks",
                            picks.len()
                        ));
                    }
                    if matches!(relation, Relation::Coordinates)
                        && picks
                            .first()
                            .is_some_and(|first| !picks_frame(index, first))
                    {
                        error(cadmpeg_ir::rule!(
                            "design.coordinates-reference-does-not-pick-frame",
                            "a Coordinates reference does not pick a frame first"
                        ));
                    }
                    if subject == Subject::Whole
                        && matches!(relation, Relation::Coincident)
                        && kind != Kind::Frame
                        && matches!(picks, [one] if picks_whole_frame(index, one))
                    {
                        error(cadmpeg_ir::rule!(
                            "design.whole-coincident-input-whole-frame-construction",
                            "a Whole Coincident input on a whole frame is on a {} construction",
                            kind.name()
                        ));
                    }
                }
            }
            Some(InputReference::Built(built)) => {
                if matches!(relation, Relation::Fold) {
                    error(cadmpeg_ir::rule!(
                        "design.nested-construction-reference-input",
                        "a nested construction is the reference of a {relation:?} input"
                    ));
                }
                if subject == Subject::Whole
                    && matches!(relation, Relation::Coincident)
                    && kind != Kind::Frame
                {
                    if let cadmpeg_ir::design::construction::AnyConstruction::Frame(_) =
                        built.as_ref()
                    {
                        error(cadmpeg_ir::rule!(
                            "design.whole-coincident-input-whole-frame-construction",
                            "a Whole Coincident input on a whole frame is on a {} construction",
                            kind.name()
                        ));
                    }
                }
            }
            None => {}
        }
    }
    if matches!(kind, Kind::Plane | Kind::Frame) && leading_offset(index, construction) {
        error(cadmpeg_ir::rule!("design.plane-frame-coincident-one-planar-reference", "a plane or frame Coincident with one planar reference begins its steps with a Z translation; it is an Offset input"),
        );
    }
    check_values(construction, tolerances, at, findings);
}

const fn subject_admitted(kind: Kind, subject: Subject) -> bool {
    match kind {
        Kind::Point | Kind::Direction | Kind::Axis => matches!(subject, Subject::Whole),
        Kind::Plane => !matches!(subject, Subject::ZAxis),
        Kind::Frame => true,
        Kind::Curve => matches!(subject, Subject::Whole | Subject::Origin),
    }
}

fn value_admitted(
    kind: Kind,
    subject: Subject,
    relation: &Relation,
    value: Option<&ScalarDimension>,
    referenced: bool,
) -> bool {
    use ScalarDimension as V;
    match relation {
        Relation::Offset => matches!(value, Some(V::Length(_))),
        Relation::Angle => matches!(value, Some(V::Angle(_))),
        Relation::AtParameter => matches!(
            value,
            Some(V::Ratio(_) | V::ParameterRatio(_) | V::Length(_) | V::Uv { .. })
        ),
        Relation::Coordinates => match (kind, subject) {
            (Kind::Point, Subject::Whole) | (_, Subject::Origin) => {
                matches!(value, Some(V::Position { .. }))
            }
            (Kind::Direction | Kind::Axis, Subject::Whole)
            | (_, Subject::XAxis | Subject::YAxis | Subject::ZAxis) => {
                matches!(value, Some(V::Components { .. }))
            }
            (Kind::Plane | Kind::Frame, Subject::Whole) => {
                matches!(value, Some(V::PlaneEquation { .. }))
            }
            (Kind::Curve, Subject::Whole) => false,
        },
        Relation::Midway => matches!(value, None | Some(V::Ratio(_))),
        Relation::Radius => matches!(value, Some(V::Length(_))) || value.is_none() && referenced,
        Relation::Limit => {
            matches!(value, Some(V::Length(_) | V::Angle(_))) || value.is_none() && referenced
        }
        Relation::Native(_) => true,
        Relation::Coincident
        | Relation::Parallel
        | Relation::Perpendicular
        | Relation::Tangent
        | Relation::Center
        | Relation::Centroid
        | Relation::AxisOf
        | Relation::Projection
        | Relation::PrincipalNormal
        | Relation::Binormal
        | Relation::Fold => value.is_none(),
    }
}

fn reversible(construction: ConstructionView<'_>, subject: Subject, relation: &Relation) -> bool {
    match relation {
        Relation::Parallel
        | Relation::Perpendicular
        | Relation::Tangent
        | Relation::AxisOf
        | Relation::PrincipalNormal
        | Relation::Binormal
        | Relation::AtParameter => true,
        Relation::Coincident => match subject {
            Subject::XAxis | Subject::YAxis | Subject::ZAxis => true,
            Subject::Origin => false,
            Subject::Whole => match construction {
                ConstructionView::Axis(_) => true,
                ConstructionView::Curve(curve) => curve
                    .resolved
                    .as_ref()
                    .is_none_or(|value| matches!(value, CurveValue::Segment { .. })),
                ConstructionView::Point(_)
                | ConstructionView::Direction(_)
                | ConstructionView::Plane(_)
                | ConstructionView::Frame(_) => false,
            },
        },
        _ => false,
    }
}

fn parameter_ratio_admitted(
    index: &DesignIndex<'_>,
    relation: &Relation,
    reference: Option<&InputReference>,
) -> bool {
    matches!(relation, Relation::AtParameter)
        && match reference {
            Some(InputReference::Picks(selection)) => match &selection.picks {
                Picks::Named(picks) => {
                    matches!(picks.as_slice(), [one] if picks_curve(index, one))
                }
                Picks::Unread => true,
                Picks::Rule { .. } => false,
            },
            Some(InputReference::Built(_)) | None => false,
        }
}

/// A `ParameterRatio` value is no literal 0 or 1, and picks no curve the
/// document states as a line, a circle, or a circular arc, whose spelling is
/// `Ratio`; a datum axis, a principal axis, and an `InfiniteLine` have no
/// ends and take neither a `Ratio` nor a `ParameterRatio` (§5.9).
fn check_ratio_spelling(
    index: &DesignIndex<'_>,
    value: Option<&ScalarDimension>,
    reference: Option<&InputReference>,
    error: &mut impl FnMut(Ruled<'_>),
) {
    let parameter_ratio = match value {
        Some(ScalarDimension::ParameterRatio(ratio)) => Some(ratio),
        Some(ScalarDimension::Ratio(_)) => None,
        _ => return,
    };
    if let Some(Dimension::Literal(ratio)) = parameter_ratio {
        if ratio.get() == 0.0 || ratio.get() == 1.0 {
            error(cadmpeg_ir::rule!(
                "design.parameter-ratio-literal-at-curve-end",
                "a ParameterRatio value is a literal {}, an end of the curve",
                ratio.get()
            ));
        }
    }
    let Some(InputReference::Picks(selection)) = reference else {
        return;
    };
    let Picks::Named(picks) = &selection.picks else {
        return;
    };
    for pick in picks.as_slice() {
        match stated_curve(index, pick) {
            StatedCurve::Endless => error(cadmpeg_ir::rule!("design.ratio-on-endless-line",
                "a Ratio or ParameterRatio value picks a datum axis, a principal axis, or an infinite line, which has no ends"
            )),
            StatedCurve::Conic if parameter_ratio.is_some() => error(cadmpeg_ir::rule!("design.parameter-ratio-on-line-or-circle",
                "a ParameterRatio value picks a curve the document states as a line, a circle, or an arc; it is a Ratio"
            )),
            StatedCurve::Conic | StatedCurve::Other => {}
        }
    }
}

enum StatedCurve {
    Endless,
    Conic,
    Other,
}

fn stated_curve(index: &DesignIndex<'_>, pick: &Picked) -> StatedCurve {
    match &pick.target {
        PickTarget::Principal { entity, .. }
        | PickTarget::Datum {
            part: Some(DatumPart::Principal(entity)),
            ..
        } if matches!(
            entity,
            PrincipalEntity::XAxis | PrincipalEntity::YAxis | PrincipalEntity::ZAxis
        ) =>
        {
            StatedCurve::Endless
        }
        PickTarget::Datum {
            feature,
            part: None,
        } => match datum_element(index, feature.as_str()) {
            DatumFeature::Datum(DatumElement::Axis(_)) => StatedCurve::Endless,
            _ => StatedCurve::Other,
        },
        PickTarget::SketchEntity(entity) => {
            match index
                .sketch_entities
                .get(entity.as_str())
                .and_then(|entity| entity.definition.solved_curve())
            {
                Some(PlanarCurve::InfiniteLine { .. }) => StatedCurve::Endless,
                Some(
                    PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. },
                ) => StatedCurve::Conic,
                _ => StatedCurve::Other,
            }
        }
        PickTarget::SpatialSketchEntity(entity) => {
            match index
                .spatial_sketch_entities
                .get(entity.as_str())
                .and_then(|entity| entity.definition.solved_curve())
            {
                Some(SpatialCurve::Bounded(bounded)) => match &bounded.carrier {
                    cadmpeg_ir::geometry::InlineCurve::Circle(_) => StatedCurve::Conic,
                    cadmpeg_ir::geometry::InlineCurve::Line(_) if bounded.range.is_some() => {
                        StatedCurve::Conic
                    }
                    _ => StatedCurve::Other,
                },
                _ => StatedCurve::Other,
            }
        }
        _ => StatedCurve::Other,
    }
}

const fn pick_count_admitted(relation: &Relation, count: usize) -> bool {
    match relation {
        Relation::Midway => matches!(count, 1 | 2),
        Relation::Centroid => count >= 1,
        Relation::Fold => count == 4,
        Relation::AtParameter | Relation::Coordinates => matches!(count, 1 | 2),
        Relation::Native(_) => true,
        _ => count == 1,
    }
}

pub(super) enum DatumFeature<'a> {
    Datum(&'a DatumElement),
    Other,
    Unstated,
}

pub(super) fn datum_element<'a>(index: &DesignIndex<'a>, feature: &str) -> DatumFeature<'a> {
    match index.operation(feature) {
        Some(FeatureOperation::Datum(datum)) => DatumFeature::Datum(&datum.element),
        Some(FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }) | None => {
            DatumFeature::Unstated
        }
        Some(_) => DatumFeature::Other,
    }
}

fn picks_frame(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    match &pick.target {
        PickTarget::Datum { feature, part } => match part {
            Some(DatumPart::Principal(entity)) => *entity == PrincipalEntity::Frame,
            Some(DatumPart::Point(_)) => false,
            None => matches!(
                datum_element(index, feature.as_str()),
                DatumFeature::Unstated | DatumFeature::Datum(DatumElement::Frame(_))
            ),
        },
        PickTarget::Principal { entity, .. } | PickTarget::SketchFrame { entity, .. } => {
            *entity == PrincipalEntity::Frame
        }
        PickTarget::Native { .. } => true,
        _ => false,
    }
}

fn picks_whole_frame(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    match &pick.target {
        PickTarget::Datum {
            feature,
            part: None,
        } => {
            matches!(
                datum_element(index, feature.as_str()),
                DatumFeature::Datum(DatumElement::Frame(_))
            )
        }
        PickTarget::Datum {
            part: Some(DatumPart::Principal(entity)),
            ..
        }
        | PickTarget::Principal { entity, .. }
        | PickTarget::SketchFrame { entity, .. } => *entity == PrincipalEntity::Frame,
        _ => false,
    }
}

fn picks_curve(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    match &pick.target {
        PickTarget::Entity(name) => {
            matches!(name.kind(), Some(NameKind::Edge | NameKind::Curve))
        }
        PickTarget::SketchEntity(entity) => index
            .sketch_entities
            .get(entity.as_str())
            .is_none_or(|entity| EntityShape::of(&entity.definition).may_be_curve()),
        PickTarget::SpatialSketchEntity(entity) => index
            .spatial_sketch_entities
            .get(entity.as_str())
            .is_none_or(|entity| EntityShape::of(&entity.definition).may_be_curve()),
        PickTarget::Native { .. } => true,
        PickTarget::Datum {
            feature,
            part: None,
        } => matches!(
            datum_element(index, feature.as_str()),
            DatumFeature::Unstated
        ),
        _ => false,
    }
}

fn picks_plane(index: &DesignIndex<'_>, pick: &Picked) -> bool {
    let planar = |entity: &PrincipalEntity| {
        matches!(
            entity,
            PrincipalEntity::XyPlane | PrincipalEntity::XzPlane | PrincipalEntity::YzPlane
        )
    };
    match &pick.target {
        PickTarget::Datum {
            feature,
            part: None,
        } => {
            matches!(
                datum_element(index, feature.as_str()),
                DatumFeature::Datum(DatumElement::Plane(_))
            )
        }
        PickTarget::Datum {
            part: Some(DatumPart::Principal(entity)),
            ..
        }
        | PickTarget::Principal { entity, .. }
        | PickTarget::SketchFrame { entity, .. } => planar(entity),
        _ => false,
    }
}

fn leading_offset(index: &DesignIndex<'_>, construction: ConstructionView<'_>) -> bool {
    let planar_whole = construction.inputs().iter().any(|input| {
        let whole_coincident = input
            .role
            .as_ref()
            .is_some_and(|role| role.subject == Subject::Whole && matches!(role.relation, Relation::Coincident));
        whole_coincident
            && match &input.reference {
                Some(InputReference::Picks(selection)) => {
                    matches!(&selection.picks, Picks::Named(picks) if matches!(picks.as_slice(), [one] if picks_plane(index, one)))
                }
                Some(InputReference::Built(built)) => {
                    matches!(built.as_ref(), cadmpeg_ir::design::construction::AnyConstruction::Plane(_))
                }
                None => false,
            }
    });
    planar_whole
        && matches!(
            construction.after().first(),
            Some(PostStep::Translate {
                axis: cadmpeg_ir::design::construction::FrameAxis::Z,
                ..
            })
        )
}

const fn literal_step(step: &PostStep) -> bool {
    match step {
        PostStep::Flip(dimension) => matches!(dimension, Dimension::Literal(_)),
        PostStep::Translate { distance, .. } => matches!(distance, Dimension::Literal(_)),
        PostStep::Rotate { angle, .. } => matches!(angle, Dimension::Literal(_)),
        PostStep::AxisRotate { axis, angle } => {
            matches!(angle, Dimension::Literal(_))
                && matches!(axis[0], Dimension::Literal(_))
                && matches!(axis[1], Dimension::Literal(_))
                && matches!(axis[2], Dimension::Literal(_))
        }
        PostStep::Fixed(_) => true,
    }
}

fn check_datum_link(datum: &Datum, at: &str, findings: &mut Vec<Finding>) {
    let Some(link) = &datum.link else {
        return;
    };
    let inputs: Vec<usize> = match &datum.element {
        DatumElement::Points(points) => points.iter().map(|point| point.inputs.len()).collect(),
        DatumElement::Axis(axis) => vec![axis.inputs.len()],
        DatumElement::Plane(plane) => vec![plane.inputs.len()],
        DatumElement::Frame(frame) => vec![frame.inputs.len()],
    };
    let coincident = |inputs: &[cadmpeg_ir::design::construction::ConstructionInput]| match inputs {
        [] => true,
        [one] => one
            .role
            .as_ref()
            .is_none_or(|role| matches!(role.relation, Relation::Coincident)),
        _ => false,
    };
    let shapes = match &datum.element {
        DatumElement::Points(points) => points.iter().all(|point| coincident(&point.inputs)),
        DatumElement::Axis(axis) => coincident(&axis.inputs),
        DatumElement::Plane(plane) => coincident(&plane.inputs),
        DatumElement::Frame(frame) => coincident(&frame.inputs),
    };
    let mut error = |message: Ruled<'_>| {
        super::error(findings, at, message);
    };
    if !shapes {
        error(cadmpeg_ir::rule!(
            "design.linked-datum-construction-input-other-one",
            "a linked datum's construction has an input other than one Coincident input"
        ));
    }
    if link.source.is_some() {
        error(cadmpeg_ir::rule!(
            "design.linked-datum-link-states-source-construction",
            "a linked datum's link states a source; its construction's input picks it"
        ));
    }
    if link.document.is_some() && inputs.iter().any(|count| *count > 0) {
        error(cadmpeg_ir::rule!(
            "design.linked-datum-link-states-document-while",
            "a linked datum's link states a document while its construction has an input"
        ));
    }
}

/// A datum feature whose construction is one `Coincident` input on a
/// `Principal` entity, with no steps, is the only one for that entity and
/// container, and every other pick of the entity in its definition picks
/// the feature as `Datum` (§6.1, §6.2).
fn check_principal_datums(index: &DesignIndex<'_>, held: &[Held<'_>], findings: &mut Vec<Finding>) {
    let mut restating: BTreeMap<(&str, PrincipalEntity, Option<&str>), Vec<&str>> = BTreeMap::new();
    for feature in &index.records.ir.design.features {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            continue;
        };
        let Some(scope) = index.scope_of(MemberKey::Feature(feature.id.as_str())) else {
            continue;
        };
        if let Some((entity, container)) = principal_restatement(datum) {
            restating
                .entry((scope.as_str(), entity, container))
                .or_default()
                .push(feature.id.as_str());
        }
    }
    for ((_, entity, _), features) in &restating {
        if let [first, others @ ..] = features.as_slice() {
            for other in others {
                super::error(findings, other, cadmpeg_ir::rule!("design.datum-feature-restates-principal-datum-feature", "datum feature restates principal {entity:?}, which datum feature {first} already restates"),
                );
            }
        }
    }
    let restated: BTreeSet<(&str, PrincipalEntity, Option<&str>)> =
        restating.keys().copied().collect();
    let own: BTreeSet<&str> = restating.values().flatten().copied().collect();
    for record in held {
        let Some(feature) = record.holder.feature() else {
            continue;
        };
        let Some(definition) = index.owner_definition(feature) else {
            continue;
        };
        if own.contains(feature) {
            continue;
        }
        for selection in &record.selections {
            for pick in selection.picks() {
                let PickTarget::Principal { entity, container } = &pick.target else {
                    continue;
                };
                if matches!(
                    pick.context,
                    Some(
                        PickContext::Occurrence(_)
                            | PickContext::Definition(_)
                            | PickContext::InContext { .. }
                    )
                ) {
                    continue;
                }
                let key = (
                    definition.as_str(),
                    *entity,
                    container
                        .as_ref()
                        .map(cadmpeg_ir::design::ids::ContainerId::as_str),
                );
                if restated.contains(&key) {
                    super::error(findings, record.holder.record(), cadmpeg_ir::rule!("design.pick-names-principal-datum-feature-restates", "a pick names principal {entity:?}, which a datum feature restates; it picks that feature as Datum"),
                    );
                }
            }
        }
    }
}

fn principal_restatement(datum: &Datum) -> Option<(PrincipalEntity, Option<&str>)> {
    let (inputs, after) = match &datum.element {
        DatumElement::Axis(axis) => (&axis.inputs, &axis.after),
        DatumElement::Plane(plane) => (&plane.inputs, &plane.after),
        DatumElement::Frame(frame) => (&frame.inputs, &frame.after),
        DatumElement::Points(points) => match points.as_slice() {
            [point] => (&point.inputs, &point.after),
            _ => return None,
        },
    };
    let [input] = inputs.as_slice() else {
        return None;
    };
    if !after.is_empty()
        || !input
            .role
            .as_ref()
            .is_some_and(|role| matches!(role.relation, Relation::Coincident))
    {
        return None;
    }
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    match picks.as_slice() {
        [Picked {
            target: PickTarget::Principal { entity, container },
            context: None,
            ..
        }] => Some((
            *entity,
            container
                .as_ref()
                .map(cadmpeg_ir::design::ids::ContainerId::as_str),
        )),
        _ => None,
    }
}

fn check_values(
    construction: ConstructionView<'_>,
    tolerances: &Tolerances,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let mut bad = Vec::new();
    match construction {
        ConstructionView::Plane(plane) => {
            for value in plane.resolved.iter().chain(plane.resolved_in.values()) {
                if !value.is_orthonormal(tolerances) {
                    bad.push("a plane's x axis is not perpendicular to its normal");
                }
            }
        }
        ConstructionView::Frame(frame) => {
            for value in frame.resolved.iter().chain(frame.resolved_in.values()) {
                if !value.is_orthonormal(tolerances) {
                    bad.push("a frame's axes are not orthonormal and right-handed");
                }
            }
        }
        ConstructionView::Curve(curve) => {
            for value in curve.resolved.iter().chain(curve.resolved_in.values()) {
                if !arc_ok(value, tolerances) {
                    bad.push("an arc's start or end is not on its circle");
                }
            }
        }
        ConstructionView::Point(_) | ConstructionView::Direction(_) | ConstructionView::Axis(_) => {
        }
    }
    for message in bad {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!("design.construction-resolved-values", "{message}"),
        );
    }
}

fn arc_ok(curve: &CurveValue, tolerances: &Tolerances) -> bool {
    let CurveValue::Arc {
        center,
        normal,
        radius,
        start,
        end,
    } = curve
    else {
        return true;
    };
    let center = center.get();
    let normal = Vector3::from(*normal);
    let linear = tolerances.linear.get();
    let on_circle = |point: Point3| {
        let offset = Vector3 {
            x: point.x - center.x,
            y: point.y - center.y,
            z: point.z - center.z,
        };
        (offset.norm() - radius.get()).abs() <= linear && offset.dot(normal).abs() <= linear
    };
    on_circle(start.get()) && on_circle(end.get())
}

pub(super) fn input_selections(inputs: &[ConstructionInput]) -> Vec<&OrderedSelection> {
    let mut pending = vec![inputs];
    let mut found = Vec::new();
    while let Some(inputs) = pending.pop() {
        for input in inputs {
            match &input.reference {
                Some(InputReference::Picks(selection)) => found.push(selection),
                Some(InputReference::Built(built)) => pending.push(match built.as_ref() {
                    AnyConstruction::Point(nested) => &nested.inputs,
                    AnyConstruction::Direction(nested) => &nested.inputs,
                    AnyConstruction::Axis(nested) => &nested.inputs,
                    AnyConstruction::Plane(nested) => &nested.inputs,
                    AnyConstruction::Frame(nested) => &nested.inputs,
                    AnyConstruction::Curve(nested) => &nested.inputs,
                }),
                None => {}
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;

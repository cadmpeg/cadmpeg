// SPDX-License-Identifier: Apache-2.0
//! Revolution operands in the v11 design layer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget};
use cadmpeg_ir::features::extents::AngularTermination;
use cadmpeg_ir::features::parameters::DesignParameter as LegacyParameter;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::revolve::{
    PartialRevolveConstruction as Partial, RevolutionAxis, RevolveConstruction, RevolveExtent,
};
use cadmpeg_ir::features::{FeatureId, FeatureOperation as LegacyOperation};
use cadmpeg_ir::scalar::Angle;

use super::{selections, sketch, swept};
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};

fn angle(
    value: f64,
    role: &str,
    parameters: &[&DesignParameter],
    legacy: &[&LegacyParameter],
) -> Result<Dimension<Angle>, &'static str> {
    const EPS_ANGLE_MATCH: f64 = 1e-12;
    let mut matches = parameters.iter().filter_map(|parameter| {
        if parameter.kind
            != cadmpeg_ir::design::units::ValueKind::Quantity(
                cadmpeg_ir::design::units::Quantity::ANGLE,
            )
        {
            return None;
        }
        let NativeOption::Text(Dimension::Literal(name)) = parameter
            .source_settings
            .get(&cadmpeg_ir::codec_name!("f3d:role"))?
        else {
            return None;
        };
        if name.as_str() != role {
            return None;
        }
        let Some(ParameterValue::Number(number)) = &parameter.value else {
            return None;
        };
        let actual = number.get();
        if (actual - value).abs() <= EPS_ANGLE_MATCH {
            Some(Dimension::Parameter(parameter.id.clone()))
        } else if (actual + value).abs() <= EPS_ANGLE_MATCH {
            Some(Dimension::Negated(parameter.id.clone()))
        } else {
            None
        }
    });
    let bound = match (matches.next(), matches.next()) {
        (Some(bound), None) => Some(bound),
        _ => None,
    };
    let mut sources = legacy.iter().filter(|parameter| {
        parameter
            .properties
            .iter()
            .any(|(name, value)| name.as_str() == "source_kind" && value == role)
    });
    match (sources.next(), sources.next(), bound) {
        (Some(source), None, Some(bound @ (Dimension::Parameter(_) | Dimension::Negated(_)))) => {
            if matches!(&bound, Dimension::Parameter(id) | Dimension::Negated(id) if id == &source.id)
            {
                Ok(bound)
            } else {
                Err("the angle parameter binding")
            }
        }
        (None, None, _) => Ok(Dimension::Literal(Angle::new(value).ok_or("the angle")?)),
        _ => Err("the angle parameter binding"),
    }
}

fn limit(
    value: &AngularTermination,
    role: &str,
    parameters: &[&DesignParameter],
    legacy: &[&LegacyParameter],
    faces: &mut impl FnMut(
        &cadmpeg_ir::features::selections::FaceSelection,
    ) -> cadmpeg_ir::design::selection::SetSelection,
) -> Result<Limit<Angle>, &'static str> {
    Ok(match value {
        AngularTermination::Angle { angle: value } => {
            Limit::Amount(angle(value.get(), role, parameters, legacy)?)
        }
        AngularTermination::ThroughAll {} => Limit::ThroughAll,
        AngularTermination::ToFirst {} => Limit::Next,
        AngularTermination::ToLast {} => Limit::Last,
        AngularTermination::ToFace { face, offset }
            if offset.is_none_or(|value| value.get() == 0.0) =>
        {
            Limit::ToGeometry {
                target: faces(face),
                offset: None,
                extend: None,
                far: None,
            }
        }
        AngularTermination::ToShape { target } => Limit::ToGeometry {
            target: faces(target),
            offset: None,
            extend: None,
            far: None,
        },
        AngularTermination::ToPlane {
            plane,
            native,
            source,
        } => Limit::ToPlane(
            swept::plane_construction(*plane, native.as_str(), *source)
                .ok_or("the target plane")?,
        ),
        _ => return Err("the angular termination"),
    })
}

fn span(
    value: &RevolveExtent,
    scope: Option<&DesignParameterScope>,
    parameters: &[&DesignParameter],
    legacy: &[&LegacyParameter],
    faces: &mut impl FnMut(
        &cadmpeg_ir::features::selections::FaceSelection,
    ) -> cadmpeg_ir::design::selection::SetSelection,
) -> Result<Span<Angle>, &'static str> {
    Ok(match value {
        RevolveExtent::OneSided { termination } => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(limit(termination, "AlongAngle", parameters, legacy, faces)?),
        },
        RevolveExtent::TwoSided { first, second } => Span::Between {
            start: Box::new(limit(second, "AgainstAngle", parameters, legacy, faces)?),
            end: Box::new(limit(first, "AlongAngle", parameters, legacy, faces)?),
        },
        RevolveExtent::Symmetric { .. } => {
            let DesignScopePayload::Revolve(Some(source)) =
                scope.ok_or("the symmetric source angle")?.payload()
            else {
                return Err("the symmetric source angle");
            };
            let crate::records::feature::path_features::DesignRevolveTravel::Angle(value) =
                source.travel
            else {
                return Err("the symmetric source angle");
            };
            Span::Symmetric {
                amount: Some(angle(value.get(), "AlongAngle", parameters, legacy)?),
                measure: None,
            }
        }
    })
}

fn path(value: &PathRef) -> Result<OrderedSelection, &'static str> {
    match value {
        PathRef::Native(native) | PathRef::Unresolved(native) => selections::unread(Some(native)),
        PathRef::Sketch(id) => {
            selections::selection(vec![selections::picked(PickTarget::Sketch(id.clone()))])
        }
        PathRef::SketchCurves { curves, .. } => selections::selection(
            curves
                .iter()
                .map(|id| selections::picked(PickTarget::SketchEntity(id.clone())))
                .collect(),
        ),
        _ => Err("the axis selection"),
    }
}

fn axis(
    value: &RevolutionAxis,
    sketches: &sketch::Sketches,
    features: &BTreeSet<FeatureId>,
    omitted: &mut Vec<&'static str>,
) -> Option<Construction<kinds::Axis>> {
    let input = value.reference.as_ref().map(|reference| {
        let selection = path(reference)
            .ok()
            .filter(|selection| selections::stated(selection, sketches, features))
            .unwrap_or_else(|| {
                omitted.push("the axis selection");
                selections::unread_empty()
            });
        ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        }
    });
    Some(Construction {
        inputs: input.into_iter().collect(),
        resolved: Some(AxisValue {
            origin: value.origin,
            direction: cadmpeg_ir::units::UnitVector3::normalized_nonzero(value.direction.into())?,
        }),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::new(),
    })
}

pub(super) fn project(
    operation: &LegacyOperation,
    feature: &FeatureId,
    model: &cadmpeg_ir::document::Model,
    sketches: &sketch::Sketches,
    features: &BTreeSet<FeatureId>,
    (legacy, parameters): (&[&LegacyParameter], &[&DesignParameter]),
    scope: Option<&DesignParameterScope>,
) -> Option<(Revolve, Vec<&'static str>, Vec<&'static str>)> {
    let LegacyOperation::Revolve { construction, op } = operation else {
        return None;
    };
    let (profile, line, extent, solid, face_maker, fuse_order, multi) = match construction {
        RevolveConstruction::Resolved {
            profile,
            axis,
            extent,
            solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        } => (
            Some(profile),
            Some(axis),
            Some(extent),
            *solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        ),
        RevolveConstruction::Unresolved(Partial::Profile {
            axis,
            extent,
            solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        }) => (
            None,
            axis.as_ref(),
            extent.as_ref(),
            *solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        ),
        RevolveConstruction::Unresolved(Partial::Axis {
            profile,
            extent,
            solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        }) => (
            Some(profile),
            None,
            extent.as_ref(),
            *solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        ),
        RevolveConstruction::Unresolved(Partial::Extent {
            profile,
            axis,
            solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        }) => (
            Some(profile),
            Some(axis),
            None,
            *solid,
            face_maker,
            fuse_order,
            allow_multi_profile_faces,
        ),
    };
    let mut omitted = Vec::new();
    let mut face_losses = Vec::new();
    let profile = match profile {
        None => selections::unread(None).ok()?,
        Some(value) => {
            let historical = selections::historical_profile(value, model, feature);
            if let Some((selection, lost)) = historical {
                if lost {
                    omitted.push("the resolved profile faces");
                }
                selection
            } else {
                let selection =
                    match selections::planar(value, &model.sketches, &model.sketch_entities) {
                        Ok(selection) => selection,
                        Err(_) => {
                            omitted.push("the regions of the profile selection");
                            selections::native_profile(value, scope).ok()?
                        }
                    };
                if selections::stated(&selection, sketches, features) {
                    selection
                } else {
                    omitted.push("the profile selection");
                    selections::unread(None).ok()?
                }
            }
        }
    };
    let axis = line.and_then(|line| axis(line, sketches, features, &mut omitted));
    if line.is_some() && axis.is_none() {
        omitted.push("the axis frame");
    }
    let span = extent.and_then(|extent| {
        match span(extent, scope, parameters, legacy, &mut |face| {
            let (selection, lost) = selections::faces(face, model, feature, features);
            if lost {
                face_losses.push("the target faces");
            }
            selection
        }) {
            Ok(value) => Some(value),
            Err(reason) => {
                omitted.push(reason);
                None
            }
        }
    });
    if face_maker.is_some() {
        omitted.push("the face maker");
    }
    if fuse_order.is_some() {
        omitted.push("the fuse order");
    }
    if multi.is_some() {
        omitted.push("the multiple-profile control");
    }
    Some((
        Revolve {
            profile,
            loops: None,
            axis,
            span,
            fit: None,
            output: swept::output(*op, solid),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        omitted,
        face_losses,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::features::profiles::PlanarProfileRef;
    use cadmpeg_ir::scalar::PositiveAngle;

    #[test]
    fn two_sided_revolve_keeps_the_second_angle_positive() {
        let extent = RevolveExtent::TwoSided {
            first: AngularTermination::Angle {
                angle: PositiveAngle::new(1.2).unwrap(),
            },
            second: AngularTermination::Angle {
                angle: PositiveAngle::new(0.4).unwrap(),
            },
        };
        assert_eq!(
            span(&extent, None, &[], &[], &mut |_| unreachable!()),
            Ok(Span::Between {
                start: Box::new(Limit::Amount(Dimension::Literal(Angle::new(0.4).unwrap()))),
                end: Box::new(Limit::Amount(Dimension::Literal(Angle::new(1.2).unwrap()))),
            })
        );
    }

    #[test]
    fn projected_revolve_keeps_axis_profile_and_angle() {
        let operation = LegacyOperation::Revolve {
            construction: RevolveConstruction::Resolved {
                profile: PlanarProfileRef::Native("f3d:profile#test".into()),
                axis: RevolutionAxis {
                    origin: cadmpeg_ir::features::geometry::FinitePoint3::new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    )
                    .unwrap(),
                    direction: cadmpeg_ir::features::geometry::FeatureDirection3::Z_AXIS,
                    reference: Some(PathRef::Native("f3d:axis#test".into())),
                },
                extent: RevolveExtent::OneSided {
                    termination: AngularTermination::Angle {
                        angle: PositiveAngle::new(1.2).unwrap(),
                    },
                },
                solid: Some(true),
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            },
            op: cadmpeg_ir::features::operation_settings::BooleanOp::NewBody,
        };
        let (value, omitted, face_losses) = project(
            &operation,
            &FeatureId::mint("f3d:model:feature#test").unwrap(),
            &cadmpeg_ir::document::Model::default(),
            &sketch::Sketches::default(),
            &BTreeSet::new(),
            (&[], &[]),
            None,
        )
        .unwrap();
        assert!(omitted.is_empty());
        assert!(face_losses.is_empty());
        assert_eq!(
            value.profile.native.as_ref().unwrap().as_slice(),
            &["f3d:profile#test"]
        );
        let axis = value.axis.unwrap();
        assert_eq!(
            axis.resolved.unwrap().direction,
            cadmpeg_ir::units::UnitVector3::Z_AXIS
        );
        assert_eq!(axis.inputs.len(), 1);
        assert_eq!(
            value.span,
            Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(Angle::new(1.2).unwrap())))
            })
        );
    }

    #[test]
    fn revolve_keeps_resolved_target_and_reports_unstated_faces() {
        use cadmpeg_ir::features::selections::FaceSelection;
        let operation = LegacyOperation::Revolve {
            construction: RevolveConstruction::Resolved {
                profile: PlanarProfileRef::Native("f3d:profile#test".into()),
                axis: RevolutionAxis {
                    origin: cadmpeg_ir::features::geometry::FinitePoint3::new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    )
                    .unwrap(),
                    direction: cadmpeg_ir::features::geometry::FeatureDirection3::Z_AXIS,
                    reference: None,
                },
                extent: RevolveExtent::TwoSided {
                    first: AngularTermination::ToFace {
                        face: FaceSelection::Resolved {
                            faces: vec![
                                cadmpeg_ir::ids::FaceId::mint("f3d:model:face#test").unwrap()
                            ],
                            native: "f3d:selection#face".into(),
                        },
                        offset: None,
                    },
                    second: AngularTermination::Angle {
                        angle: PositiveAngle::new(0.4).unwrap(),
                    },
                },
                solid: Some(true),
                face_maker: None,
                fuse_order: None,
                allow_multi_profile_faces: None,
            },
            op: cadmpeg_ir::features::operation_settings::BooleanOp::NewBody,
        };
        let (value, omitted, losses) = project(
            &operation,
            &FeatureId::mint("f3d:model:feature#test").unwrap(),
            &cadmpeg_ir::document::Model::default(),
            &sketch::Sketches::default(),
            &BTreeSet::new(),
            (&[], &[]),
            None,
        )
        .unwrap();
        assert!(omitted.is_empty());
        assert_eq!(losses, ["the target faces"]);
        let Some(Span::Between { start, end }) = value.span else {
            panic!("expected span")
        };
        assert_eq!(
            *start,
            Limit::Amount(Dimension::Literal(Angle::new(0.4).unwrap()))
        );
        let Limit::ToGeometry { target, .. } = *end else {
            panic!("expected target")
        };
        assert!(matches!(
            target.picks,
            cadmpeg_ir::design::selection::Picks::Unread
        ));
        assert_eq!(target.native.unwrap().as_slice(), &["f3d:selection#face"]);
    }
}

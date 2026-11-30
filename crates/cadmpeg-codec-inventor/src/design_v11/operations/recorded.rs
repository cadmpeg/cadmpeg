// SPDX-License-Identifier: Apache-2.0
//! Typed operations stated from the codec's own operation record.
//!
//! Each arm reads the operand in its role. An absent operand stays unread.
//! A kind whose typed form cannot be built stays an unresolved operation of
//! that family.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::{body as body_ops, sheet_metal as sheet, swept as new};
use cadmpeg_ir::design::options::{BooleanOp, SymmetricMeasure, Thickness, WallSide};
use cadmpeg_ir::features::extents::PlaneTargetSource;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::operation_settings::BooleanOp as LegacyBoolean;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::feature::maps::ProfileRead;
use crate::feature::operation::{
    BodyBoolean, CombineOp, ContourSide, Extent, ExtrudeOrigin, Operation, PathRead, PlaneSource,
    PlaneTarget, SplitTool, Termination, TrimSide,
};

use super::selections::SketchData;
use super::{body, selections, swept, Projected};

const DRAFT: &str = "the extrusion draft sign and neutral plane require a source reading";
const NEUTRAL: &str =
    "the contour flange has a feature-local neutral factor outside its v11 contract";

/// The design operation this record states, the loss reason, and whether an
/// absent operand is unknown rather than a default.
pub(super) fn stated(
    operation: &Operation,
    sketches: SketchData<'_>,
) -> (FeatureOperation, Option<&'static str>, bool) {
    match project(operation, sketches) {
        Ok(stated) => {
            let unread = match operation {
                Operation::Extrude { extent, .. } => match extent.as_ref() {
                    Extent::One(side) | Extent::Symmetric(side) => {
                        matches!(side.termination, Termination::Unread)
                    }
                    Extent::Two { first, second } => {
                        matches!(first.termination, Termination::Unread)
                            || matches!(second.termination, Termination::Unread)
                    }
                },
                _ => false,
            };
            (
                stated,
                unread.then_some("the extrusion termination is unread"),
                unread || operation.marks_unstated(),
            )
        }
        Err(reason) if reason == DRAFT || reason == NEUTRAL => {
            let mut retry = operation.clone();
            if retry.clear_partial() {
                match project(&retry, sketches) {
                    Ok(stated) => (stated, Some(reason), true),
                    Err(_) => (
                        FeatureOperation::unresolved(operation.family()),
                        Some(reason),
                        false,
                    ),
                }
            } else {
                (
                    FeatureOperation::unresolved(operation.family()),
                    Some(reason),
                    false,
                )
            }
        }
        Err(reason) => (
            FeatureOperation::unresolved(operation.family()),
            Some(reason),
            false,
        ),
    }
}

fn project(operation: &Operation, sketches: SketchData<'_>) -> Projected<FeatureOperation> {
    Ok(match operation {
        Operation::Combine {
            target,
            tools,
            op,
            keep_tools,
        } => FeatureOperation::Combine(Box::new(body_ops::Combine {
            target: Some(selections::set(selections::state_body(Some(target))?)?),
            tools: selections::state_body(Some(tools))?,
            op: Some(match op {
                CombineOp::Join => BooleanOp::Join,
                CombineOp::Cut => BooleanOp::Cut,
                CombineOp::Intersect => BooleanOp::Intersect,
            }),
            tools_after: Some(if *keep_tools {
                cadmpeg_ir::design::ops::shared::ToolDisposition::Kept
            } else {
                cadmpeg_ir::design::ops::shared::ToolDisposition::Consumed
            }),
            new_component: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Trim {
            targets,
            tools,
            keep,
        } => body::split(
            selections::set(selections::state_body(Some(targets))?)?,
            body_ops::SplitTool::Geometry {
                tools: selections::set(selections::state_body(Some(tools))?)?,
                extend: None,
            },
            kept(*keep),
        ),
        Operation::TrimAtPlane {
            targets,
            plane,
            keep,
        } => body::split(
            selections::set(selections::state_body(Some(targets))?)?,
            body_ops::SplitTool::Plane(Box::new(swept::datum_plane(plane)?)),
            kept(*keep),
        ),
        Operation::SplitBody {
            targets,
            tool,
            extend,
        } => {
            let tool = match tool {
                SplitTool::Plane { plane } if extend.is_some() => {
                    return Err("the split body states a tool extension beside a plane");
                }
                SplitTool::Plane { plane } => {
                    body_ops::SplitTool::Plane(Box::new(swept::datum_plane(plane)?))
                }
                SplitTool::Surface { native } => body_ops::SplitTool::Geometry {
                    tools: selections::native(native)?,
                    extend: extend.map(|extended| {
                        if extended {
                            body_ops::ToolExtension::Extended { method: None }
                        } else {
                            body_ops::ToolExtension::Off
                        }
                    }),
                },
            };
            body::split(
                selections::set(selections::state_body(Some(targets))?)?,
                tool,
                Some(body_ops::Kept::All {
                    form: Some(body_ops::PieceForm::Bodies),
                }),
            )
        }
        Operation::SplitFace { targets, plane } => body::split(
            selections::native(targets)?,
            body_ops::SplitTool::Plane(Box::new(swept::datum_plane(plane)?)),
            Some(body_ops::Kept::All {
                form: Some(body_ops::PieceForm::Faces),
            }),
        ),
        Operation::MoveBody {
            bodies,
            translation,
            rotation,
            copies,
        } => move_body(bodies, translation, rotation.as_ref(), *copies)?,
        Operation::Pattern { seeds, law } => {
            FeatureOperation::Pattern(Box::new(body::patterns::from_record(seeds, law)?))
        }
        Operation::Stitch { bodies, gap } => {
            FeatureOperation::Knit(Box::new(cadmpeg_ir::design::ops::surface::Knit {
                elements: selections::state_body(Some(bodies))?,
                tolerance: gap.as_ref().map(|gap| {
                    Dimension::Literal(cadmpeg_ir::scalar::NonNegativeLength::from(*gap))
                }),
                simplify: None,
                healing: None,
                federation: None,
                output: cadmpeg_ir::design::options::SheetOutput {
                    solid: None,
                    boolean: None,
                },
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            }))
        }
        Operation::Extrude {
            profile,
            direction,
            origin,
            extent,
            op,
            solid,
        } => extrude(profile, *direction, origin, extent, *op, *solid, sketches)?,
        Operation::Revolve {
            profile,
            origin,
            direction,
            angle,
            op,
            ..
        } => FeatureOperation::Revolve(Box::new(new::Revolve {
            profile: selections::state_profile(Some(profile), sketches)?,
            loops: None,
            axis: Some(swept::axis(*origin, *direction)?),
            span: Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(
                    Angle::new(angle.get()).ok_or("the angle is invalid")?,
                ))),
            }),
            fit: None,
            output: swept::output(legacy_boolean(*op), Some(true)),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Sweep { profile, path } => FeatureOperation::Sweep(Box::new(new::Sweep {
            section: new::SweepSection::Profile(selections::state_profile(
                Some(profile),
                sketches,
            )?),
            path: path_selection(path)?,
            controls: new::SweepControls {
                orientation: None,
                twist: None,
                scaling: None,
            },
            guides: Vec::new(),
            extent: None,
            placement: None,
            limits: new::SpineLimits {
                start: None,
                end: None,
            },
            transition: None,
            output: swept::output(LegacyBoolean::NewBody, Some(true)),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Loft {
            sections,
            op,
            solid,
        } => {
            let mut profiles = Vec::new();
            for section in sections {
                profiles.push(new::Section {
                    form: new::SectionForm::Profile(selections::state_profile(
                        Some(section),
                        sketches,
                    )?),
                    flip: None,
                    seam: None,
                    condition: None,
                    trim_support: None,
                    spine_point: None,
                });
            }
            FeatureOperation::Loft(Box::new(new::Loft {
                start: None,
                sections: profiles,
                end: None,
                cross: Vec::new(),
                spine: None,
                guides: Vec::new(),
                correspondence: None,
                shape: new::LoftShape {
                    style: None,
                    max_degree: None,
                    rebuild: None,
                    ruled: None,
                    closed: None,
                    relimit: None,
                    merge_tangent_faces: None,
                    smoothing: None,
                    section_law: None,
                },
                output: swept::output(legacy_boolean(*op), Some(*solid)),
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            }))
        }
        Operation::Contour { .. } => FeatureOperation::SheetMetal(Box::new(sheet::SheetMetal {
            kind: contour(operation, sketches)?,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
    })
}

fn extrude(
    profile: &ProfileRead,
    direction: UnitVector3,
    origin: &ExtrudeOrigin,
    extent: &Extent,
    op: BodyBoolean,
    solid: bool,
    sketches: SketchData<'_>,
) -> Projected<FeatureOperation> {
    let travel = Some(new::ExtrudeDirection::Along {
        direction: Box::new(swept::direction(FeatureDirection3::from(direction))?),
        lengths_along_normal: None,
    });
    let origin = Some(match origin {
        ExtrudeOrigin::ProfilePlane => new::ExtrudeOrigin::ProfilePlane,
        ExtrudeOrigin::Plane(target) => new::ExtrudeOrigin::Plane(plane_of(target)?),
    });
    if drafted(extent) {
        return Err(DRAFT);
    }
    Ok(FeatureOperation::Extrude(Box::new(new::Extrude {
        profile: selections::state_profile(Some(profile), sketches)?,
        loops: None,
        direction: travel,
        origin,
        span: Some(extrude_span(extent)?),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: swept::output(legacy_boolean(op), Some(solid)),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

fn drafted(extent: &Extent) -> bool {
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => side.draft.is_some(),
        Extent::Two { first, second } => first.draft.is_some() || second.draft.is_some(),
    }
}

fn extrude_span(extent: &Extent) -> Projected<Span<Length>> {
    Ok(match extent {
        Extent::One(side) => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(termination(&side.termination)?),
        },
        Extent::Two { first, second } => Span::Between {
            start: Box::new(termination(&second.termination)?),
            end: Box::new(termination(&first.termination)?),
        },
        Extent::Symmetric(side) => match termination(&side.termination)? {
            Limit::Amount(amount) => Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
            },
            Limit::ThroughAll => Span::Between {
                start: Box::new(Limit::ThroughAll),
                end: Box::new(Limit::ThroughAll),
            },
            _ => return Err("the symmetric termination has no symmetric v11 limit"),
        },
    })
}

fn termination(end: &Termination) -> Projected<Limit<Length>> {
    Ok(match end {
        Termination::Blind(length) => Limit::Amount(Dimension::Literal(
            Length::new(length.get()).ok_or("the length is invalid")?,
        )),
        Termination::ThroughAll => Limit::ThroughAll,
        Termination::ToFirst => Limit::Next,
        Termination::Unread => Limit::Unread,
        Termination::ThroughNext => {
            return Err("the next-material exit has no equivalent first-face limit")
        }
        Termination::ToPlane(target) => Limit::ToPlane(plane_of(target)?),
        Termination::ToFace { native } => Limit::ToGeometry {
            target: selections::native(native)?,
            offset: None,
            extend: None,
            far: None,
        },
    })
}

fn plane_of(
    target: &PlaneTarget,
) -> Projected<
    cadmpeg_ir::design::construction::Construction<cadmpeg_ir::design::construction::kinds::Plane>,
> {
    swept::plane(
        target.plane,
        target.native.as_str(),
        Some(match target.source {
            PlaneSource::WorkPlane => PlaneTargetSource::WorkPlane,
            PlaneSource::WorkPoint => PlaneTargetSource::WorkPoint,
            PlaneSource::FaceSurface => PlaneTargetSource::FaceSurface,
        }),
    )
}

fn legacy_boolean(op: BodyBoolean) -> LegacyBoolean {
    match op {
        BodyBoolean::NewBody => LegacyBoolean::NewBody,
        BodyBoolean::Cut => LegacyBoolean::Cut,
        BodyBoolean::Join => LegacyBoolean::Join,
        BodyBoolean::Intersect => LegacyBoolean::Intersect,
    }
}

fn path_selection(path: &PathRead) -> Projected<cadmpeg_ir::design::selection::OrderedSelection> {
    selections::path_read(path)
}

fn kept(side: TrimSide) -> Option<body_ops::Kept<Dimension<bool>>> {
    match side {
        TrimSide::Unread => None,
        TrimSide::Forward => Some(body_ops::Kept::Side {
            side: Dimension::Literal(false),
        }),
        TrimSide::Reverse => Some(body_ops::Kept::Side {
            side: Dimension::Literal(true),
        }),
    }
}

fn move_body(
    bodies: &crate::feature::maps::BodyOperand,
    translation: &cadmpeg_ir::features::geometry::FiniteVector3,
    rotation: Option<&crate::feature::operation::Turn>,
    copies: u32,
) -> Projected<FeatureOperation> {
    let delta = translation.get();
    let components = body_ops::TransformStep::Components {
        frame: None,
        delta: [delta.x, delta.y, delta.z]
            .map(|value| {
                Length::new(value)
                    .map(|value| Some(Dimension::Literal(value)))
                    .ok_or("the translation is invalid")
            })
            .into_iter()
            .collect::<Projected<Vec<_>>>()?
            .try_into()
            .map_err(|_| "the translation has invalid arity")?,
    };
    let rotate = rotation
        .map(|rotation| {
            Ok::<_, &'static str>(body_ops::TransformStep::Rotate {
                axis: swept::axis(rotation.origin, rotation.direction)?,
                angle: Some(Dimension::Literal(rotation.angle)),
            })
        })
        .transpose()?;
    let steps = match rotate {
        Some(rotate) if *translation != cadmpeg_ir::features::geometry::FiniteVector3::ZERO => {
            vec![rotate, components]
        }
        Some(rotate) => vec![components, rotate],
        None => vec![components],
    };
    Ok(FeatureOperation::TransformBodies(Box::new(
        body_ops::TransformBodies {
            bodies: selections::set(selections::state_body(Some(bodies))?)?,
            transformation: body_ops::Transformation {
                steps,
                resolved: None,
            },
            mode: Some(if copies == 0 {
                body_ops::TransformMode::Move
            } else {
                body_ops::TransformMode::Copy {
                    count: Some(Dimension::Literal(copies)),
                    divisions: None,
                }
            }),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        },
    )))
}

fn contour(operation: &Operation, sketches: SketchData<'_>) -> Projected<sheet::SheetMetalKind> {
    let Operation::Contour {
        profile,
        direction,
        distance,
        thickness,
        inside_radius,
        side,
        neutral,
    } = operation
    else {
        return Err("the contour statement was given another operation");
    };
    if neutral.is_some() {
        return Err(NEUTRAL);
    }
    let sketch = match profile {
        ProfileRead::Entities { sketch, .. }
        | ProfileRead::Selection { sketch, .. }
        | ProfileRead::Regions { sketch, .. } => sketch,
        ProfileRead::Native(_) => {
            return Err("the contour profile has no oriented sketch plane");
        }
    };
    let (_, normal, _) = sketches
        .sketches
        .iter()
        .find(|item| &item.id == sketch)
        .and_then(|item| item.placement.resolved())
        .ok_or("the contour sketch plane is unresolved")?;
    let normal =
        UnitVector3::normalized_nonzero(normal).ok_or("the contour normal is degenerate")?;
    let travel = swept::direction(FeatureDirection3::from(*direction))?
        .resolved
        .ok_or("the contour direction is unresolved")?;
    let reversed = if travel == normal {
        false
    } else if travel == normal.reversed() {
        true
    } else {
        return Err("the contour direction differs from both senses of its sketch normal");
    };
    let amount = Length::new(distance.get()).ok_or("the contour span is invalid")?;
    let (start, end) = if reversed {
        (Limit::Amount(Dimension::Literal(amount)), Limit::AtOrigin)
    } else {
        (Limit::AtOrigin, Limit::Amount(Dimension::Literal(amount)))
    };
    let thickness = Some(match *side {
        ContourSide::Centered => Thickness::Symmetric(Dimension::Literal(*thickness)),
        ContourSide::Left => Thickness::OneSide {
            value: Some(Dimension::Literal(*thickness)),
            side: Some(WallSide::Left),
        },
        ContourSide::Right => Thickness::OneSide {
            value: Some(Dimension::Literal(*thickness)),
            side: Some(WallSide::Right),
        },
    });
    let radius = PositiveLength::new(inside_radius.get())
        .map(Dimension::Literal)
        .ok_or("the zero contour radius is outside the v11 radius contract")?;
    Ok(sheet::SheetMetalKind::ContourFlange {
        profile: selections::state_profile(Some(profile), sketches)?,
        edges: None,
        width: None,
        extent: Some(Span::Between {
            start: Box::new(start),
            end: Box::new(end),
        }),
        thickness,
        bend: sheet::BendSpec {
            radius: Some(radius),
            radius_side: Some(sheet::RadiusSide::Inside),
            relief: None,
        },
        vertex_bends: Vec::new(),
        rule: None,
    })
}

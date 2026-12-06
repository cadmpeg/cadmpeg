// SPDX-License-Identifier: Apache-2.0
//! Typed operations stated from the codec's own operation record.
//!
//! Each arm reads the operand in its role. An absent operand stays unread.
//! A kind whose typed form cannot be built stays an unresolved operation of
//! that family.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetal;
use cadmpeg_ir::design::ops::{body as body_ops, swept as new};
use cadmpeg_ir::design::options::{BooleanOp, SymmetricMeasure};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::NonzeroVector3;
use cadmpeg_ir::units::UnitVector3;

use crate::feature::maps::ProfileRead;
use crate::feature::operation::operands::{ChamferSize, HoleEnd};
use crate::feature::operation::{
    BodyBoolean, CombineOp, Extent, ExtrudeOrigin, Operation, PathRead, PlaneTarget, SplitTool,
    Termination, TrimSide,
};

use super::selections::SketchData;
use super::{body, selections, swept, Projected};

mod dressup;
mod sheet_metal;

const DRAFT: &str = "the extrusion draft sign and neutral plane require a source reading";
const NEXT_EXIT: &str = "the body that terminates the next-material exit is not read";

/// The design operation this record states, the loss reason, and whether an
/// absent operand is unknown rather than a default.
pub(super) fn stated(
    operation: &Operation,
    sketches: SketchData<'_>,
) -> (FeatureOperation, Option<String>, bool) {
    let reason = match project(operation, sketches) {
        Ok((stated, mut reasons)) => {
            reasons.extend(missing(operation).map(str::to_owned));
            let partial = !reasons.is_empty() || operation.marks_unstated();
            return (
                stated,
                (!reasons.is_empty()).then(|| reasons.join("; ")),
                partial,
            );
        }
        Err(reason) => reason,
    };
    if reason == sheet_metal::NEUTRAL {
        let mut retry = operation.clone();
        if let Operation::Contour { neutral, .. } = &mut retry {
            if neutral.take().is_none() {
                return (unresolved(operation), Some(reason.to_owned()), false);
            }
            if let Ok((stated, mut reasons)) = project(&retry, sketches) {
                reasons.push(reason.to_owned());
                return (stated, Some(reasons.join("; ")), true);
            }
        }
    }
    (unresolved(operation), Some(reason.to_owned()), false)
}

pub(super) fn stated_with_nodes(
    operation: &Operation,
    nodes: crate::feature::node::Nodes<'_>,
    sketches: SketchData<'_>,
) -> (FeatureOperation, Option<&'static str>, bool) {
    fn complete(
        operation: &Operation,
        nodes: crate::feature::node::Nodes<'_>,
        sketches: SketchData<'_>,
    ) -> bool {
        let dependency = match operation {
            Operation::Bend(bend) => Some((&bend.plate, true)),
            Operation::Corner { bend } => Some((bend, false)),
            _ => None,
        };
        if let Some((id, plate)) = dependency {
            let Some((_, source)) = nodes.stated().find(|(node, _)| &node.id == id) else {
                return false;
            };
            if !matches!(
                (plate, source),
                (true, Operation::AttachedPlate { .. }) | (false, Operation::Bend(_))
            ) {
                return false;
            }
            if !complete(source, nodes, sketches) {
                return false;
            }
        }
        project(operation, sketches).is_ok()
    }
    if matches!(operation, Operation::Bend(_) | Operation::Corner { .. })
        && !complete(operation, nodes, sketches)
    {
        return (
            unresolved(operation),
            Some("the attached sheet-metal dependency is unresolved"),
            false,
        );
    }
    stated(operation, sketches)
}

fn unresolved(operation: &Operation) -> FeatureOperation {
    match operation.family() {
        Some(family) => {
            let mut unresolved = FeatureOperation::unresolved(family);
            if let (
                Operation::Corner { bend },
                FeatureOperation::Unresolved { native_options, .. },
            ) = (operation, &mut unresolved)
            {
                if let Some(id) = cadmpeg_core::text::NonBlankString::new(bend.to_string()) {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("inventor:paired_bend"),
                        cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(id)),
                    );
                }
            }
            unresolved
        }
        None => stored(&[]),
    }
}

fn stored(bodies: &[cadmpeg_ir::ids::BodyId]) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: (!bodies.is_empty()).then(|| bodies.to_vec()),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

/// The operand of the record that its typed operation leaves out.
fn missing(operation: &Operation) -> Option<&'static str> {
    match operation {
        Operation::Chamfer {
            size: ChamferSize::Unread { .. },
            ..
        } => Some("the support side of the chamfer is unresolved"),
        Operation::Hole(hole) if matches!(hole.end, HoleEnd::ThroughNext) => Some(NEXT_EXIT),
        Operation::Thread {
            standard: None,
            designation: Some(_),
            ..
        } => Some("the thread designation has no standard"),
        Operation::MirrorBodies { .. } => {
            Some("the mirror source has no v11 copy or replacement disposition")
        }
        Operation::AttachedPlate {
            attachment: crate::feature::operation::operands::EdgeRead::Native(_),
            ..
        } => Some("the attached plate attachment is unresolved"),
        _ => None,
    }
}

fn extrusion_termination_unread(extent: &Extent) -> bool {
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => {
            matches!(side.termination, Termination::Unread)
        }
        Extent::Two { first, second } => {
            matches!(first.termination, Termination::Unread)
                || matches!(second.termination, Termination::Unread)
        }
    }
}

fn project(
    operation: &Operation,
    sketches: SketchData<'_>,
) -> Projected<(FeatureOperation, Vec<String>)> {
    let value = match operation {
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
        } => return extrude(profile, *direction, origin, extent, *op, *solid, sketches),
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
            output: swept::output(*op, Some(true)),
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
            output: swept::output(BodyBoolean::NewBody, Some(true)),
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
                output: swept::output(*op, Some(*solid)),
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            }))
        }
        Operation::Fillet { sets } => dressup::fillet(sets)?,
        Operation::Chamfer { edges, size, flip } => dressup::chamfer(edges, size, *flip)?,
        Operation::Shell { removed, thickness } => dressup::shell(removed, *thickness)?,
        Operation::Thicken { faces, thickness } => dressup::thicken(faces, *thickness)?,
        Operation::OffsetFaces { faces, distance } => dressup::offset(faces, *distance)?,
        Operation::MoveFaces {
            faces,
            direction,
            distance,
        } => dressup::move_faces(faces, *direction, *distance)?,
        Operation::Hole(hole) => dressup::hole(hole)?,
        Operation::Thread {
            face,
            diameter,
            pitch,
            standard,
            designation,
        } => dressup::thread(
            face,
            *diameter,
            *pitch,
            standard.as_ref(),
            designation.as_ref(),
        )?,
        Operation::MirrorBodies {
            source,
            origin,
            normal,
            plane,
        } => FeatureOperation::Pattern(Box::new(body::patterns::mirrored_bodies(
            source,
            *origin,
            *normal,
            plane.as_deref(),
        )?)),
        Operation::Contour { .. }
        | Operation::Wall { .. }
        | Operation::AttachedPlate { .. }
        | Operation::Bend(_)
        | Operation::Corner { .. }
        | Operation::Unfold { .. }
        | Operation::Refold => FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: sheet_metal::kind(operation, sketches)?,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Stored { bodies, .. } => stored(bodies),
    };
    Ok((value, Vec::new()))
}

fn extrude(
    profile: &ProfileRead,
    direction: UnitVector3,
    origin: &ExtrudeOrigin,
    extent: &Extent,
    op: BodyBoolean,
    solid: bool,
    sketches: SketchData<'_>,
) -> Projected<(FeatureOperation, Vec<String>)> {
    let mut reasons = Vec::new();
    let travel = Some(new::ExtrudeDirection::Along {
        direction: Box::new(swept::direction(NonzeroVector3::from(direction))?),
        lengths_along_normal: None,
    });
    let origin = Some(match origin {
        ExtrudeOrigin::ProfilePlane => new::ExtrudeOrigin::ProfilePlane,
        ExtrudeOrigin::Plane(target) => new::ExtrudeOrigin::Plane(plane_of(target)?),
    });
    if drafted(extent) {
        reasons.push(format!("draft: {DRAFT}"));
    }
    if extrusion_termination_unread(extent) {
        reasons.push("extent: the extrusion termination is unread".to_owned());
    }
    let span = match extrude_span(extent) {
        Ok(span) => Some(span),
        Err(reason) => {
            reasons.push(format!("extent: {reason}"));
            None
        }
    };
    let profile = match selections::state_profile(Some(profile), sketches) {
        Ok(profile) => profile,
        Err(reason) => {
            reasons.push(format!("profile: {reason}"));
            selections::absent()
        }
    };
    Ok((
        FeatureOperation::Extrude(Box::new(new::Extrude {
            profile,
            loops: None,
            direction: travel,
            origin,
            span,
            draft: None,
            fit: None,
            outside: None,
            sheet_cut: None,
            output: swept::output(op, Some(solid)),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        reasons,
    ))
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
    swept::plane(target.plane, target.native.as_str(), Some(target.source))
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
    translation: &cadmpeg_ir::units::FiniteVector3,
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
        Some(rotate) if *translation != cadmpeg_ir::units::FiniteVector3::ZERO => {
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

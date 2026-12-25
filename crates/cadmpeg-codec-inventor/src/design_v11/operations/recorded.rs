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
use cadmpeg_ir::design::options::{
    BodyForm, BooleanOp, ProjectionDirection, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::NonzeroVector3;
use cadmpeg_ir::units::UnitVector3;

use crate::feature::maps::ProfileRead;
use crate::feature::operation::operands::{ChamferSize, HoleEnd};
use crate::feature::operation::{
    CombineOp, DraftHold, Extent, ExtrudeOrigin, Operation, PlaneTarget, SplitFaceTool, SplitTool,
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
#[cfg(test)]
pub(super) fn stated(
    operation: &Operation,
    sketches: SketchData<'_>,
) -> (FeatureOperation, Option<String>, bool) {
    stated_with_nodes(operation, sketches, crate::feature::node::Nodes::EMPTY)
}

pub(super) fn stated_with_nodes(
    operation: &Operation,
    sketches: SketchData<'_>,
    nodes: crate::feature::node::Nodes<'_>,
) -> (FeatureOperation, Option<String>, bool) {
    let reason = match project(operation, sketches, nodes) {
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
            if let Ok((stated, mut reasons)) = project(&retry, sketches, nodes) {
                reasons.push(reason.to_owned());
                return (stated, Some(reasons.join("; ")), true);
            }
        }
    }
    (unresolved(operation), Some(reason.to_owned()), false)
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
        Operation::AttachedPlate {
            attachment: crate::feature::operation::operands::EdgeRead::Native(_),
            ..
        } => Some("the attached plate has an attachment edge outside the v11 wall contract"),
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
        Operation::Draft {
            hold: DraftHold::Face { .. },
            ..
        } => Some("the role of the face that the draft holds is not read"),
        Operation::MirrorBodies { .. } => {
            Some("the mirror source has no v11 copy or replacement disposition")
        }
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
    nodes: crate::feature::node::Nodes<'_>,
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
        Operation::TrimAtSketch {
            targets,
            native,
            curves,
            keep,
        } => body::split_with_method(
            selections::set(selections::state_body(Some(targets))?)?,
            sketch_tool(native, curves)?,
            Some(sketch_projection()),
            kept(*keep),
        ),
        Operation::SplitBody {
            targets,
            tool,
            extend,
        } => {
            let method = match tool {
                SplitTool::Sketch { .. } => sketch_projection(),
                SplitTool::Plane { .. } | SplitTool::Surface { .. } => {
                    body_ops::SplitMethod::Intersect
                }
            };
            let tool = match tool {
                SplitTool::Sketch { native, curves } => sketch_tool(native, curves)?,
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
            body::split_with_method(
                selections::set(selections::state_body(Some(targets))?)?,
                tool,
                Some(method),
                Some(body_ops::Kept::All {
                    form: Some(body_ops::PieceForm::Bodies),
                }),
            )
        }
        Operation::SplitFace { targets, tool } => {
            let (tools, method) = match tool {
                SplitFaceTool::Plane { plane } => (
                    body_ops::SplitTool::Plane(Box::new(swept::datum_plane(plane)?)),
                    Some(body_ops::SplitMethod::Intersect),
                ),
                SplitFaceTool::Sketch { native, curves } => {
                    (sketch_tool(native, curves)?, Some(sketch_projection()))
                }
            };
            body::split_with_method(
                selections::native(targets)?,
                tools,
                method,
                Some(body_ops::Kept::All {
                    form: Some(body_ops::PieceForm::Faces),
                }),
            )
        }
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
        Operation::Patch { profile } => {
            FeatureOperation::Patch(Box::new(cadmpeg_ir::design::ops::surface::Patch {
                bounds: cadmpeg_ir::design::ops::surface::PatchBounds::Profile(
                    selections::state_profile(Some(profile), sketches)?,
                ),
                passing: None,
                planar: None,
                simplified: None,
                output: cadmpeg_ir::design::options::SheetOutput {
                    solid: Some(cadmpeg_ir::design::options::Solidify::Sheet),
                    boolean: Some(cadmpeg_ir::design::options::Boolean::NewBody),
                },
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            }))
        }
        Operation::Extrude {
            profile_normal,
            profile,
            direction,
            origin,
            extent,
            op,
            solid,
            bodies,
        } => {
            let output = swept::output_over_bodies(*op, Some(*solid), bodies)?;
            return extrude(
                profile,
                (*direction, *profile_normal),
                origin,
                extent,
                output,
                sketches,
            );
        }
        Operation::Coil {
            profile,
            helix,
            op,
            options,
        } => FeatureOperation::HelicalSweep(Box::new(new::HelicalSweep {
            section: new::HelicalSection::Profile(selections::state_profile(
                Some(profile),
                sketches,
            )?),
            helix: (**helix).clone(),
            output: swept::output(*op, Some(true)),
            native_options: options.clone(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Revolve {
            profile,
            origin,
            direction,
            angle,
            symmetric,
            op,
            ..
        } => FeatureOperation::Revolve(Box::new(new::Revolve {
            profile: selections::state_profile(Some(profile), sketches)?,
            loops: None,
            axis: Some(swept::axis(*origin, *direction)?),
            span: Some({
                let angle = Angle::new(angle.get()).ok_or("the angle is invalid")?;
                let angle = Dimension::Literal(angle);
                if *symmetric {
                    Span::symmetric(angle, SymmetricMeasure::Total)
                } else {
                    Span::one_side(Limit::Amount(angle))
                }
            }),
            fit: None,
            output: swept::output(*op, Some(true)),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        Operation::Sweep { profile, path, op } => FeatureOperation::Sweep(Box::new(new::Sweep {
            section: new::SweepSection::Profile(selections::state_profile(
                Some(profile),
                sketches,
            )?),
            path: selections::path_read(path)?,
            controls: new::SweepControls {
                orientation: Some(new::SweepOrientation::FollowPath),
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
            output: swept::output(*op, Some(true)),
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
        Operation::Draft {
            faces,
            hold,
            pull,
            angle,
        } => dressup::draft(faces, hold, *pull, *angle)?,
        Operation::Shell {
            removed,
            thickness,
            direction,
            overrides,
        } => dressup::shell(removed, *thickness, *direction, overrides)?,
        Operation::Thicken {
            faces,
            thickness,
            controls,
        } => dressup::thicken(faces, *thickness, *controls)?,
        Operation::OffsetFaces {
            faces,
            distance,
            unread_controls,
        } => dressup::offset(faces, *distance, *unread_controls)?,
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
        Operation::MirrorBodies { source, plane } => {
            FeatureOperation::Pattern(Box::new(body::patterns::mirrored_bodies(source, plane)?))
        }
        Operation::Contour { .. }
        | Operation::Wall { .. }
        | Operation::WallWithUnreadAttachment { .. }
        | Operation::BendWithUnreadLine { .. }
        | Operation::AttachedPlate { .. }
        | Operation::Bend(_)
        | Operation::CornerSeam { .. }
        | Operation::Corner { .. }
        | Operation::Unfold { .. }
        | Operation::Refold => FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: sheet_metal::kind(operation, sketches, nodes)?,
            allowance: None,
            native_options: sheet_metal::native_options(operation)?,
            source_settings: BTreeMap::default(),
        })),
        Operation::Stored { bodies, .. } => stored(bodies),
    };
    let mut value = value;
    if let (Operation::CornerSeam { edges, .. }, FeatureOperation::SheetMetal(sheet)) =
        (operation, &mut value)
    {
        if let Ok(selection) = selections::edges(edges) {
            sheet.native_options.insert(
                cadmpeg_ir::codec_name!("inventor:seam_edges"),
                cadmpeg_ir::design::options::NativeOption::OrderedSelection(selection),
            );
        }
    }
    Ok((value, Vec::new()))
}

fn extrude(
    profile: &ProfileRead,
    direction: (UnitVector3, Option<bool>),
    origin: &ExtrudeOrigin,
    extent: &Extent,
    output: SolidOutput,
    sketches: SketchData<'_>,
) -> Projected<(FeatureOperation, Vec<String>)> {
    let mut reasons = Vec::new();
    let travel = Some(match direction {
        (_, Some(reversed)) => new::ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        },
        (direction, None) => new::ExtrudeDirection::Along {
            direction: Box::new(swept::direction(NonzeroVector3::from(direction))?),
            lengths_along_normal: None,
        },
    });
    let draft = profile_plane_draft(origin, extent, &output);
    let origin = Some(match origin {
        ExtrudeOrigin::ProfilePlane => new::ExtrudeOrigin::ProfilePlane,
        ExtrudeOrigin::Plane(target) => new::ExtrudeOrigin::Plane(plane_of(target)?),
    });
    if draft.is_none() && drafted(extent) {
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
            draft,
            fit: None,
            outside: None,
            sheet_cut: None,
            output,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        })),
        reasons,
    ))
}

/// End draft of a one-sided solid distance extrude from the profile plane.
///
/// The stored taper is the negation of the angle that narrows the outer
/// profile along travel, and the profile section lies in the origin plane.
fn profile_plane_draft(
    origin: &ExtrudeOrigin,
    extent: &Extent,
    output: &SolidOutput,
) -> Option<new::ExtrudeDraft> {
    if !matches!(output.body, Some(BodyForm::Solid)) {
        return None;
    }
    if !matches!(origin, ExtrudeOrigin::ProfilePlane) {
        return None;
    }
    let Extent::One(side) = extent else {
        return None;
    };
    if !matches!(side.termination, Termination::Blind(_)) {
        return None;
    }
    let angle = Angle::new(-side.draft?.get())?;
    Some(new::ExtrudeDraft {
        end: Some(Dimension::Literal(angle)),
        start: None,
        neutral: Some(new::DraftNeutral::Origin),
        holes: None,
    })
}

fn drafted(extent: &Extent) -> bool {
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => side.draft.is_some(),
        Extent::Two { first, second } => first.draft.is_some() || second.draft.is_some(),
    }
}

fn extrude_span(extent: &Extent) -> Projected<Span<Length>> {
    Ok(match extent {
        Extent::One(side) => Span::one_side(termination(&side.termination)?),
        Extent::Two { first, second } => Span::between(
            termination(&second.termination)?,
            termination(&first.termination)?,
        ),
        Extent::Symmetric(side) => match termination(&side.termination)? {
            Limit::Amount(amount) => Span::symmetric(amount, SymmetricMeasure::Total),
            Limit::ThroughAll => Span::between(Limit::ThroughAll, Limit::ThroughAll),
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
        Termination::JoinedFace(face) => Limit::ToGeometry {
            target: selections::faces(face)?,
            offset: None,
            extend: None,
            far: None,
        },
        Termination::ToFace { native, .. } => Limit::ToGeometry {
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

/// The selected sketch curves as the tools of a split.
fn sketch_tool(
    native: &str,
    curves: &[cadmpeg_ir::design::ids::SketchEntityId],
) -> Projected<body_ops::SplitTool> {
    Ok(body_ops::SplitTool::Geometry {
        tools: selections::grouped(
            curves
                .iter()
                .map(|id| Picked::new(PickTarget::SketchEntity(id.clone())))
                .collect(),
            native,
        )?,
        extend: None,
    })
}

fn sketch_projection() -> body_ops::SplitMethod {
    body_ops::SplitMethod::Project(Box::new(ProjectionDirection::SketchNormal))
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

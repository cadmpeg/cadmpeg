// SPDX-License-Identifier: Apache-2.0
//! The operands of a surface, wireframe, or transform feature, stated in its
//! operation.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{
    Kept, Pattern, PatternInstances, PatternSeeds, ScaleFactors, SplitMode, SplitTool, Template,
    TemplateInput, TemplateInstance, TemplateParameter, TransformBodies, TransformMode,
    TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::{FaceSide, Fillet, FilletSection, FilletSet, FilletSize};
use cadmpeg_ir::design::ops::shared::{Law, Locus, MirrorLayout, PatternLayout, Span};
use cadmpeg_ir::design::ops::surface::{
    BridgeEnd, CircleMode, CombineOperand, CurveDefinition, CurveFeature, CurveOffset, ExtendLimit,
    ExtendMethod, FaceReference, Healing, ImplicitSection, ImplicitSweep, LineLength, LineMode,
    OffsetMeasure, PatchBounds, PatchEdge, SplineCurve, SplinePoint,
};
use cadmpeg_ir::design::ops::swept::{
    Correspondence, CouplingMode, ExtrudeDirection, Guide, Helix, HelixLaw, HelixShape, HelixStart,
    Loft, LoftShape, Revolve, Seam, Section, SectionForm, Spine, SpineLimits, Sweep, SweepControls,
    SweepGuide, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, NativeOptions, ProjectionDirection, SectionCondition,
    SolidOutput, Support,
};
use cadmpeg_ir::design::selection::{
    Continuity, MemberOrder, Propagation, Selection, SelectionRule,
};
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonZeroReal};

use super::limit;
use crate::design_v11::operations;
use crate::design_v11::selections::{self, construction, construction_on, Field, Reach};
use crate::operation::shape::{
    Border, CircleInput, Contact, FitPoint, Heading, KeptPieces, Motion, OptionValue, Shape,
    ShapeOperands, Spread, Supported, SweptLine, SweptSection, Turning, Wire,
};
use crate::operation::{Effect, ScalarKind, Target};

/// State `stated` in `operation`, whose class establishes its kind.
pub(super) fn bind(
    operation: &mut FeatureOperation,
    stated: &ShapeOperands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    let mut options = self::options(&stated.options, reach)?;
    if let Some(shape) = &stated.shape {
        state(operation, shape, &mut options, reach)?;
    }
    hold(operation, options);
    Ok(())
}

/// Add `options` to those of `operation`.
pub(super) fn hold(operation: &mut FeatureOperation, options: NativeOptions) {
    if let Some(held) = native_options(operation) {
        held.extend(options);
    }
}

/// The options `stated`, by name. A blank name states no option.
pub(super) fn options(
    stated: &[(String, OptionValue)],
    reach: Reach<'_>,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::new();
    for (name, value) in stated {
        if let Some(key) = key(name) {
            options.insert(key, option(value, reach)?);
        }
    }
    Ok(options)
}

fn key(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), name)
}

fn option(value: &OptionValue, reach: Reach<'_>) -> Result<NativeOption, CodecError> {
    let integer = |value: &i32| NativeOption::Integer(Dimension::Literal(i64::from(*value)));
    Ok(match value {
        OptionValue::Integers(values) => match values.as_slice() {
            [value] => integer(value),
            values => NativeOption::List(values.iter().map(integer).collect()),
        },
        OptionValue::Text(text) => NativeOption::Text(Dimension::Literal(text.clone())),
        OptionValue::Records(targets) => {
            NativeOption::OrderedSelection(reach.records(targets, Field::Any)?)
        }
        OptionValue::Values(values) => match values.as_slice() {
            [value] => stored(value),
            values => NativeOption::List(values.iter().map(stored).collect()),
        },
    })
}

fn stored((id, kind): &(ParameterId, ScalarKind)) -> NativeOption {
    let id = id.clone();
    match kind {
        ScalarKind::Length => NativeOption::Length(Dimension::Parameter(id)),
        ScalarKind::Angle => NativeOption::Angle(Dimension::Parameter(id)),
        ScalarKind::Real => NativeOption::Real(Dimension::Parameter(id)),
        ScalarKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
    }
}

/// The options of an operation whose operands have some.
pub(in crate::design_v11) fn native_options(
    operation: &mut FeatureOperation,
) -> Option<&mut NativeOptions> {
    Some(match operation {
        FeatureOperation::Datum(of) => &mut of.native_options,
        FeatureOperation::Extrude(of) => &mut of.native_options,
        FeatureOperation::Revolve(of) => &mut of.native_options,
        FeatureOperation::Sweep(of) => &mut of.native_options,
        FeatureOperation::ImplicitSweep(of) => &mut of.native_options,
        FeatureOperation::Loft(of) => &mut of.native_options,
        FeatureOperation::TransformBodies(of) => &mut of.native_options,
        FeatureOperation::Pattern(of) => &mut of.native_options,
        FeatureOperation::Patch(of) => &mut of.native_options,
        FeatureOperation::Knit(of) => &mut of.native_options,
        FeatureOperation::Extract(of) => &mut of.native_options,
        FeatureOperation::Extend(of) => &mut of.native_options,
        FeatureOperation::Offset(of) => &mut of.native_options,
        FeatureOperation::Split(of) => &mut of.native_options,
        FeatureOperation::Fillet(of) => &mut of.native_options,
        FeatureOperation::Chamfer(of) => &mut of.native_options,
        FeatureOperation::SheetMetal(of) => &mut of.native_options,
        FeatureOperation::Hole(of) => &mut of.native_options,
        FeatureOperation::Thread(of) => &mut of.native_options,
        FeatureOperation::Curve(of) => &mut of.native_options,
        FeatureOperation::TemplateInstance(of) => &mut of.native_options,
        FeatureOperation::Stored { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. }
        | FeatureOperation::Native { native_options, .. } => native_options,
        _ => return None,
    })
}

fn state(
    operation: &mut FeatureOperation,
    shape: &Shape,
    options: &mut NativeOptions,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match (shape, &mut *operation) {
        (
            Shape::Extrude {
                profile,
                direction,
                reversed,
                ends,
            },
            FeatureOperation::Extrude(extrude),
        ) => {
            extrude.profile = reach.one(profile, Field::Profile)?;
            if let Some(direction) = direction {
                extrude.direction = Some(course(direction, *reversed, reach)?);
            }
            if let Some(ends) = ends {
                extrude.span = Some(Span::Between {
                    start: Box::new(limit(&ends.start, reach)?),
                    end: Box::new(limit(&ends.end, reach)?),
                });
            }
        }
        (Shape::Patch(borders), FeatureOperation::Patch(patch)) => {
            patch.bounds = PatchBounds::Loops {
                outer: borders
                    .iter()
                    .map(|border| {
                        Ok(PatchEdge {
                            curve: reach.one(&border.curve, Field::Path)?,
                            condition: condition(border, reach)?,
                        })
                    })
                    .collect::<Result<_, CodecError>>()?,
                inner: Vec::new(),
            };
        }
        (
            Shape::Join {
                elements,
                tolerance,
                simplify,
                healed,
            },
            FeatureOperation::Knit(knit),
        ) => {
            knit.elements = several(elements, reach)?;
            knit.tolerance = parameter(tolerance.as_ref());
            knit.simplify = simplify.map(Dimension::Literal);
            knit.healing = healed.as_ref().map(|healed| Healing {
                objective: parameter(healed.objective.as_ref()),
                tangency: parameter(healed.tangency.as_ref()),
                tangency_objective: parameter(healed.tangency_objective.as_ref()),
                frozen: None,
            });
        }
        (
            Shape::Extract {
                elements,
                spread,
                inverse,
            },
            FeatureOperation::Extract(extract),
        ) => {
            extract.reversed = inverse.then_some(true);
            extract.source = match spread {
                None => reach.records(elements, Field::Geometry)?,
                Some(Spread::Nearest) => match key("nearest") {
                    Some(nearest) => reach.rule(elements, SelectionRule::Native(nearest), None)?,
                    None => reach.records(elements, Field::Geometry)?,
                },
                Some(Spread::Border) => reach.rule(elements, SelectionRule::Boundary, None)?,
                Some(Spread::Propagated(propagation)) => {
                    reach.rule(elements, SelectionRule::Explicit, Some(propagation.clone()))?
                }
            };
        }
        (
            Shape::Extrapolate {
                edges,
                length,
                contact,
            },
            FeatureOperation::Extend(extend),
        ) => {
            extend.edges = reach.records(edges, Field::Geometry)?;
            extend.limit = parameter(length.as_ref()).map(ExtendLimit::Distance);
            extend.method = match contact {
                Some(Contact::Tangent) => Some(ExtendMethod::Tangent),
                Some(Contact::Curvature) => Some(ExtendMethod::Curvature),
                Some(Contact::Point) | None => None,
            };
        }
        (Shape::Offset { surface, distance }, FeatureOperation::Offset(offset)) => {
            for set in &mut offset.sets {
                set.faces = reach.one(surface, Field::Geometry)?;
                set.distance.clone_from(distance);
            }
        }
        (
            Shape::Split {
                elements,
                tools,
                kept: pieces,
            },
            FeatureOperation::Split(split),
        ) => {
            let SplitMode::ByTools {
                targets,
                tools: stated,
                kept,
                ..
            } = &mut split.mode
            else {
                return Ok(());
            };
            if !elements.is_empty() {
                *targets = Some(reach.records(elements, Field::BodyOrFace)?);
            }
            match tools.as_slice() {
                [] => {}
                [plane] if plane.is_plane() => {
                    *stated = SplitTool::Plane(Box::new(on(plane, reach)?));
                }
                tools => {
                    // A datum alone is no geometry that cuts.
                    let field = match tools {
                        [_] => Field::Geometry,
                        _ => Field::Any,
                    };
                    *stated = SplitTool::Geometry {
                        tools: reach.records(tools, field)?,
                        extend: None,
                    };
                }
            }
            *kept = pieces.map(|pieces| match pieces {
                KeptPieces::Both => Kept::All { form: None },
                KeptPieces::Side { against } => Kept::Side {
                    side: Dimension::Literal(against),
                },
            });
        }
        (Shape::Trim { elements, sides }, FeatureOperation::Split(split)) => {
            split.mode = SplitMode::Mutual {
                elements: several(elements, reach)?,
                kept: sides.as_ref().map(|sides| Kept::Side {
                    side: sides
                        .iter()
                        .map(|side| side.map(Dimension::Literal))
                        .collect(),
                }),
            };
        }
        (shape, _) => {
            if let Some(built) = build(shape, options, reach)? {
                *operation = built;
            }
        }
    }
    Ok(())
}

/// The operation of a class whose operands state its kind.
fn build(
    shape: &Shape,
    options: &mut NativeOptions,
    reach: Reach<'_>,
) -> Result<Option<FeatureOperation>, CodecError> {
    Ok(Some(match shape {
        Shape::Revolve {
            profile,
            axis,
            turn,
        } => FeatureOperation::Revolve(Box::new(Revolve {
            profile: reach.one(profile, Field::Profile)?,
            loops: None,
            axis: match axis {
                Some(Turning::Element(line)) => Some(on(line, reach)?),
                Some(Turning::Sketch(pick)) => reach
                    .sketch(&pick.sketch, pick.target.clone())?
                    .map(construction_on),
                None => None,
            },
            span: turn.clone(),
            fit: None,
            output: sheet(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Shape::Sweep {
            profile,
            path,
            guides,
            limits,
        } => FeatureOperation::Sweep(Box::new(Sweep {
            section: SweepSection::Profile(reach.one(profile, Field::Profile)?),
            path: reach.one(path, Field::Path)?,
            controls: SweepControls {
                orientation: None,
                twist: None,
                scaling: None,
            },
            guides: guides
                .iter()
                .map(|guide| {
                    Ok(SweepGuide {
                        path: reach.one(guide, Field::Path)?,
                        extent: None,
                    })
                })
                .collect::<Result<_, CodecError>>()?,
            extent: None,
            placement: None,
            limits: relimits(limits, reach)?,
            transition: None,
            output: sheet(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Shape::ImplicitSweep {
            section,
            spine,
            limits,
            solution,
        } => FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
            section: section_of(section, reach)?,
            spine: spine
                .as_ref()
                .map(|spine| reach.one(spine, Field::Path))
                .transpose()?,
            limits: relimits(limits, reach)?,
            solution: *solution,
            corner: None,
            output: sheet(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Shape::Loft {
            sections,
            guides,
            spine,
            coupling,
            solid,
        } => FeatureOperation::Loft(Box::new(loft(
            sections,
            guides,
            spine.as_ref(),
            *coupling,
            *solid,
            reach,
        )?)),
        Shape::Transform {
            element,
            in_place,
            motion,
        } => transform(element, *in_place, motion, options, reach)?,
        Shape::Blend {
            faces: [first, second],
            radius,
        } => {
            let side = |target| {
                Ok::<_, CodecError>(FaceSide {
                    faces: reach.one(target, Field::Geometry)?,
                    hold: None,
                })
            };
            FeatureOperation::Fillet(Box::new(Fillet {
                sets: vec![FilletSet::Faces {
                    first: side(first)?,
                    second: Box::new(side(second)?),
                    section: FilletSection {
                        size: parameter(radius.as_ref()).map(FilletSize::Radius),
                        profile: None,
                        weight: None,
                    },
                    spine: None,
                    near: None,
                    trim: None,
                }],
                controls: operations::blend_controls(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
        Shape::Wire(wire) => FeatureOperation::Curve(Box::new(CurveFeature {
            definition: curve(wire, reach)?,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Shape::Template(template) => {
            FeatureOperation::TemplateInstance(Box::new(TemplateInstance {
                template: Template {
                    name: template.name.clone(),
                    library: None,
                    variant: None,
                },
                inputs: template
                    .inputs
                    .iter()
                    .map(|(role, target)| {
                        Ok(TemplateInput {
                            role: role.clone(),
                            reference: reach.one(target, Field::Any)?,
                        })
                    })
                    .collect::<Result<_, CodecError>>()?,
                parameters: template
                    .parameters
                    .iter()
                    .map(|(role, parameter)| TemplateParameter {
                        role: role.clone(),
                        parameter: parameter.clone(),
                    })
                    .collect(),
                members: Vec::new(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
        Shape::Extrude { .. }
        | Shape::Patch(_)
        | Shape::Join { .. }
        | Shape::Extract { .. }
        | Shape::Extrapolate { .. }
        | Shape::Offset { .. }
        | Shape::Split { .. }
        | Shape::Trim { .. } => return Ok(None),
    }))
}

const fn sheet() -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Sheet),
        boolean: Some(Boolean::NewBody),
    }
}

fn parameter<T>(id: Option<&ParameterId>) -> Option<Dimension<T>> {
    id.cloned().map(Dimension::Parameter)
}

/// The selection of `targets` for a feature that joins or trims two or more
/// elements. One stored element is the seed of a rule that adds no other.
fn several<O: MemberOrder>(
    targets: &[Target],
    reach: Reach<'_>,
) -> Result<Selection<O>, CodecError> {
    match targets {
        [_] => reach.rule(targets, SelectionRule::Explicit, Some(Propagation::Off)),
        _ => reach.records(targets, Field::Geometry),
    }
}

fn related<K: ConstructionKind>(
    target: &Target,
    relation: Relation,
    reversed: Option<bool>,
    reach: Reach<'_>,
) -> Result<Construction<K>, CodecError> {
    Ok(construction(input(target, relation, reversed, reach)?))
}

fn input(
    target: &Target,
    relation: Relation,
    reversed: Option<bool>,
    reach: Reach<'_>,
) -> Result<ConstructionInput, CodecError> {
    let picks = reach.one(target, Field::Any)?;
    Ok(ConstructionInput {
        role: Some(whole(relation)),
        reference: Some(InputReference::Picks(picks)),
        value: None,
        reversed,
    })
}

const fn whole(relation: Relation) -> InputRole {
    InputRole {
        subject: Subject::Whole,
        relation,
    }
}

/// The element that lies on `target`.
pub(super) fn on<K: ConstructionKind>(
    target: &Target,
    reach: Reach<'_>,
) -> Result<Construction<K>, CodecError> {
    related(target, Relation::Coincident, None, reach)
}

fn on_each<K: ConstructionKind>(
    target: Option<&Target>,
    reach: Reach<'_>,
) -> Result<Option<Construction<K>>, CodecError> {
    target.map(|target| on(target, reach)).transpose()
}

/// The direction of an extrude.
pub(super) fn course(
    direction: &Heading,
    reversed: Option<bool>,
    reach: Reach<'_>,
) -> Result<ExtrudeDirection, CodecError> {
    Ok(match heading(direction, reversed, reach)? {
        Some(direction) => ExtrudeDirection::Along {
            direction: Box::new(direction),
            lengths_along_normal: None,
        },
        None => ExtrudeDirection::ProfileNormal {
            reversed: reversed.map(Dimension::Literal),
        },
    })
}

/// The constructed direction. `None` along the normal of the profile.
fn heading(
    heading: &Heading,
    reversed: Option<bool>,
    reach: Reach<'_>,
) -> Result<Option<Construction<kinds::Direction>>, CodecError> {
    let along = |target, relation| related(target, relation, reversed, reach).map(Some);
    match heading {
        Heading::Profile => Ok(None),
        Heading::Element(target) => along(target, Relation::Parallel),
        Heading::Tangent(target) => along(target, Relation::Tangent),
        Heading::Vector(components) => {
            let sign = if reversed == Some(true) { -1.0 } else { 1.0 };
            let [x, y, z] = components.map(|component| {
                Dimension::Literal(FiniteReal::new(sign * component.get()).unwrap_or(component))
            });
            Ok(Some(construction(ConstructionInput {
                role: Some(whole(Relation::Coordinates)),
                reference: None,
                value: Some(ScalarDimension::Components { x, y, z }),
                reversed: None,
            })))
        }
        Heading::Components { components, frame } => {
            let [x, y, z] = components.each_ref().map(|id| {
                if reversed == Some(true) {
                    Dimension::Negated(id.clone())
                } else {
                    Dimension::Parameter(id.clone())
                }
            });
            let reference = frame
                .as_ref()
                .map(|frame| reach.one(frame, Field::Any))
                .transpose()?;
            Ok(Some(construction(ConstructionInput {
                role: Some(whole(Relation::Coordinates)),
                reference: reference.map(InputReference::Picks),
                value: Some(ScalarDimension::Components { x, y, z }),
                reversed: None,
            })))
        }
    }
}

fn relimits(
    [start, end]: &[Option<Target>; 2],
    reach: Reach<'_>,
) -> Result<SpineLimits, CodecError> {
    let end_at = |target: &Option<Target>| {
        target
            .as_ref()
            .map(|target| reach.one(target, Field::Limit))
            .transpose()
    };
    Ok(SpineLimits {
        start: end_at(start)?,
        end: end_at(end)?,
    })
}

fn section_of(section: &SweptSection, reach: Reach<'_>) -> Result<ImplicitSection, CodecError> {
    Ok(match section {
        SweptSection::Line { line, lengths } => ImplicitSection::Line {
            mode: match line {
                SweptLine::TwoGuides([first, second]) => LineMode::TwoGuides {
                    first: reach.one(first, Field::Path)?,
                    second: reach.one(second, Field::Path)?,
                },
                SweptLine::Surface {
                    guide,
                    surface,
                    angle,
                } => LineMode::Surface {
                    guide: reach.one(guide, Field::Path)?,
                    reference: FaceReference::Faces(reach.one(surface, Field::Geometry)?),
                    from: None,
                    angle: parameter(angle.as_ref()).map(Law::Constant),
                },
                SweptLine::Direction {
                    guide,
                    direction,
                    angle,
                } => LineMode::Direction {
                    guide: reach.one(guide, Field::Path)?,
                    direction: heading(direction, None, reach)?.ok_or_else(|| {
                        CodecError::malformed("a CATIA draft direction names no element")
                    })?,
                    from: None,
                    angle: parameter(angle.as_ref()).map(Law::Constant),
                },
            },
            lengths: lengths.each_ref().map(|length| {
                parameter(length.as_ref()).map(|of| LineLength::Law(Law::Constant(of)))
            }),
        },
        SweptSection::Circle { center, radius } => {
            ImplicitSection::Circle(CircleMode::CenterRadius {
                center: reach.one(center, Field::Path)?,
                radius: parameter(radius.as_ref()).map(Law::Constant),
            })
        }
    })
}

fn support(target: &Target, reach: Reach<'_>) -> Result<Option<Support>, CodecError> {
    Ok(Some(Support::Faces(reach.one(target, Field::Geometry)?)))
}

fn condition(border: &Border, reach: Reach<'_>) -> Result<Option<SectionCondition>, CodecError> {
    let Some(Supported {
        support: target,
        contact,
        tension,
    }) = &border.supported
    else {
        return Ok(None);
    };
    let support = support(target, reach)?;
    let weight = parameter(tension.as_ref());
    Ok(Some(match contact {
        Contact::Point => SectionCondition::Free { support },
        Contact::Tangent => SectionCondition::Tangent {
            support,
            weight,
            flip: None,
        },
        Contact::Curvature => SectionCondition::Curvature {
            support,
            weight,
            flip: None,
        },
    }))
}

fn loft(
    sections: &[Border],
    guides: &[Target],
    spine: Option<&Target>,
    coupling: Option<u32>,
    solid: Option<Effect>,
    reach: Reach<'_>,
) -> Result<Loft, CodecError> {
    let mode = match coupling {
        Some(1) => Some(CouplingMode::Ratio),
        Some(2) => Some(CouplingMode::Tangency),
        Some(3) => Some(CouplingMode::TangencyThenCurvature),
        Some(4) => Some(CouplingMode::Vertices),
        _ => None,
    };
    Ok(Loft {
        start: None,
        sections: sections
            .iter()
            .map(|section| {
                let seam = section
                    .closing
                    .as_ref()
                    .map(|point| reach.one(point, Field::Any))
                    .transpose()?;
                Ok(Section {
                    form: SectionForm::Profile(reach.one(&section.curve, Field::Profile)?),
                    flip: section.reversed.map(Dimension::Literal),
                    seam: seam.map(Seam::Vertex),
                    condition: condition(section, reach)?,
                    trim_support: None,
                    spine_point: None,
                })
            })
            .collect::<Result<_, CodecError>>()?,
        end: None,
        cross: Vec::new(),
        spine: spine
            .map(|spine| {
                Ok::<_, CodecError>(Spine::Path {
                    path: reach.one(spine, Field::Path)?,
                    controls: Box::new(SweepControls {
                        orientation: None,
                        twist: None,
                        scaling: None,
                    }),
                })
            })
            .transpose()?,
        guides: guides
            .iter()
            .map(|guide| {
                Ok(Guide {
                    path: reach.one(guide, Field::Path)?,
                    tangency: None,
                    influence: None,
                })
            })
            .collect::<Result<_, CodecError>>()?,
        correspondence: mode.map(|mode| Correspondence {
            mode: Some(mode),
            connectors: Vec::new(),
        }),
        shape: LoftShape {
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
        output: solid.map_or_else(sheet, |effect| SolidOutput {
            body: None,
            boolean: Some(operations::boolean(effect, reach.place)),
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

/// A transform copies its element, or moves the body that lists it where it
/// selects that body's solid.
fn transform(
    element: &Target,
    in_place: bool,
    motion: &Motion,
    options: &mut NativeOptions,
    reach: Reach<'_>,
) -> Result<FeatureOperation, CodecError> {
    let in_place = in_place && matches!(reach.place, selections::Place::Body { .. });
    let bodies = if in_place {
        selections::own_body(reach.place)?
    } else {
        reach.one(element, Field::Body)?
    };
    let step = match motion {
        Motion::MirrorPlane(plane) if !in_place => {
            return Ok(FeatureOperation::Pattern(Box::new(Pattern {
                seeds: PatternSeeds::Bodies { bodies, join: None },
                layout: PatternLayout::Mirror(MirrorLayout {
                    plane: on(plane, reach)?,
                    stitch_tolerance: None,
                }),
                instances: PatternInstances::Implicit(Vec::new()),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })));
        }
        Motion::MirrorPlane(plane) => {
            let plane = option(&OptionValue::Records(vec![plane.clone()]), reach)?;
            options.extend(key("Reference").map(|key| (key, plane)));
            TransformStep::Native(cadmpeg_core::nonblank_literal!("catia:symmetry"))
        }
        Motion::Translate {
            direction,
            distance,
        } => TransformStep::Translate {
            direction: heading(direction, None, reach)?.ok_or_else(|| {
                CodecError::malformed("a CATIA translation direction names no element")
            })?,
            distance: Some(Dimension::Parameter(distance.clone())),
        },
        Motion::PointToPoint { from, to } => TransformStep::PointToPoint {
            from: on(from, reach)?,
            to: on(to, reach)?,
        },
        Motion::Rotate { axis, angle } => TransformStep::Rotate {
            axis: on(axis, reach)?,
            angle: Some(Dimension::Parameter(angle.clone())),
        },
        Motion::MirrorLine(line) => TransformStep::Rotate {
            axis: on(line, reach)?,
            angle: Some(Dimension::Literal(Angle::HALF_TURN)),
        },
        Motion::MirrorPoint(center) => TransformStep::Scale {
            center: Some(Locus::Point(Box::new(on(center, reach)?))),
            factors: FiniteReal::new(-1.0)
                .and_then(NonZeroReal::from_finite)
                .map(|factor| ScaleFactors::Uniform(Dimension::Literal(factor))),
        },
        Motion::ScalePoint { center, ratio } => TransformStep::Scale {
            center: Some(Locus::Point(Box::new(on(center, reach)?))),
            factors: Some(ScaleFactors::Uniform(Dimension::Parameter(ratio.clone()))),
        },
        Motion::ScalePlane { plane, ratio } => TransformStep::Scale {
            center: None,
            factors: Some(ScaleFactors::PerAxis {
                factors: [
                    Some(Dimension::Literal(NonZeroReal::ONE)),
                    Some(Dimension::Literal(NonZeroReal::ONE)),
                    Some(Dimension::Parameter(ratio.clone())),
                ],
                frame: Some(Box::new(on(plane, reach)?)),
            }),
        },
        Motion::FrameToFrame { from, to } => TransformStep::FrameToFrame {
            from: on(from, reach)?,
            to: on(to, reach)?,
        },
    };
    Ok(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            bodies,
            transformation: Transformation {
                steps: vec![step],
                resolved: None,
            },
            mode: Some(if in_place {
                TransformMode::Move
            } else {
                TransformMode::Copy {
                    count: Some(Dimension::Literal(1)),
                    divisions: Some(Dimension::Literal(1)),
                }
            }),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    )))
}

fn circle(
    inputs: &[CircleInput],
    reach: Reach<'_>,
) -> Result<Construction<kinds::Curve>, CodecError> {
    let inputs = inputs
        .iter()
        .map(|stated| match stated {
            CircleInput::Center(target) => Ok(ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Origin,
                    relation: Relation::Coincident,
                }),
                ..input(target, Relation::Coincident, None, reach)?
            }),
            CircleInput::On(target) => input(target, Relation::Coincident, None, reach),
            CircleInput::Tangent(target) => input(target, Relation::Tangent, None, reach),
            CircleInput::RadiusTo(target) => input(target, Relation::Radius, None, reach),
            CircleInput::Radius(radius) => Ok(ConstructionInput {
                role: Some(whole(Relation::Radius)),
                reference: None,
                value: Some(ScalarDimension::Length(Dimension::Parameter(
                    radius.clone(),
                ))),
                reversed: None,
            }),
        })
        .collect::<Result<_, CodecError>>()?;
    Ok(Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    })
}

fn fit_point(point: &FitPoint, reach: Reach<'_>) -> Result<SplinePoint, CodecError> {
    Ok(SplinePoint {
        point: on(&point.point, reach)?,
        tangent: match &point.tangent {
            Some(tangent) => heading(tangent, None, reach)?,
            None => None,
        },
        tension: parameter(point.tension.as_ref()),
    })
}

fn curve(wire: &Wire, reach: Reach<'_>) -> Result<CurveDefinition, CodecError> {
    Ok(match wire {
        Wire::Intersection([first, second]) => CurveDefinition::Intersection {
            first: each(first, reach)?,
            second: each(second, reach)?,
        },
        Wire::Projection {
            source,
            onto,
            normal,
            along,
        } => CurveDefinition::Projection {
            source: each(source, reach)?,
            onto: each(onto, reach)?,
            direction: match along {
                _ if *normal => Some(ProjectionDirection::SurfaceNormal),
                Some(along) => heading(along, None, reach)?.map(ProjectionDirection::Along),
                None => None,
            },
        },
        Wire::Combined([first, second]) => {
            let operand = |target| {
                Ok::<_, CodecError>(CombineOperand {
                    curve: reach.one(target, Field::Path)?,
                    direction: None,
                })
            };
            CurveDefinition::Combined {
                first: operand(first)?,
                second: operand(second)?,
                nearest: None,
            }
        }
        Wire::Helix {
            axis,
            start,
            pitch,
            height,
        } => CurveDefinition::Helix(Helix {
            placement: construction(ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::ZAxis,
                    relation: Relation::Coincident,
                }),
                ..input(axis, Relation::Coincident, None, reach)?
            }),
            start: Some(HelixStart::Point(on(start, reach)?)),
            shape: HelixShape::Helix {
                law: Some(HelixLaw::PitchHeight {
                    pitch: parameter(pitch.as_ref()),
                    height: parameter(height.as_ref()),
                }),
                taper: None,
            },
            hand: None,
        }),
        Wire::Spline {
            points,
            closed,
            support,
        } => CurveDefinition::Spline(SplineCurve {
            points: points
                .iter()
                .map(|point| fit_point(point, reach))
                .collect::<Result<_, CodecError>>()?,
            closed: closed.map(Dimension::Literal),
            support: support
                .as_ref()
                .map(|support| reach.one(support, Field::Any))
                .transpose()?,
        }),
        Wire::Circle(inputs) => CurveDefinition::Constructed(circle(inputs, reach)?),
        Wire::Corner { arc, trim } => CurveDefinition::Corner {
            arc: circle(arc, reach)?,
            trim: trim.map(Dimension::Literal),
        },
        Wire::Parallel {
            curve,
            support,
            offset,
            geodesic,
        } => CurveDefinition::Offset {
            curve: reach.one(curve, Field::Path)?,
            support: reach.one(support, Field::Any)?,
            offset: offset
                .clone()
                .map(|offset| CurveOffset::Law(Law::Constant(offset))),
            measure: geodesic.map(|geodesic| {
                if geodesic {
                    OffsetMeasure::Geodesic
                } else {
                    OffsetMeasure::Euclidean
                }
            }),
            corner: None,
            smoothing: None,
        },
        Wire::Connection(ends) => {
            let end = |stated: &crate::operation::shape::Connected| {
                Ok::<_, CodecError>(BridgeEnd {
                    curve: reach.one(&stated.curve, Field::Path)?,
                    at: on_each(stated.at.as_ref(), reach)?,
                    continuity: stated.contact.map(|contact| match contact {
                        Contact::Point => Continuity::G0,
                        Contact::Tangent => Continuity::G1,
                        Contact::Curvature => Continuity::G2,
                    }),
                    tension: parameter(stated.tension.as_ref()),
                    reversed: None,
                })
            };
            let [first, second] = &**ends;
            CurveDefinition::Bridge {
                ends: [end(first)?, end(second)?],
            }
        }
        Wire::Smoothed {
            curve,
            deviation,
            tangency,
        } => CurveDefinition::Smoothed {
            curve: reach.one(curve, Field::Path)?,
            max_deviation: parameter(deviation.as_ref()),
            tangency_threshold: parameter(tangency.as_ref()),
            curvature_ratio: None,
            continuity: None,
        },
    })
}

/// The selection of the elements `targets`, which stays unread where there are
/// none.
fn each<O: MemberOrder>(targets: &[Target], reach: Reach<'_>) -> Result<Selection<O>, CodecError> {
    if targets.is_empty() {
        return Ok(selections::unread(reach.place.anchor()));
    }
    reach.records(targets, Field::Any)
}

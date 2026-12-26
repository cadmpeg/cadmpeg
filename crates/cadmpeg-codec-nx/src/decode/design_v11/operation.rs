// SPDX-License-Identifier: Apache-2.0
//! The design operation of each NX operation.
//!
//! An operation whose label establishes its construction is typed. An operand
//! the decoder does not read is `Unread` where the field has such a form, and
//! otherwise absent with the feature marked `unstated` (§5.10). A construction
//! states `Unresolved` where its typed form needs an operand that has no
//! unread form.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, ConstructionKind, FrameValue,
    InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::{ParameterId, SketchId};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::{DeleteFaces, Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Draft, DraftAngle, DraftSet, FaceSide, Fillet,
    FilletSection, FilletSet, FilletSize, Offset, OffsetResult, OffsetSet, ShellFeature, Thicken,
    Thread, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, Limit, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun,
    RadialDimension, RunSides, Spacing, Span,
};
use cadmpeg_ir::design::ops::sketch::TextContent;
use cadmpeg_ir::design::ops::surface::{
    BridgeEnd, CombineOperand, CurveDefinition, CurveFeature, Extend, Patch, PatchBounds,
    PatchEdge, TextCurve,
};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, Primitive, PrimitiveShape, Revolve, Rib, SectionShape, SpineLimits,
    Sweep, SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SheetOutput, SolidOutput,
    SymmetricMeasure, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, InteriorAngle, Length, PositiveLength, SlopeAngle};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::Tolerances;

use crate::native::expression_parameter_id;
use crate::native::operation::{
    Block, ChamferRecord, Cylinder, DatumKind, Definition, DraftRecord, Extrude as ExtrudeRecord,
    ExtrudeForm, FaceOperand, Operation, PrimitiveMode, Revolve as RevolveRecord, Sphere,
    Sweep as SweepRecord, SymbolicThread, ThickenSide, WaveSource,
};
use crate::om::feature_constructions::{
    FeatureBooleanMode, ResolvedChamfer, ResolvedExtrudeLimit, ResolvedExtrudeLimits,
    ResolvedPattern, ResolvedThicken,
};

mod body;
mod hole;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operands {
    Read,
    InputUnread,
    PartlyRead,
}

pub(super) struct Stated {
    pub(super) operation: FeatureOperation,
    pub(super) operands: Operands,
    pub(super) bound: BTreeSet<String>,
}

impl Stated {
    const fn new(operation: FeatureOperation, operands: Operands) -> Self {
        Self {
            operation,
            operands,
            bound: BTreeSet::new(),
        }
    }

    const fn read(operation: FeatureOperation) -> Self {
        Self::new(operation, Operands::Read)
    }

    const fn input_unread(operation: FeatureOperation) -> Self {
        Self::new(operation, Operands::InputUnread)
    }

    const fn partly_read(operation: FeatureOperation) -> Self {
        Self::new(operation, Operands::PartlyRead)
    }
}

pub(super) struct ParameterIndex<'a> {
    lengths: BTreeSet<&'a ParameterId>,
    by_name: BTreeMap<&'a str, Option<&'a DesignParameter>>,
}

impl<'a> ParameterIndex<'a> {
    pub(super) fn new(parameters: &'a [DesignParameter]) -> Self {
        let mut lengths = BTreeSet::new();
        let mut by_name = BTreeMap::<&'a str, Option<&'a DesignParameter>>::new();
        for parameter in parameters {
            if parameter.kind == Some(ValueKind::Quantity(Quantity::LENGTH)) {
                lengths.insert(&parameter.id);
            }
            if let Some(name) = parameter.name.as_ref().map(NonBlankString::as_str) {
                by_name
                    .entry(name)
                    .and_modify(|existing| *existing = None)
                    .or_insert(Some(parameter));
            }
        }
        Self { lengths, by_name }
    }

    pub(super) fn unique(&self, name: &str, quantity: Quantity) -> Option<&'a DesignParameter> {
        let param = (*self.by_name.get(name)?)?;
        (param.kind == Some(ValueKind::Quantity(quantity))).then_some(param)
    }

    pub(super) fn cached_number(param: &DesignParameter) -> Option<f64> {
        match param.value {
            Some(ParameterValue::Number(value)) => Some(value.get()),
            _ => None,
        }
    }

    fn length_dim(&self, name: &str, negated: bool) -> Option<Dimension<Length>> {
        let param = self.unique(name, Quantity::LENGTH)?;
        Some(if negated {
            Dimension::Negated(param.id.clone())
        } else {
            Dimension::Parameter(param.id.clone())
        })
    }

    fn nonzero_length_dim(&self, name: &str) -> Option<Dimension<Length>> {
        let param = self.unique(name, Quantity::LENGTH)?;
        if Self::cached_number(param).is_some_and(|v| v == 0.0) {
            return None;
        }
        Some(Dimension::Parameter(param.id.clone()))
    }

    pub(super) fn positive_length_dim(&self, name: &str) -> Option<Dimension<PositiveLength>> {
        let param = self.unique(name, Quantity::LENGTH)?;
        if Self::cached_number(param).is_some_and(|v| v <= 0.0) {
            return None;
        }
        Some(Dimension::Parameter(param.id.clone()))
    }

    fn positive_abs_length_dim(&self, name: &str) -> Option<(Dimension<PositiveLength>, bool)> {
        let param = self.unique(name, Quantity::LENGTH)?;
        let val = Self::cached_number(param)?;
        if val > 0.0 {
            Some((Dimension::Parameter(param.id.clone()), false))
        } else if val < 0.0 {
            Some((Dimension::Negated(param.id.clone()), true))
        } else {
            None
        }
    }

    fn angle_dim(&self, name: &str, negated: bool) -> Option<Dimension<Angle>> {
        let param = self.unique(name, Quantity::ANGLE)?;
        Some(if negated {
            Dimension::Negated(param.id.clone())
        } else {
            Dimension::Parameter(param.id.clone())
        })
    }

    pub(super) fn interior_angle_dim(&self, name: &str) -> Option<Dimension<InteriorAngle>> {
        let param = self.unique(name, Quantity::ANGLE)?;
        if Self::cached_number(param).is_some_and(|v| v <= 0.0 || v >= std::f64::consts::PI) {
            return None;
        }
        Some(Dimension::Parameter(param.id.clone()))
    }

    fn slope_angle_dim(&self, name: &str) -> Option<Dimension<SlopeAngle>> {
        let param = self.unique(name, Quantity::ANGLE)?;
        if Self::cached_number(param)
            .is_some_and(|v| v.abs() >= std::f64::consts::FRAC_PI_2 || v == 0.0)
        {
            return None;
        }
        Some(Dimension::Parameter(param.id.clone()))
    }
}

pub(super) fn state(
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
    emitted_sketches: &BTreeSet<SketchId>,
    tolerances: &Tolerances,
) -> Result<Stated, CodecError> {
    Ok(match &operation.definition {
        Definition::Block(value) => block(value, operation, parameters, tolerances),
        Definition::Sphere(value) => Stated::read(sphere(*value)),
        Definition::ResolvedSphere {
            center,
            diameter_expression,
            mode,
        } => resolved_sphere(*center, diameter_expression, *mode, operation, parameters),
        Definition::UnreadSphere { mode } => primitive(
            PrimitiveShape::Sphere {
                radius: None,
                latitudes: None,
                longitude: None,
            },
            *mode,
        ),
        Definition::Cylinder(value) => cylinder(value, operation, parameters),
        Definition::Cone { mode } => primitive(
            PrimitiveShape::Cone {
                radii: [None, None],
                height: None,
                angle: None,
            },
            *mode,
        ),
        Definition::Combine {
            kind,
            target,
            tools,
        } => body::combine(*kind, target, tools),
        Definition::TrimBody { target, tools } => {
            Stated::partly_read(body::split(body::selection(target), body::selection(tools)))
        }
        Definition::TrimSheet => Stated::partly_read(body::split(unread(), unread())),
        Definition::DeleteBody { bodies } => body::of(bodies, body::delete(bodies)),
        Definition::ExtractBody { source } => {
            body::of(source, body::extract(body::selection(source)))
        }
        Definition::ExtractFace | Definition::CopyFace => {
            Stated::input_unread(body::extract(unread()))
        }
        Definition::LinkedFace(source) => linked_face(source.as_ref(), operation),
        Definition::Sew { bodies } => Stated::partly_read(body::knit(bodies)),
        Definition::Extrude(value) => extrude(value, operation, parameters, emitted_sketches),
        Definition::Thicken {
            faces,
            thickness,
            side,
            resolved,
        } => thicken(
            faces,
            *thickness,
            *side,
            resolved.as_ref(),
            operation,
            parameters,
        ),
        Definition::Offset { faces, distance } => {
            Stated::partly_read(FeatureOperation::Offset(Box::new(Offset {
                sets: vec![OffsetSet {
                    faces: faces_selection(faces),
                    distance: distance.map(Dimension::Literal),
                }],
                result: OffsetResult::Copy(sheet_output()),
                join: None,
                face_meeting: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Definition::SymbolicThread(value) => symbolic_thread(value),
        Definition::Thread | Definition::DetailedThread => Stated::partly_read(thread(
            unread(),
            ThreadSpec {
                standard: None,
                major_diameter: None,
                minor_diameter: None,
                pitch_diameter: None,
                pitch: None,
                hand: None,
                length: None,
                modeled: None,
            },
            NativeOptions::new(),
        )),
        Definition::StoredBrep | Definition::Brep | Definition::Snapshot => {
            stored(operation, StoredOrigin::Base {})
        }
        Definition::Sketch(sketch) => {
            Stated::partly_read(FeatureOperation::Sketch(sketch.id.clone()))
        }
        Definition::EdgeBlend(value) => {
            let mut bound = BTreeSet::new();
            let size = value
                .radius_expression
                .as_deref()
                .and_then(|name| parameters.positive_length_dim(name))
                .map(|dim| {
                    mark_dim_bound(&mut bound, operation, &dim);
                    FilletSize::Radius(dim)
                });
            let mut stated = fillet(FilletSet::Edges {
                edges: unread(),
                section: FilletSection {
                    size,
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            });
            stated.bound = bound;
            stated
        }
        Definition::FaceBlend => fillet(FilletSet::Faces {
            first: FaceSide {
                faces: unread(),
                hold: None,
            },
            second: Box::new(FaceSide {
                faces: unread(),
                hold: None,
            }),
            section: fillet_section(),
            spine: None,
            near: None,
            trim: None,
        }),
        Definition::Datum(kind) => Stated::input_unread(FeatureOperation::Datum(Box::new(Datum {
            element: match kind {
                DatumKind::Plane(resolved) => {
                    DatumElement::Plane(resolved_construction(resolved.clone()))
                }
                DatumKind::Axis(resolved) => {
                    DatumElement::Axis(resolved_construction(resolved.clone()))
                }
                DatumKind::Point(resolved) => {
                    DatumElement::Points(vec![resolved_construction(*resolved)])
                }
                DatumKind::CoordinateSystem(resolved) => {
                    DatumElement::Frame(resolved_construction(resolved.clone()))
                }
            },
            link: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
        Definition::BridgeCurve => Stated::partly_read(curve(CurveDefinition::Bridge {
            ends: [bridge_end(), bridge_end()],
        })),
        Definition::ProjectedCurve => Stated::partly_read(curve(CurveDefinition::Projection {
            source: unread(),
            onto: unread(),
            direction: None,
        })),
        Definition::CombinedProjection { .. } => {
            Stated::partly_read(curve(CurveDefinition::Combined {
                first: CombineOperand {
                    curve: unread(),
                    direction: None,
                },
                second: CombineOperand {
                    curve: unread(),
                    direction: None,
                },
                nearest: None,
            }))
        }
        Definition::AssociativeLine => {
            Stated::input_unread(curve(CurveDefinition::Constructed(unread_construction())))
        }
        Definition::IntersectionCurve => {
            Stated::input_unread(curve(CurveDefinition::Intersection {
                first: unread(),
                second: unread(),
            }))
        }
        Definition::TextCurve { content, font } => {
            Stated::partly_read(curve(CurveDefinition::Text(TextCurve {
                text: TextContent {
                    content: content.clone(),
                    font: font.clone(),
                    height: None,
                    width_factor: None,
                    angle: None,
                    horizontal: None,
                    vertical: None,
                    horizontal_box: None,
                    vertical_box: None,
                    tracking: None,
                    oblique: None,
                    filled: None,
                },
                placement: None,
            })))
        }
        Definition::Loft | Definition::CurveMesh | Definition::FreeformSurface => {
            unresolved(OperationFamily::Loft)
        }
        Definition::Draft(value) => draft(value, operation, parameters),
        Definition::FillHole => Stated::partly_read(FeatureOperation::Patch(Box::new(Patch {
            bounds: PatchBounds::Loops {
                outer: vec![PatchEdge {
                    curve: unread(),
                    condition: None,
                }],
                inner: Vec::new(),
            },
            passing: None,
            planar: None,
            simplified: None,
            output: sheet_output(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
        Definition::MoveFace => unresolved(OperationFamily::MoveFaces),
        Definition::MoveObject => unresolved(OperationFamily::TransformBodies),
        Definition::DeleteFace => {
            Stated::partly_read(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
                faces: unread(),
                heal: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Definition::MirrorFace => {
            Stated::input_unread(FeatureOperation::Pattern(Box::new(Pattern {
                seeds: PatternSeeds::Faces(unread()),
                layout: PatternLayout::Mirror(MirrorLayout {
                    plane: unread_construction(),
                    stitch_tolerance: None,
                }),
                instances: PatternInstances::Implicit(Vec::new()),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Definition::MirrorFeature(value) => {
            Stated::input_unread(FeatureOperation::Pattern(Box::new(Pattern {
                seeds: PatternSeeds::Features {
                    features: unread(),
                    method: None,
                },
                layout: PatternLayout::Mirror(MirrorLayout {
                    plane: resolved_construction(value.plane.clone()),
                    stitch_tolerance: None,
                }),
                instances: PatternInstances::Implicit(Vec::new()),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Definition::Subdivision => unresolved(OperationFamily::Form),
        Definition::Rib => Stated::partly_read(FeatureOperation::Rib(Box::new(Rib {
            profile: unread(),
            thickness: None,
            growth: None,
            flipped: None,
            extent: None,
            draft: None,
            thickness_at: None,
            root_fillet: None,
            extend_profile: None,
            boolean: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
        Definition::Shell(value) => {
            let mut bound = BTreeSet::new();
            let thickness = value
                .thickness_expression
                .as_deref()
                .and_then(|name| parameters.positive_length_dim(name))
                .map(|thickness| {
                    mark_dim_bound(&mut bound, operation, &thickness);
                    Thickness::OneSide {
                        value: Some(thickness),
                        side: None,
                    }
                });
            let mut stated = Stated::partly_read(FeatureOperation::Shell(Box::new(ShellFeature {
                bodies: None,
                removed: unread(),
                thickness,
                faces: Vec::new(),
                join: None,
                face_meeting: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })));
            stated.bound = bound;
            stated
        }
        Definition::ExtendSheet => {
            Stated::partly_read(FeatureOperation::Extend(Box::new(Extend {
                edges: unread(),
                limit: None,
                method: None,
                output: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Definition::Chamfer(value) => chamfer(value, operation, parameters),
        Definition::Pattern { geometry, resolved } => {
            pattern(*geometry, resolved.as_ref(), operation, parameters)
        }
        Definition::Revolve(value) => {
            revolve(value, operation, parameters, emitted_sketches, tolerances)
        }
        Definition::Sweep(value) => sweep(value, operation, parameters),
        Definition::RuledSurface => unresolved(OperationFamily::ImplicitSweep),
        Definition::BoundedPlane => unresolved(OperationFamily::Patch),
        Definition::Hole(value) => hole::state(value, operation, parameters),
        Definition::HistoryNode | Definition::TopologyOptimization | Definition::Native { .. } => {
            Stated::read(native(&operation.label)?)
        }
    })
}

fn native(kind: &str) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::native(
        CodecName::new(&cadmpeg_ir::codec_id!("nx"), kind)
            .ok_or_else(|| CodecError::malformed("NX design operation kind is blank"))?,
    ))
}

const fn unresolved(family: OperationFamily) -> Stated {
    Stated::read(FeatureOperation::unresolved(family))
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn input(role: Option<InputRole>, reference: InputReference) -> ConstructionInput {
    ConstructionInput {
        role,
        reference: Some(reference),
        value: None,
        reversed: None,
    }
}

pub(super) fn resolved_construction<K: ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction::new(vec![input(None, InputReference::Picks(unread()))], resolved)
}

fn unread_construction<K: ConstructionKind>() -> Construction<K> {
    resolved_construction(None)
}

fn coincident<K: ConstructionKind>(subject: Subject, with: AnyConstruction) -> Construction<K> {
    Construction::new(
        vec![input(
            Some(InputRole {
                subject,
                relation: Relation::Coincident,
            }),
            InputReference::Built(Box::new(with)),
        )],
        None,
    )
}

pub(super) fn native_name(name: &str) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("nx"),
        value: NativeNameValue::Text(NonBlankString::new(name)?),
    })
}

fn pick(name: &str) -> Option<Picked> {
    Some(Picked {
        native: Some(native_name(name)?),
        ..Picked::new(PickTarget::Native { within: None })
    })
}

fn selected<O: MemberOrder>(native: &str, picks: Option<Vec<Picked>>) -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: picks
            .and_then(|picks| Members::new(picks).ok())
            .map_or(Picks::Unread, Picks::Named),
        native: vec![native.to_owned()].try_into().ok(),
    }
}

fn faces_selection<O: MemberOrder>(faces: &FaceOperand) -> Selection<O> {
    match faces {
        FaceOperand::Unread => unread(),
        FaceOperand::Native(native) => selected(native, None),
        FaceOperand::Resolved { native, .. } => {
            selected(native, pick(native).map(|pick| vec![pick]))
        }
    }
}

const fn sheet_output() -> SheetOutput {
    SheetOutput {
        solid: None,
        boolean: None,
    }
}

fn boolean(mode: Option<PrimitiveMode>) -> Option<Boolean> {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::Selected(unread())),
    };
    mode.map(|mode| match mode {
        PrimitiveMode::Create => Boolean::NewBody,
        PrimitiveMode::Unite => apply(BooleanOp::Join),
        PrimitiveMode::Subtract => apply(BooleanOp::Cut),
    })
}

fn primitive(shape: PrimitiveShape, mode: Option<PrimitiveMode>) -> Stated {
    Stated::partly_read(FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement: None,
        output: SolidOutput {
            body: None,
            boolean: boolean(mode),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn block(
    value: &Block,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
    tolerances: &Tolerances,
) -> Stated {
    let mut bound = BTreeSet::new();
    let size = match &value.size {
        Some(size) => {
            let mut dimensions = size.values.map(Dimension::Literal).map(Some);
            for (dimension, expression) in dimensions.iter_mut().zip(&size.expressions) {
                let Some(id) = expression_parameter_id(expression)
                    .filter(|id| parameters.lengths.contains(id))
                else {
                    continue;
                };
                *dimension = Some(Dimension::Parameter(id));
                bound.extend(
                    operation
                        .uses
                        .iter()
                        .filter(|parameter_use| parameter_use.expression == *expression)
                        .map(|parameter_use| parameter_use.id.clone()),
                );
            }
            dimensions
        }
        None => match &value.resolved_expressions {
            Some(exps) => [
                parameters
                    .positive_length_dim(&exps[0])
                    .inspect(|dim| mark_dim_bound(&mut bound, operation, dim)),
                parameters
                    .positive_length_dim(&exps[1])
                    .inspect(|dim| mark_dim_bound(&mut bound, operation, dim)),
                parameters
                    .positive_length_dim(&exps[2])
                    .inspect(|dim| mark_dim_bound(&mut bound, operation, dim)),
            ],
            None => [None, None, None],
        },
    };
    let placement = value
        .placement
        .and_then(frame)
        .or_else(|| value.resolved_frame.clone())
        .filter(|frame| frame.is_orthonormal(tolerances))
        .map(|frame| resolved_construction(Some(frame)));
    let all_sizes = size.iter().all(Option::is_some);
    let operands = if !all_sizes || placement.is_none() || !value.new_body {
        Operands::PartlyRead
    } else {
        Operands::Read
    };
    Stated {
        operation: FeatureOperation::Primitive(Box::new(Primitive {
            shape: PrimitiveShape::Box { size },
            placement,
            output: SolidOutput {
                body: None,
                boolean: value.new_body.then_some(Boolean::NewBody),
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        operands,
        bound,
    }
}

fn resolved_sphere(
    center: cadmpeg_ir::units::FinitePoint3,
    diameter_expression: &str,
    mode: Option<PrimitiveMode>,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let mut bound = BTreeSet::new();
    let radius = parameters
        .positive_length_dim(diameter_expression)
        .map(|dim| {
            mark_dim_bound(&mut bound, operation, &dim);
            RadialDimension::Diameter(dim)
        });
    let center_c = resolved_construction::<kinds::Point>(Some(center));
    let mut stated = Stated::partly_read(FeatureOperation::Primitive(Box::new(Primitive {
        shape: PrimitiveShape::Sphere {
            radius,
            latitudes: None,
            longitude: None,
        },
        placement: Some(coincident(
            Subject::Origin,
            AnyConstruction::Point(center_c),
        )),
        output: SolidOutput {
            body: None,
            boolean: boolean(mode),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn thicken(
    faces: &FaceOperand,
    measured_thickness: Option<PositiveLength>,
    measured_side: Option<ThickenSide>,
    resolved: Option<&ResolvedThicken>,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let mut bound = BTreeSet::new();
    let thickness = measured_thickness
        .map(|value| wall(value, measured_side))
        .or_else(|| {
            let resolved = resolved?;
            let first_val = parameters
                .unique(&resolved.first_offset_expression, Quantity::LENGTH)
                .and_then(ParameterIndex::cached_number)?;
            let second_val = parameters
                .unique(&resolved.second_offset_expression, Quantity::LENGTH)
                .and_then(ParameterIndex::cached_number)?;
            if second_val == 0.0 && first_val != 0.0 {
                let (dim, negated) =
                    parameters.positive_abs_length_dim(&resolved.first_offset_expression)?;
                mark_dim_bound(&mut bound, operation, &dim);
                Some(Thickness::OneSide {
                    value: Some(dim),
                    side: Some(if negated {
                        WallSide::Inside
                    } else {
                        WallSide::Outside
                    }),
                })
            } else if first_val == 0.0 && second_val != 0.0 {
                let (dim, negated) =
                    parameters.positive_abs_length_dim(&resolved.second_offset_expression)?;
                mark_dim_bound(&mut bound, operation, &dim);
                Some(Thickness::OneSide {
                    value: Some(dim),
                    side: Some(if negated {
                        WallSide::Inside
                    } else {
                        WallSide::Outside
                    }),
                })
            } else {
                None
            }
        });
    let mut stated = Stated::partly_read(FeatureOperation::Thicken(Box::new(Thicken {
        faces: faces_selection(faces),
        thickness,
        join: None,
        boolean: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn pattern(
    geometry: bool,
    resolved: Option<&ResolvedPattern>,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let Some(resolved) = resolved else {
        return unresolved(OperationFamily::Pattern);
    };
    let mut bound = BTreeSet::new();
    let layout = match resolved {
        ResolvedPattern::Linear { first, second } => {
            let first_pitch = parameters
                .nonzero_length_dim(&first.pitch_expression)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            let first_run = LinearRun {
                direction: resolved_construction(first.direction),
                run: PatternRun::new(
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(first.count)),
                        pitch: first_pitch,
                    },
                    Some(RunSides::One),
                ),
            };
            let second_run = second.as_ref().map(|sec| {
                let sec_pitch = parameters
                    .nonzero_length_dim(&sec.pitch_expression)
                    .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
                LinearRun {
                    direction: resolved_construction(sec.direction),
                    run: PatternRun::new(
                        Spacing::Pitch {
                            count: Some(Dimension::Literal(sec.count)),
                            pitch: sec_pitch,
                        },
                        Some(RunSides::One),
                    ),
                }
            });
            PatternLayout::Linear(LinearLayout {
                first: first_run,
                second: second_run,
                seed_only: None,
            })
        }
        ResolvedPattern::Circular {
            axis,
            count,
            pitch_angle_expression,
            radial,
        } => {
            let pitch = parameters
                .angle_dim(pitch_angle_expression, false)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            let radial = radial.as_ref().map(|(rad_count, rad_pitch_exp)| {
                let rad_pitch = parameters
                    .nonzero_length_dim(rad_pitch_exp)
                    .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
                PatternRun::new(
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(*rad_count)),
                        pitch: rad_pitch,
                    },
                    Some(RunSides::One),
                )
            });
            PatternLayout::Circular(CircularLayout {
                axis: resolved_construction(Some(axis.clone())),
                angular: PatternRun::new(
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(*count)),
                        pitch,
                    },
                    Some(RunSides::One),
                ),
                radial,
                orientation: None,
            })
        }
    };
    let seeds = if geometry {
        PatternSeeds::Bodies {
            bodies: unread(),
            join: None,
        }
    } else {
        PatternSeeds::Features {
            features: unread(),
            method: None,
        }
    };
    let mut stated = Stated::partly_read(FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn frame(transform: Transform) -> Option<FrameValue> {
    if !transform.is_proper_rigid() {
        return None;
    }
    FrameValue::from_transform(&transform)
}

fn sphere(value: Sphere) -> FeatureOperation {
    let center = resolved_construction::<kinds::Point>(Some(value.center));
    FeatureOperation::Primitive(Box::new(Primitive {
        shape: PrimitiveShape::Sphere {
            radius: Some(cadmpeg_ir::design::ops::shared::RadialDimension::Radius(
                Dimension::Literal(value.radius),
            )),
            latitudes: None,
            longitude: None,
        },
        placement: Some(coincident(Subject::Origin, AnyConstruction::Point(center))),
        output: SolidOutput {
            body: None,
            boolean: Some(Boolean::NewBody),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn feature_boolean(mode: FeatureBooleanMode) -> Boolean {
    match mode {
        FeatureBooleanMode::Create => Boolean::NewBody,
        FeatureBooleanMode::Unite => Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::Selected(unread())),
        },
        FeatureBooleanMode::Subtract => Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(unread())),
        },
        FeatureBooleanMode::Intersect => Boolean::Apply {
            op: BooleanOp::Intersect,
            targets: Some(Targets::Selected(unread())),
        },
    }
}

pub(super) fn mark_dim_bound<Q>(
    bound: &mut BTreeSet<String>,
    operation: &Operation,
    dim: &Dimension<Q>,
) {
    let id = match dim {
        Dimension::Parameter(id) | Dimension::Negated(id) => id,
        Dimension::Literal(_) => return,
    };
    bound.extend(
        operation
            .uses
            .iter()
            .filter(|parameter_use| {
                expression_parameter_id(&parameter_use.expression).as_ref() == Some(id)
            })
            .map(|parameter_use| parameter_use.id.clone()),
    );
}

fn cylinder(value: &Cylinder, operation: &Operation, parameters: &ParameterIndex<'_>) -> Stated {
    let mut bound = BTreeSet::new();
    let radius = value
        .diameter_expression
        .as_deref()
        .and_then(|name| parameters.positive_length_dim(name))
        .map(|dim| {
            mark_dim_bound(&mut bound, operation, &dim);
            RadialDimension::Diameter(dim)
        });
    let height = value
        .height_expression
        .as_deref()
        .and_then(|name| parameters.positive_length_dim(name))
        .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
    let placement = value.origin.zip(value.axis).map(|(origin, axis)| {
        let origin_c = resolved_construction::<kinds::Point>(Some(origin));
        let axis_c = resolved_construction::<kinds::Direction>(Some(axis));
        Construction::new(
            vec![
                input(
                    Some(InputRole {
                        subject: Subject::Origin,
                        relation: Relation::Coincident,
                    }),
                    InputReference::Built(Box::new(AnyConstruction::Point(origin_c))),
                ),
                input(
                    Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Parallel,
                    }),
                    InputReference::Built(Box::new(AnyConstruction::Direction(axis_c))),
                ),
            ],
            None,
        )
    });
    let mut stated = Stated::partly_read(FeatureOperation::Primitive(Box::new(Primitive {
        shape: PrimitiveShape::Cylinder {
            radius,
            height,
            angle: None,
        },
        placement,
        output: SolidOutput {
            body: None,
            boolean: boolean(value.mode),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn extrude(
    value: &ExtrudeRecord,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
    emitted_sketches: &BTreeSet<SketchId>,
) -> Stated {
    let mut bound = BTreeSet::new();
    let native = value
        .profile
        .clone()
        .and_then(|profile| vec![profile].try_into().ok());
    let picks = value
        .sketch
        .as_ref()
        .filter(|sketch| emitted_sketches.contains(*sketch))
        .map_or(Picks::Unread, |sketch| {
            Picks::Named(Members::one(Picked::new(PickTarget::Sketch(
                sketch.clone(),
            ))))
        });
    let direction = value.direction.map(|dir| ExtrudeDirection::Along {
        direction: Box::new(resolved_construction(Some(dir))),
        lengths_along_normal: None,
    });
    let span = value.limits.as_ref().and_then(|limits| match limits {
        ResolvedExtrudeLimits::Between { start, end } => {
            let start = match start {
                ResolvedExtrudeLimit::Distance(name) => {
                    let dim = parameters.length_dim(name, true)?;
                    mark_dim_bound(&mut bound, operation, &dim);
                    Limit::Amount(dim)
                }
                ResolvedExtrudeLimit::ThroughAll => Limit::ThroughAll,
                ResolvedExtrudeLimit::Next => Limit::Next,
                ResolvedExtrudeLimit::Selected => Limit::ToGeometry {
                    target: unread(),
                    offset: None,
                    extend: None,
                    far: None,
                },
            };
            let end = match end {
                ResolvedExtrudeLimit::Distance(name) => {
                    let dim = parameters.length_dim(name, false)?;
                    mark_dim_bound(&mut bound, operation, &dim);
                    Limit::Amount(dim)
                }
                ResolvedExtrudeLimit::ThroughAll => Limit::ThroughAll,
                ResolvedExtrudeLimit::Next => Limit::Next,
                ResolvedExtrudeLimit::Selected => Limit::ToGeometry {
                    target: unread(),
                    offset: None,
                    extend: None,
                    far: None,
                },
            };
            Some(Span::between(start, end))
        }
        ResolvedExtrudeLimits::SymmetricTotal(total_expression) => {
            let amount = parameters.nonzero_length_dim(total_expression)?;
            mark_dim_bound(&mut bound, operation, &amount);
            Some(Span::symmetric(amount, SymmetricMeasure::Total))
        }
    });
    let boolean = value
        .boolean
        .map(feature_boolean)
        .or_else(|| value.new_body.then_some(Boolean::NewBody));
    let mut stated = Stated::partly_read(FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks,
            native,
        },
        loops: None,
        direction,
        origin: None,
        span,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: value.form.map(|form| match form {
                ExtrudeForm::Solid => BodyForm::Solid,
                ExtrudeForm::Sheet => BodyForm::Sheet,
            }),
            boolean,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn revolve(
    value: &RevolveRecord,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
    emitted_sketches: &BTreeSet<SketchId>,
    tolerances: &Tolerances,
) -> Stated {
    let sketch_pick = value
        .sketch
        .as_ref()
        .filter(|sketch| emitted_sketches.contains(*sketch))
        .map(|sketch| {
            Picks::Named(Members::one(Picked::new(PickTarget::Sketch(
                sketch.clone(),
            ))))
        });
    if sketch_pick.is_none()
        && value.axis.is_none()
        && !(value.start_angle_expression.is_some() && value.end_angle_expression.is_some())
    {
        return unresolved(OperationFamily::Revolve);
    }
    let mut bound = BTreeSet::new();
    let picks = sketch_pick.unwrap_or(Picks::Unread);
    let span = value
        .start_angle_expression
        .as_deref()
        .zip(value.end_angle_expression.as_deref())
        .and_then(|(start_name, end_name)| {
            let start_param = parameters.unique(start_name, Quantity::ANGLE)?;
            let end_param = parameters.unique(end_name, Quantity::ANGLE)?;
            if let (Some(s), Some(e)) = (
                ParameterIndex::cached_number(start_param),
                ParameterIndex::cached_number(end_param),
            ) {
                if (e - s).abs() - std::f64::consts::TAU > tolerances.angular.get() {
                    return None;
                }
            }
            let start = parameters.angle_dim(start_name, true)?;
            let end = parameters.angle_dim(end_name, false)?;
            mark_dim_bound(&mut bound, operation, &start);
            mark_dim_bound(&mut bound, operation, &end);
            Some(Span::between(Limit::Amount(start), Limit::Amount(end)))
        });
    let mut stated = Stated::partly_read(FeatureOperation::Revolve(Box::new(Revolve {
        profile: Selection {
            at: Anchor::Input,
            picks,
            native: None,
        },
        loops: None,
        axis: value
            .axis
            .as_ref()
            .map(|axis| resolved_construction(Some(axis.clone()))),
        span,
        fit: None,
        output: SolidOutput {
            body: None,
            boolean: value.boolean.map(feature_boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn sweep(value: &SweepRecord, operation: &Operation, parameters: &ParameterIndex<'_>) -> Stated {
    let Some(tube) = &value.tube else {
        return unresolved(OperationFamily::Sweep);
    };
    let mut bound = BTreeSet::new();
    let outer_param = parameters.unique(&tube.outer_diameter_expression, Quantity::LENGTH);
    let diameter = parameters
        .positive_length_dim(&tube.outer_diameter_expression)
        .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
    let inner_diameter = tube
        .inner_diameter_expression
        .as_deref()
        .and_then(|inner_name| {
            let inner_param = parameters.unique(inner_name, Quantity::LENGTH)?;
            let inner_val = ParameterIndex::cached_number(inner_param)?;
            let outer_val = outer_param.and_then(ParameterIndex::cached_number)?;
            if inner_val <= 0.0 || inner_val >= outer_val {
                return None;
            }
            parameters.positive_length_dim(inner_name)
        })
        .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
    let mut stated = Stated::partly_read(FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Generated {
            shape: SectionShape::Circle {
                diameter,
                inner_diameter,
            },
            turn: None,
        },
        path: unread(),
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: Vec::new(),
        extent: None,
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: SolidOutput {
            body: None,
            boolean: value.boolean.map(feature_boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn chamfer(
    value: &ChamferRecord,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let mut bound = BTreeSet::new();
    let size = value.size.as_ref().and_then(|size| match size {
        ResolvedChamfer::Symmetric(name) => {
            let dim = parameters.positive_length_dim(name)?;
            mark_dim_bound(&mut bound, operation, &dim);
            Some(ChamferSize::Distance(dim))
        }
        ResolvedChamfer::Asymmetric { first, second } => {
            let first = parameters
                .positive_length_dim(first)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            let second = parameters
                .positive_length_dim(second)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            (first.is_some() || second.is_some())
                .then_some(ChamferSize::Distances { first, second })
        }
        ResolvedChamfer::OffsetAndAngle { distance, angle } => {
            let distance = parameters
                .positive_length_dim(distance)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            let angle = parameters
                .interior_angle_dim(angle)
                .inspect(|dim| mark_dim_bound(&mut bound, operation, dim));
            (distance.is_some() || angle.is_some())
                .then_some(ChamferSize::DistanceAngle { distance, angle })
        }
    });
    let mut stated = Stated::partly_read(FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            edges: unread(),
            size,
            reference: None,
            flip: None,
            measure: None,
        }],
        controls: BlendControls::default(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn draft(value: &DraftRecord, operation: &Operation, parameters: &ParameterIndex<'_>) -> Stated {
    let mut bound = BTreeSet::new();
    let angle = value
        .angle_expression
        .as_deref()
        .and_then(|name| parameters.slope_angle_dim(name))
        .map(|dim| {
            mark_dim_bound(&mut bound, operation, &dim);
            DraftAngle::One(dim)
        });
    let mut stated = Stated::partly_read(FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(unread()),
            fixed: None,
            angle,
        }],
        pull: value.pull.map(|dir| resolved_construction(Some(dir))),
        neutral: value
            .neutral
            .as_ref()
            .map(|plane| resolved_construction(Some(plane.clone()))),
        parting: None,
        steps: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    stated.bound = bound;
    stated
}

fn wall(value: PositiveLength, side: Option<ThickenSide>) -> Thickness {
    let value = Dimension::Literal(value);
    match side {
        Some(ThickenSide::Both) => Thickness::Symmetric(value),
        side => Thickness::OneSide {
            value: Some(value),
            side: match side {
                Some(ThickenSide::Outside) => Some(WallSide::Outside),
                Some(ThickenSide::Inside) => Some(WallSide::Inside),
                Some(ThickenSide::Both) | None => None,
            },
        },
    }
}

fn thread(
    face: cadmpeg_ir::design::selection::SetSelection,
    spec: ThreadSpec,
    native_options: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Thread(Box::new(Thread {
        face,
        start: None,
        spec,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

fn symbolic_thread(value: &SymbolicThread) -> Stated {
    let mut options = NativeOptions::new();
    if let Some(mode) = &value.mode {
        options.insert(
            cadmpeg_ir::codec_name!("nx:mode"),
            NativeOption::Text(Dimension::Literal(mode.clone())),
        );
    }
    Stated::partly_read(thread(
        faces_selection(&value.face),
        ThreadSpec {
            standard: value.standard.clone(),
            major_diameter: value.diameter.map(Dimension::Literal),
            minor_diameter: None,
            pitch_diameter: None,
            pitch: value.pitch.map(Dimension::Literal),
            hand: None,
            length: None,
            modeled: Some(Dimension::Literal(false)),
        },
        options,
    ))
}

fn stored(operation: &Operation, origin: StoredOrigin) -> Stated {
    let bodies = (!operation.outputs.is_empty()).then(|| operation.outputs.clone());
    let operands = if bodies.is_none() {
        Operands::PartlyRead
    } else {
        Operands::Read
    };
    Stated::new(
        FeatureOperation::Stored {
            bodies,
            tessellations: Vec::new(),
            origin,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
        operands,
    )
}

fn linked_face(source: Option<&WaveSource>, operation: &Operation) -> Stated {
    stored(
        operation,
        StoredOrigin::Linked(Box::new(Link {
            source: source.map(|source| selected(&source.face, None)),
            document: None,
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: None,
        })),
    )
}

fn fillet(set: FilletSet) -> Stated {
    Stated::partly_read(FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![set],
        controls: BlendControls::default(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

const fn fillet_section() -> FilletSection {
    FilletSection {
        size: None,
        profile: None,
        weight: None,
    }
}

fn curve(definition: CurveDefinition) -> FeatureOperation {
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn bridge_end() -> BridgeEnd {
    BridgeEnd {
        curve: unread(),
        at: None,
        continuity: None,
        tension: None,
        reversed: None,
    }
}

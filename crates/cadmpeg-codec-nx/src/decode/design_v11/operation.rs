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
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::{DeleteFaces, Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, Draft, DraftSet, FaceSide, Fillet, FilletSection,
    FilletSet, Offset, OffsetResult, OffsetSet, ShellFeature, Thicken, Thread, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
use cadmpeg_ir::design::ops::sketch::TextContent;
use cadmpeg_ir::design::ops::surface::{
    BridgeEnd, CombineOperand, CurveDefinition, CurveFeature, Extend, Patch, PatchBounds,
    PatchEdge, TextCurve,
};
use cadmpeg_ir::design::ops::swept::{Extrude, Primitive, PrimitiveShape, Rib};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SheetOutput, SolidOutput, Targets,
    Thickness, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{Tolerances, UnitVector3};

use crate::native::expression_parameter_id;
use crate::native::operation::{
    Block, DatumKind, Definition, Extrude as ExtrudeRecord, ExtrudeForm, FaceOperand, Operation,
    PrimitiveMode, Sphere, SymbolicThread, ThickenSide, WaveSource,
};

mod body;
mod hole;

/// How much of an operation the decoder reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operands {
    Read,
    /// An input is a selection or a construction that states itself unread.
    InputUnread,
    /// The operation holds operands that the design operation leaves out.
    PartlyRead,
}

/// The design operation of one NX operation.
pub(super) struct Stated {
    pub(super) operation: FeatureOperation,
    pub(super) operands: Operands,
    /// The uses that an operand of the design operation states.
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

/// The design operation of `operation`. `lengths` are the parameters that
/// state a length, and `tolerances` those of the document.
pub(super) fn state(
    operation: &Operation,
    lengths: &BTreeSet<&ParameterId>,
    tolerances: &Tolerances,
) -> Result<Stated, CodecError> {
    Ok(match &operation.definition {
        Definition::Block(value) => block(value, operation, lengths, tolerances),
        Definition::Sphere(value) => Stated::read(sphere(*value)),
        Definition::UnreadSphere { mode } => primitive(
            PrimitiveShape::Sphere {
                radius: None,
                latitudes: None,
                longitude: None,
            },
            *mode,
        ),
        Definition::Cylinder { mode } => primitive(
            PrimitiveShape::Cylinder {
                radius: None,
                height: None,
                angle: None,
            },
            *mode,
        ),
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
        Definition::Extrude(value) => Stated::partly_read(extrude(value)),
        Definition::Thicken {
            faces,
            thickness,
            side,
        } => Stated::partly_read(FeatureOperation::Thicken(Box::new(Thicken {
            faces: faces_selection(faces),
            thickness: thickness.map(|value| wall(value, *side)),
            join: None,
            boolean: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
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
        Definition::EdgeBlend => fillet(FilletSet::Edges {
            edges: unread(),
            section: fillet_section(),
            spine: None,
            hold: [None, None],
        }),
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
                DatumKind::Plane => DatumElement::Plane(unread_construction()),
                DatumKind::Axis => DatumElement::Axis(unread_construction()),
                DatumKind::Point => DatumElement::Points(vec![unread_construction()]),
                DatumKind::CoordinateSystem => DatumElement::Frame(unread_construction()),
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
        Definition::Draft => Stated::partly_read(FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(unread()),
                fixed: None,
                angle: None,
            }],
            pull: None,
            neutral: None,
            parting: None,
            steps: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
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
        Definition::MirrorFeature => {
            Stated::input_unread(FeatureOperation::Pattern(Box::new(Pattern {
                seeds: PatternSeeds::Features {
                    features: unread(),
                    method: None,
                },
                layout: PatternLayout::Mirror(MirrorLayout {
                    plane: unread_construction(),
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
        Definition::Shell => Stated::partly_read(FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: None,
            removed: unread(),
            thickness: None,
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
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
        Definition::Chamfer => Stated::partly_read(FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: unread(),
                size: None,
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: blend_controls(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))),
        Definition::Pattern => unresolved(OperationFamily::Pattern),
        Definition::Revolve => unresolved(OperationFamily::Revolve),
        Definition::Sweep => unresolved(OperationFamily::Sweep),
        Definition::RuledSurface => unresolved(OperationFamily::ImplicitSweep),
        Definition::BoundedPlane => unresolved(OperationFamily::Patch),
        Definition::Hole(value) => Stated::partly_read(hole::state(value)),
        Definition::HistoryNode | Definition::TopologyOptimization | Definition::Native { .. } => {
            Stated::read(native(&operation.label)?)
        }
    })
}

fn native(kind: &str) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("nx"), kind)
            .ok_or_else(|| CodecError::malformed("NX design operation kind is blank"))?,
        marker: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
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

/// The construction of `inputs` that gives `resolved`.
fn construction<K: ConstructionKind>(
    inputs: Vec<ConstructionInput>,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs,
        resolved,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::new(),
    }
}

/// The construction that gives `resolved` from inputs the decoder does not
/// read.
pub(super) fn resolved_construction<K: ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    construction(vec![input(None, InputReference::Picks(unread()))], resolved)
}

fn unread_construction<K: ConstructionKind>() -> Construction<K> {
    resolved_construction(None)
}

/// The construction whose `subject` coincides with `with`.
fn coincident<K: ConstructionKind>(subject: Subject, with: AnyConstruction) -> Construction<K> {
    construction(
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

/// The codec's own name of a body or a face.
pub(super) fn native_name(name: &str) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("nx"),
        value: NativeNameValue::Text(NonBlankString::new(name)?),
    })
}

fn pick(name: &str) -> Option<Picked> {
    Some(Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(native_name(name)?),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    })
}

/// The selection that `native` names, with its picks where the decoder reads
/// them.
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

/// A primitive of which the decoder reads the shape and the Boolean mode.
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
    lengths: &BTreeSet<&ParameterId>,
    tolerances: &Tolerances,
) -> Stated {
    let mut bound = BTreeSet::new();
    let size = match &value.size {
        None => [None, None, None],
        Some(size) => {
            let mut dimensions = size.values.map(Dimension::Literal).map(Some);
            for (dimension, expression) in dimensions.iter_mut().zip(&size.expressions) {
                let Some(id) =
                    expression_parameter_id(expression).filter(|id| lengths.contains(id))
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
    };
    let placement = value
        .placement
        .and_then(frame)
        .filter(|frame| frame.is_orthonormal(tolerances))
        .map(|frame| resolved_construction(Some(frame)));
    let operands = if value.size.is_none() || placement.is_none() || !value.new_body {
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

/// The frame of a rigid transform.
fn frame(transform: Transform) -> Option<FrameValue> {
    let [x, y, z] = transform.affine_rows();
    let column = |index: usize| Vector3::new(x[index], y[index], z[index]);
    if !transform.is_proper_rigid() {
        return None;
    }
    Some(FrameValue {
        origin: FinitePoint3::new(Point3::new(x[3], y[3], z[3]))?,
        x_axis: UnitVector3::normalized(column(0))?,
        y_axis: UnitVector3::normalized(column(1))?,
        z_axis: UnitVector3::normalized(column(2))?,
    })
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

fn extrude(value: &ExtrudeRecord) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: value
                .profile
                .clone()
                .and_then(|profile| vec![profile].try_into().ok()),
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: value.form.map(|form| match form {
                ExtrudeForm::Solid => BodyForm::Solid,
                ExtrudeForm::Sheet => BodyForm::Sheet,
            }),
            boolean: value.new_body.then_some(Boolean::NewBody),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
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

/// A symbolic thread leaves the geometry as it is. The decoder does not read
/// its start, hand, and length.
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

/// Geometry that the operation stores. Its bodies are unstated where the
/// decoder relates none to it.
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

/// A WAVE link is a frozen copy of geometry in another part that keeps its
/// link.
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
        controls: blend_controls(),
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

const fn blend_controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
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

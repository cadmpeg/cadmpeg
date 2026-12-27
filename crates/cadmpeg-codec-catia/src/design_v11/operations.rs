// SPDX-License-Identifier: Apache-2.0
//! Design operations from the operation records.
//!
//! An operation is typed where its record establishes the kind. A stored
//! operand the record does not read marks the feature `unstated`.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteFaces, Extract, Graft, Heal, Split, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Bore, Chamfer, ChamferSet, Draft, DraftSet, Fillet, FilletSection, FilletSet,
    Hole, HolePositions, HoleShape, Offset, OffsetResult, OffsetSet, RoundSide, ShellFeature,
    Thicken, Thread, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::ops::surface::{
    CombineOperand, CurveDefinition, CurveFeature, Extend, Knit, Patch, PatchBounds, PatchEdge,
};
use cadmpeg_ir::design::ops::swept::{
    Extrude, Helix, HelixShape, Revolve, Rib, SpineLimits, Sweep, SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, SheetOutput, SolidOutput, Solidify, Targets,
};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Selection};
use cadmpeg_ir::topology::Unstated;

use super::datums;
use super::selections::{self, unread_construction, Place};
use crate::operation::{BooleanKind, Curve, Effect, Operation, ToolBody};

pub(super) struct Stated {
    pub(super) operation: FeatureOperation,
    pub(super) unstated: Option<Unstated>,
}

pub(super) fn design(
    operation: &Operation,
    place: Place<'_>,
    options: NativeOptions,
) -> Result<Stated, CodecError> {
    Ok(Stated {
        operation: feature_operation(operation, place, options)?,
        unstated: operation.unread_operand().then_some(Unstated::Members),
    })
}

fn feature_operation(
    operation: &Operation,
    place: Place<'_>,
    options: NativeOptions,
) -> Result<FeatureOperation, CodecError> {
    let at = || place.anchor();
    Ok(match operation {
        Operation::Sketch(sketch) => FeatureOperation::Sketch(sketch.id.clone()),
        Operation::UnreadSketch => FeatureOperation::unresolved(OperationFamily::Sketch),
        Operation::Origin { plane } => datums::datum(datums::origin(*plane, at())?, options),
        Operation::Point => datums::datum(
            DatumElement::Points(vec![unread_construction(at())]),
            options,
        ),
        Operation::Plane => datums::datum(DatumElement::Plane(unread_construction(at())), options),
        Operation::AxisSystem => {
            datums::datum(DatumElement::Frame(unread_construction(at())), options)
        }
        Operation::Curve(kind) => curve(*kind, place),
        Operation::Extrude { effect } => extrude(solid(*effect, place), place),
        Operation::SurfaceExtrude => extrude(
            SolidOutput {
                body: Some(BodyForm::Sheet),
                boolean: Some(Boolean::NewBody),
                ..SolidOutput::new()
            },
            place,
        ),
        Operation::Revolve { effect } => {
            FeatureOperation::Revolve(Box::new(Revolve::new(unread(place), solid(*effect, place))))
        }
        Operation::Sweep { effect } => FeatureOperation::Sweep(Box::new(Sweep::new(
            SweepSection::Profile(unread(place)),
            unread(place),
            SweepControls::new(),
            SpineLimits::new(),
            solid(*effect, place),
        ))),
        Operation::Stiffener => FeatureOperation::Rib(Box::new(Rib {
            boolean: Some(boolean(Effect::Add, place)),
            ..Rib::new(unread(place))
        })),
        Operation::Loft => FeatureOperation::unresolved(OperationFamily::Loft),
        Operation::EdgeFillet => fillet(FilletSet::Edges {
            edges: unread(place),
            section: FilletSection::new(),
            spine: None,
            hold: [None, None],
        }),
        Operation::TritangentFillet => fillet(FilletSet::FullRound {
            first: RoundSide::Faces(unread(place)),
            center: unread(place),
            second: RoundSide::Faces(unread(place)),
        }),
        Operation::FaceFillet => FeatureOperation::unresolved(OperationFamily::Fillet),
        Operation::Chamfer => FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet::new(unread(place))],
            ..Chamfer::new(BlendControls::default())
        })),
        Operation::Shell => FeatureOperation::Shell(Box::new(ShellFeature::new(unread(place)))),
        Operation::Draft => FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(unread(place)),
                ..DraftSet::new()
            }],
            ..Draft::new()
        })),
        Operation::ThickSurface => FeatureOperation::Thicken(Box::new(Thicken::new(unread(place)))),
        Operation::OffsetSurface => offset(
            OffsetResult::Copy(SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
                ..SheetOutput::new()
            }),
            place,
        ),
        Operation::Thickness => offset(OffsetResult::Move {}, place),
        Operation::Hole => hole(place),
        Operation::Thread => {
            FeatureOperation::Thread(Box::new(Thread::new(unread(place), ThreadSpec::new())))
        }
        Operation::Pattern => FeatureOperation::unresolved(OperationFamily::Pattern),
        Operation::Template => FeatureOperation::unresolved(OperationFamily::TemplateInstance),
        Operation::Boolean { kind, tool } => combine(*kind, tool.as_ref(), place)?,
        Operation::Split => split(selections::own_body(place)?, place),
        Operation::SurfaceSplit => split(unread(place), place),
        Operation::Trim => FeatureOperation::Split(Box::new(Split::new(SplitMode::Mutual {
            elements: unread(place),
            kept: None,
        }))),
        Operation::RemoveFace => FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
            heal: Some(Heal::Extend),
            ..DeleteFaces::new(unread(place))
        })),
        Operation::Fill => FeatureOperation::Patch(Box::new(Patch::new(
            PatchBounds::Loops {
                outer: vec![PatchEdge::new(unread(place))],
                inner: Vec::new(),
            },
            SheetOutput::new(),
        ))),
        Operation::Join => knit(None, Some(Boolean::NewBody), place),
        Operation::CloseSurface => knit(Some(Solidify::CapPlanarOpenings), None, place),
        Operation::SewSurface => FeatureOperation::Graft(Box::new(Graft::new(
            selections::own_body(place)?,
            unread(place),
        ))),
        Operation::Extract => FeatureOperation::Extract(Box::new(Extract::new(unread(place)))),
        Operation::Extrapolate => FeatureOperation::Extend(Box::new(Extend::new(unread(place)))),
        Operation::Transform => FeatureOperation::unresolved(OperationFamily::TransformBodies),
        Operation::Shape(family) => FeatureOperation::unresolved(*family),
        Operation::Stored | Operation::StoredSolid => FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
        Operation::Wall => {
            FeatureOperation::SheetMetal(Box::new(SheetMetal::new(SheetMetalKind::Wall {
                profile: unread(place),
                thickness: None,
                side: None,
                rule: None,
            })))
        }
        Operation::SheetMetal => FeatureOperation::unresolved(OperationFamily::SheetMetal),
        Operation::Native { class } => native(class)?,
        Operation::Unread => native(PLACEHOLDER_CLASS)?,
    })
}

const PLACEHOLDER_CLASS: &str = "feature";

fn native(class: &str) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::native(
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), class)
            .ok_or_else(|| CodecError::malformed("CATIA compact class name is blank"))?,
    ))
}

const fn unread<O: MemberOrder>(place: Place<'_>) -> Selection<O> {
    selections::unread(place.anchor())
}

pub(super) const fn boolean(effect: Effect, place: Place<'_>) -> Boolean {
    match (effect, place) {
        (Effect::Add, Place::Body { first: true, .. }) => Boolean::NewBody,
        (Effect::Add, _) => apply(BooleanOp::Join, place),
        (Effect::Remove, _) => apply(BooleanOp::Cut, place),
    }
}

pub(super) fn inferred_boolean(operation: &FeatureOperation) -> Option<&'static str> {
    const OUTPUT: &str = "definition.operation.value.output.boolean";
    const RIB: &str = "definition.operation.value.boolean";

    let solid = |output: &SolidOutput| {
        let sheet = matches!(output.body, Some(BodyForm::Sheet));
        (!sheet && output.boolean == Some(Boolean::NewBody)).then_some(OUTPUT)
    };
    match operation {
        FeatureOperation::Extrude(extrude) => solid(&extrude.output),
        FeatureOperation::Revolve(revolve) => solid(&revolve.output),
        FeatureOperation::Sweep(sweep) => solid(&sweep.output),
        FeatureOperation::Loft(loft) => solid(&loft.output),
        FeatureOperation::Rib(rib) => (rib.boolean == Some(Boolean::NewBody)).then_some(RIB),
        _ => None,
    }
}

const fn apply(op: BooleanOp, place: Place<'_>) -> Boolean {
    Boolean::Apply {
        op,
        targets: targets(place),
    }
}

const fn targets(place: Place<'_>) -> Option<Targets> {
    match place {
        Place::Body { .. } => None,
        Place::Unordered { .. } => Some(Targets::unread(Anchor::Current)),
    }
}

fn solid(effect: Effect, place: Place<'_>) -> SolidOutput {
    SolidOutput {
        boolean: Some(boolean(effect, place)),
        ..SolidOutput::new()
    }
}

fn extrude(output: SolidOutput, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude::new(unread(place), output)))
}

fn curve(kind: Curve, place: Place<'_>) -> FeatureOperation {
    let helix =
        |shape| CurveDefinition::Helix(Helix::new(unread_construction(place.anchor()), shape));
    let operand = || CombineOperand::new(unread(place));
    FeatureOperation::Curve(Box::new(CurveFeature::new(match kind {
        Curve::Line => CurveDefinition::Constructed(unread_construction(place.anchor())),
        Curve::Helix => helix(HelixShape::Helix {
            law: None,
            taper: None,
        }),
        Curve::Spiral => helix(HelixShape::Spiral { law: None }),
        Curve::Intersection => CurveDefinition::Intersection {
            first: unread(place),
            second: unread(place),
        },
        Curve::Projection => CurveDefinition::Projection {
            source: unread(place),
            onto: unread(place),
            direction: None,
        },
        Curve::Combined => CurveDefinition::Combined {
            first: operand(),
            second: operand(),
            nearest: None,
        },
    })))
}

fn fillet(set: FilletSet) -> FeatureOperation {
    FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![set],
        ..Fillet::new(BlendControls::default())
    }))
}

pub(super) const fn blend_controls() -> BlendControls {
    BlendControls::new()
}
fn offset(result: OffsetResult, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet::new(unread(place))],
        ..Offset::new(result)
    }))
}

fn hole(place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Hole(Box::new(Hole {
        targets: targets(place),
        ..Hole::new(
            HolePositions::Points {
                points: unread(place),
                centers: None,
            },
            HoleShape::Bore(Bore::new()),
        )
    }))
}

fn split(
    targets: cadmpeg_ir::design::selection::SetSelection,
    place: Place<'_>,
) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
        targets: Some(targets),
        tools: SplitTool::Geometry {
            tools: unread(place),
            extend: None,
        },
        method: None,
        kept: None,
    })))
}

fn knit(solid: Option<Solidify>, boolean: Option<Boolean>, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Knit(Box::new(Knit::new(
        unread(place),
        SheetOutput {
            solid,
            boolean,
            ..SheetOutput::new()
        },
    )))
}

fn combine(
    kind: BooleanKind,
    tool: Option<&ToolBody>,
    place: Place<'_>,
) -> Result<FeatureOperation, CodecError> {
    let tools = match tool {
        Some(tool) => selections::named(
            Anchor::Pinned(Position::After(Member::Container(tool.container.clone()))),
            vec![selections::picked_record(
                PickTarget::ContainerResult(tool.container.clone()),
                &tool.object_record,
            )?],
        )?,
        None => unread(place),
    };
    Ok(FeatureOperation::Combine(Box::new(Combine {
        target: Some(selections::own_body(place)?),
        op: Some(match kind {
            BooleanKind::Add => BooleanOp::Join,
            BooleanKind::Remove => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
            BooleanKind::Assemble => BooleanOp::Assemble,
        }),
        tools_after: Some(ToolDisposition::Absorbed),
        ..Combine::new(tools)
    })))
}

#[cfg(test)]
mod tests;

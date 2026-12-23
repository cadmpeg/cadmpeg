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

/// The design operation and whether the feature leaves a stored operand unread.
pub(super) struct Stated {
    pub(super) operation: FeatureOperation,
    pub(super) unstated: Option<Unstated>,
}

/// The design operation of `operation` at `place`. `options` are the options
/// of an operation that the decoder admits from a design object.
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
            },
            place,
        ),
        Operation::Revolve { effect } => FeatureOperation::Revolve(Box::new(Revolve {
            profile: unread(place),
            loops: None,
            axis: None,
            span: None,
            fit: None,
            output: solid(*effect, place),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Sweep { effect } => FeatureOperation::Sweep(Box::new(Sweep {
            section: SweepSection::Profile(unread(place)),
            path: unread(place),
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
            output: solid(*effect, place),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Stiffener => FeatureOperation::Rib(Box::new(Rib {
            profile: unread(place),
            thickness: None,
            growth: None,
            flipped: None,
            extent: None,
            draft: None,
            thickness_at: None,
            root_fillet: None,
            extend_profile: None,
            boolean: Some(boolean(Effect::Add, place)),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Loft => FeatureOperation::unresolved(OperationFamily::Loft),
        Operation::EdgeFillet => fillet(FilletSet::Edges {
            edges: unread(place),
            section: FilletSection {
                size: None,
                profile: None,
                weight: None,
            },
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
            sets: vec![ChamferSet {
                edges: unread(place),
                size: None,
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: blend_controls(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Shell => FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: None,
            removed: unread(place),
            thickness: None,
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Draft => FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(unread(place)),
                fixed: None,
                angle: None,
            }],
            pull: None,
            neutral: None,
            parting: None,
            steps: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::ThickSurface => FeatureOperation::Thicken(Box::new(Thicken {
            faces: unread(place),
            thickness: None,
            boolean: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::OffsetSurface => offset(
            OffsetResult::Copy(SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
            }),
            place,
        ),
        Operation::Thickness => offset(OffsetResult::Move {}, place),
        Operation::Hole => hole(place),
        Operation::Thread => FeatureOperation::Thread(Box::new(Thread {
            face: unread(place),
            start: None,
            spec: ThreadSpec {
                standard: None,
                major_diameter: None,
                minor_diameter: None,
                pitch_diameter: None,
                pitch: None,
                hand: None,
                length: None,
                modeled: None,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Pattern => FeatureOperation::unresolved(OperationFamily::Pattern),
        Operation::Template => FeatureOperation::unresolved(OperationFamily::TemplateInstance),
        Operation::Boolean { kind, tool } => combine(*kind, tool.as_ref(), place)?,
        Operation::Split => split(selections::own_body(place)?, place),
        Operation::SurfaceSplit => split(unread(place), place),
        Operation::Trim => FeatureOperation::Split(Box::new(Split {
            mode: SplitMode::Mutual {
                elements: unread(place),
                kept: None,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::RemoveFace => FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
            faces: unread(place),
            heal: Some(Heal::Extend),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Fill => FeatureOperation::Patch(Box::new(Patch {
            bounds: PatchBounds::Loops {
                outer: vec![PatchEdge {
                    curve: unread(place),
                    condition: None,
                }],
                inner: Vec::new(),
            },
            passing: None,
            planar: None,
            simplified: None,
            output: SheetOutput {
                solid: None,
                boolean: None,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Join => knit(None, Some(Boolean::NewBody), place),
        Operation::CloseSurface => knit(Some(Solidify::CapPlanarOpenings), None, place),
        Operation::SewSurface => FeatureOperation::Graft(Box::new(Graft {
            body: selections::own_body(place)?,
            sheet: unread(place),
            flip: None,
            simplify: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Extract => FeatureOperation::Extract(Box::new(Extract {
            source: unread(place),
            reversed: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Extrapolate => FeatureOperation::Extend(Box::new(Extend {
            edges: unread(place),
            limit: None,
            method: None,
            output: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::Transform => FeatureOperation::unresolved(OperationFamily::TransformBodies),
        Operation::Shape(family) => FeatureOperation::unresolved(*family),
        Operation::Stored | Operation::StoredSolid => FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
        Operation::Wall => FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::Wall {
                profile: unread(place),
                thickness: None,
                side: None,
                rule: None,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        Operation::SheetMetal => FeatureOperation::unresolved(OperationFamily::SheetMetal),
        Operation::Native { class } => native(class)?,
        Operation::Unread => native(PLACEHOLDER_CLASS)?,
    })
}

/// The class of the native placeholder for a member whose record is unread.
const PLACEHOLDER_CLASS: &str = "feature";

fn native(class: &str) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("catia"), class)
            .ok_or_else(|| CodecError::malformed("CATIA compact class name is blank"))?,
        marker: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

const fn unread<O: MemberOrder>(place: Place<'_>) -> Selection<O> {
    selections::unread(place.anchor())
}

/// A solid feature of a body combines with that body, and the first of a
/// body with no material makes the body.
pub(super) const fn boolean(effect: Effect, place: Place<'_>) -> Boolean {
    match (effect, place) {
        (Effect::Add, Place::Body { first: true, .. }) => Boolean::NewBody,
        (Effect::Add, _) => apply(BooleanOp::Join, place),
        (Effect::Remove, _) => apply(BooleanOp::Cut, place),
    }
}

/// The field of a solid feature's `NewBody`. The file stores no Boolean: the
/// value follows from the order of the body's members. A class that makes a
/// sheet or a surface states its own.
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

const fn solid(effect: Effect, place: Place<'_>) -> SolidOutput {
    SolidOutput {
        body: None,
        boolean: Some(boolean(effect, place)),
    }
}

fn extrude(output: SolidOutput, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: unread(place),
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn curve(kind: Curve, place: Place<'_>) -> FeatureOperation {
    let helix = |shape| {
        CurveDefinition::Helix(Helix {
            placement: unread_construction(place.anchor()),
            start: None,
            shape,
            hand: None,
        })
    };
    let operand = || CombineOperand {
        curve: unread(place),
        direction: None,
    };
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition: match kind {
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
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn fillet(set: FilletSet) -> FeatureOperation {
    FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![set],
        controls: blend_controls(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) const fn blend_controls() -> BlendControls {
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

fn offset(result: OffsetResult, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces: unread(place),
            distance: None,
        }],
        result,
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn hole(place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Points {
            points: unread(place),
            centers: None,
        },
        start: None,
        direction: None,
        shape: HoleShape::Bore(Bore {
            diameter: None,
            head: None,
            taper: None,
            bottom: None,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent: None,
        standard: None,
        thread: None,
        targets: targets(place),
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn split(
    targets: cadmpeg_ir::design::selection::SetSelection,
    place: Place<'_>,
) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Geometry {
                tools: unread(place),
                extend: None,
            },
            method: None,
            kept: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn knit(solid: Option<Solidify>, boolean: Option<Boolean>, place: Place<'_>) -> FeatureOperation {
    FeatureOperation::Knit(Box::new(Knit {
        elements: unread(place),
        tolerance: None,
        simplify: None,
        healing: None,
        federation: None,
        output: SheetOutput { solid, boolean },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A Boolean acts on the body that lists it and absorbs its tool, whose
/// result it picks at the tool's rollback position.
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
        tools,
        op: Some(match kind {
            BooleanKind::Add => BooleanOp::Join,
            BooleanKind::Remove => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
            BooleanKind::Assemble => BooleanOp::Assemble,
        }),
        tools_after: Some(ToolDisposition::Absorbed),
        new_component: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

#[cfg(test)]
mod tests;

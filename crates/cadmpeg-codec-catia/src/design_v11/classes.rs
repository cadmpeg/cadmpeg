// SPDX-License-Identifier: Apache-2.0
//! The operation of each compact feature class (`catia.md` §7.3.2, Feature
//! classes).

use cadmpeg_ir::design::feature::OperationFamily;

use crate::operation::{BooleanKind, Curve, Effect, Operation, PrincipalPlane};

/// The class of a sketch record.
pub(crate) const SKETCH: &str = "PRTSketch";

/// The class of a sketch record in a catalog that opens with
/// `catalogManager`.
pub(crate) const EARLY_SKETCH: &str = "Sketch";

/// The classes of the record that places a sketch.
pub(crate) const SKETCH_SUPPORTS: [&str; 2] = ["SketchSupport", "AbsoluteAxis"];

/// Whether `class` is a class of a sketch record.
pub(crate) fn is_sketch(class: &str) -> bool {
    matches!(class, SKETCH | EARLY_SKETCH)
}

/// The class of a solid without a history.
pub(crate) const STORED_SOLID: &str = "Solid";

/// The class of the part's own planes and of a plane its tree lists with no
/// construction kind.
pub(crate) const PLANE: &str = "GSMPlane";

/// The class of the point where an element ends in a direction.
pub(crate) const EXTREMUM: &str = "GSMExtremum";

/// The class of a feature that lists the results it states.
pub(crate) const RESULT_LIST: &str = "GSMMultiSel";

/// The class of an axis system.
pub(crate) const AXIS_SYSTEM: &str = "AxisSystem";

/// The principal-plane classes of a catalog that opens with `catalogManager`.
pub(crate) const PRINCIPAL_PLANES: [&str; 3] = ["xy-plane", "yz-plane", "zx-plane"];

/// The classes of plane records.
pub(crate) const PLANES: [&str; 11] = [
    PLANE,
    "GSMPlane2Lines",
    "GSMPlane3Points",
    "GSMPlaneAngle",
    "GSMPlaneBetween",
    "GSMPlaneEquation",
    "GSMPlaneMean",
    "GSMPlaneNormal",
    "GSMPlaneOffset",
    "GSMPlaneOffsetPt",
    "GSMPlaneTangent",
];

/// The operation of each feature class. A class with none here holds no
/// operation the decoder knows.
pub(crate) fn operation(class: &str) -> Operation {
    match class {
        SKETCH | EARLY_SKETCH => Operation::UnreadSketch,
        "GSMPoint" | "GSMPointBetween" | "GSMPointCenter" | "GSMPointCoord" | "GSMPointOnCurve"
        | "GSMPointOnPlane" | "GSMPointOnSurface" | EXTREMUM => Operation::Point,
        AXIS_SYSTEM => Operation::AxisSystem,
        "GSMLine" | "GSMLinePtDir" | "GSMLinePtPt" | "GSMAxisLine" => Operation::Curve(Curve::Line),
        "GSMHelix" => Operation::Curve(Curve::Helix),
        "GSMSpiral" => Operation::Curve(Curve::Spiral),
        "GSMIntersect" => Operation::Curve(Curve::Intersection),
        "GSMProject" => Operation::Curve(Curve::Projection),
        "GSMCombine" => Operation::Curve(Curve::Combined),
        "Pad" => Operation::Extrude {
            effect: Effect::Add,
        },
        "Pocket" | "CATSmCutOut" => Operation::Extrude {
            effect: Effect::Remove,
        },
        "GSMExtrude" => Operation::SurfaceExtrude,
        "Shaft" => Operation::Revolve {
            effect: Effect::Add,
        },
        "Groove" => Operation::Revolve {
            effect: Effect::Remove,
        },
        "Rib" => Operation::Sweep {
            effect: Effect::Add,
        },
        "Slot" => Operation::Sweep {
            effect: Effect::Remove,
        },
        "Stiffener" => Operation::Stiffener,
        "GSMLoft" | "GSMBlend" => Operation::Loft,
        "EdgeFillet" | "CATSmCorner" => Operation::EdgeFillet,
        "TritangentFillet" => Operation::TritangentFillet,
        "FaceFillet" => Operation::FaceFillet,
        "Chamfer" | "CATSmChamfer" => Operation::Chamfer,
        "Shell" => Operation::Shell,
        "Draft" => Operation::Draft,
        "ThickSurface" => Operation::ThickSurface,
        "GSMOffset" => Operation::OffsetSurface,
        "Thickness" => Operation::Thickness,
        "Hole" | "CATSm_Hole3D" | "CATSmHole" => Operation::Hole,
        // Principal planes of a catalog that opens with `catalogManager`.
        "xy-plane" => Operation::Origin {
            plane: PrincipalPlane::Xy,
        },
        "yz-plane" => Operation::Origin {
            plane: PrincipalPlane::Yz,
        },
        "zx-plane" => Operation::Origin {
            plane: PrincipalPlane::Zx,
        },
        "Thread" => Operation::Thread,
        "RectPattern" | "CircPattern" | "UserPattern" | "Mirror" | "CATSHM_RectPattern"
        | "CATSHM_CircPattern" | "CATSHM_Mirror" => Operation::Pattern,
        "UdfFeature" => Operation::Template,
        "Split" => Operation::Split,
        "GSMSplit" => Operation::SurfaceSplit,
        "GSMTrim" => Operation::Trim,
        "RemoveFace" => Operation::RemoveFace,
        "GSMFill" | "StFillFeature" => Operation::Fill,
        "GSMAssemble" | "GSMHealing" => Operation::Join,
        "CloseSurface" => Operation::CloseSurface,
        "SewSurface" => Operation::SewSurface,
        "GSMExtract" | "GSMMultiExtract" | "GSMBoundary" | "GSMNear" | "GSMInverse" => {
            Operation::Extract
        }
        "GSMExtrapol" => Operation::Extrapolate,
        "GSMTranslate" | "GSMRotate" | "GSMSymmetry" | "GSMScaling" | "GSMAxisToAxis" => {
            Operation::Transform
        }
        "GSMSweep" => Operation::Shape(OperationFamily::Sweep),
        "GSMRevol" => Operation::Shape(OperationFamily::Revolve),
        "GSMFillet" => Operation::Shape(OperationFamily::Fillet),
        "GSMCircle" | "GSMCurve" | "GSMCorner" | "GSMCurvePar" | "GSMConnect"
        | "GSMCurveSmooth" | "St3DCurveFeature" => Operation::Shape(OperationFamily::Curve),
        "GSMBiDim" | "GSMMonoDim" | "GSMZeroDim" => Operation::Stored,
        STORED_SOLID => Operation::StoredSolid,
        "CATSmd_Wall" => Operation::Wall,
        class if SHEET_METAL.contains(&class) => Operation::SheetMetal,
        class if PLANES.contains(&class) => Operation::Plane,
        class => boolean(class).map_or_else(
            || Operation::Native {
                class: class.to_owned(),
            },
            |kind| Operation::Boolean { kind, tool: None },
        ),
    }
}

/// Whether a record of `class` is a point, a plane, an axis system, or a line
/// that it or another record defines.
pub(crate) fn states_datum(class: &str) -> bool {
    matches!(class, "GSMPoint" | PLANE | AXIS_SYSTEM | "GSMLine") || defines_itself(class)
}

/// Whether a record of `class` is a point, a plane, or a line whose own fields
/// define it.
pub(super) fn defines_itself(class: &str) -> bool {
    !matches!(class, "GSMPoint" | PLANE | "GSMLine")
        && matches!(
            operation(class),
            Operation::Point | Operation::Plane | Operation::Curve(Curve::Line)
        )
}

/// The classes of the features of a sheet-metal part.
pub(super) const SHEET_METAL: [&str; 22] = [
    "ShePart",
    "PredefinedFlange",
    "CATSmd_Stamp",
    "CATSmCorner",
    "CATSmChamfer",
    "CATSmCutOut",
    "CATSmHole",
    "CATSm_Hole3D",
    "CATSmd_Extrusion",
    "CATSmd_Wall",
    "CATSmd_NewWallOnEdge",
    "CATSmd_WallOnEdge",
    "CATSma_Web",
    "CATSmd_Bend",
    "CATSm_FlatBend",
    "CATSm_Unfold",
    "CATSm_Fold",
    "CATSm_ExtrudedHolePunch",
    "CATSmd_BendExtremity",
    "CATSHM_RectPattern",
    "CATSHM_CircPattern",
    "CATSHM_Mirror",
];

/// The solid feature classes: a set that lists one of them is a body.
pub(super) const BODY_FEATURES: [&str; 22] = [
    "Pad",
    "Pocket",
    "Shaft",
    "Groove",
    "Hole",
    "Rib",
    "Slot",
    "Stiffener",
    "EdgeFillet",
    "TritangentFillet",
    "FaceFillet",
    "Chamfer",
    "Draft",
    "Shell",
    "Thickness",
    "ThickSurface",
    "CloseSurface",
    "SewSurface",
    "Split",
    "RemoveFace",
    "Thread",
    "Mirror",
];

/// The combination of a Boolean feature class.
pub(crate) fn boolean(class: &str) -> Option<BooleanKind> {
    match class {
        "Add" => Some(BooleanKind::Add),
        "Remove" => Some(BooleanKind::Remove),
        "Intersect" => Some(BooleanKind::Intersect),
        "Assemble" => Some(BooleanKind::Assemble),
        _ => None,
    }
}

/// The class of a record that a compact class names. A blank entry names none.
pub(crate) fn read(name: &str) -> Option<&str> {
    (!name.trim().is_empty()).then_some(name)
}

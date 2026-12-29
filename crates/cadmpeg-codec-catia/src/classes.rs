// SPDX-License-Identifier: Apache-2.0
//! The operation of each compact feature class (`catia.md` §7.3.2, Feature
//! classes).

use cadmpeg_ir::design::feature::OperationFamily;

use crate::operation::{BooleanKind, Curve, Effect, Operation, PrincipalPlane};

pub(crate) const SKETCH: &str = "PRTSketch";

pub(crate) const EARLY_SKETCH: &str = "Sketch";

pub(crate) const SKETCH_SUPPORTS: [&str; 2] = ["SketchSupport", "AbsoluteAxis"];

pub(crate) fn is_sketch(class: &str) -> bool {
    matches!(class, SKETCH | EARLY_SKETCH)
}

/// The class of the record that holds a pattern's copies of its features.
pub(crate) const GENERATIVE_TOOL: &str = "GenerativeTool";

pub(crate) const STORED_SOLID: &str = "Solid";

pub(crate) const PLANE: &str = "GSMPlane";

pub(crate) const EXTREMUM: &str = "GSMExtremum";

pub(crate) const RESULT_LIST: &str = "GSMMultiSel";

pub(crate) const AXIS_SYSTEM: &str = "AxisSystem";

pub(crate) const PRINCIPAL_PLANES: [&str; 3] = ["xy-plane", "yz-plane", "zx-plane"];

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

pub(crate) fn states_datum(class: &str) -> bool {
    matches!(class, "GSMPoint" | PLANE | AXIS_SYSTEM | "GSMLine") || defines_itself(class)
}

pub(super) fn defines_itself(class: &str) -> bool {
    !matches!(class, "GSMPoint" | PLANE | "GSMLine")
        && matches!(
            operation(class),
            Operation::Point | Operation::Plane | Operation::Curve(Curve::Line)
        )
}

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

/// Whether a feature of `class` leaves a solid. A body lists such a feature; a
/// set of geometry does not.
pub(super) fn makes_solid(class: &str) -> bool {
    BODY_FEATURES.contains(&class)
        || boolean(class).is_some()
        || SHEET_METAL.contains(&class)
        || matches!(
            class,
            STORED_SOLID | "MultiPad" | "RectPattern" | "CircPattern" | "UserPattern"
        )
        || class.starts_with("Manifold Solid")
}

pub(crate) fn boolean(class: &str) -> Option<BooleanKind> {
    match class {
        "Add" => Some(BooleanKind::Add),
        "Remove" => Some(BooleanKind::Remove),
        "Intersect" => Some(BooleanKind::Intersect),
        "Assemble" => Some(BooleanKind::Assemble),
        _ => None,
    }
}

pub(crate) fn read(name: &str) -> Option<&str> {
    (!name.trim().is_empty()).then_some(name)
}

pub(crate) const ELEMENT_PREFIX: &str = "2D";
pub(crate) const FIT_POINT_CLASS: &str = "2DCstPoint";

pub(crate) const PROJECTED_CLASSES: [&str; 4] = [
    "R7Imported3DGeometry",
    "Imported3DGeometry",
    "ImportedGeometry",
    "Imported3DArc",
];

pub(crate) fn is_drawn_class(class: &str) -> bool {
    class.starts_with(ELEMENT_PREFIX)
        || matches!(class, "Point" | "Line" | "Circle" | "Ellipse")
        || PROJECTED_CLASSES.contains(&class)
}

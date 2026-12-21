// SPDX-License-Identifier: Apache-2.0
//! The operation of each compact feature class (`catia.md` §7.3.2, Feature
//! classes).

use crate::operation::{BooleanKind, Curve, Effect, Operation, PrincipalPlane};

/// The class of a sketch record.
pub(crate) const SKETCH: &str = "PRTSketch";

/// The class of the part's own planes and of a plane its tree lists with no
/// construction kind.
pub(crate) const PLANE: &str = "GSMPlane";

/// The principal-plane classes of a catalog that opens with `catalogManager`.
pub(crate) const PRINCIPAL_PLANES: [&str; 3] = ["xy-plane", "yz-plane", "zx-plane"];

/// The classes of plane records.
pub(crate) const PLANES: [&str; 9] = [
    PLANE,
    "GSMPlane2Lines",
    "GSMPlaneAngle",
    "GSMPlaneBetween",
    "GSMPlaneEquation",
    "GSMPlaneNormal",
    "GSMPlaneOffset",
    "GSMPlaneOffsetPt",
    "GSMPlaneTangent",
];

/// The operation of each feature class. A class with none here holds no
/// operation the decoder knows.
pub(crate) fn operation(class: &str) -> Operation {
    match class {
        SKETCH | "Sketch" => Operation::UnreadSketch,
        "Point" | "GSMPoint" | "GSMPointBetween" | "GSMPointCenter" | "GSMPointCoord"
        | "GSMPointOnCurve" | "GSMPointOnPlane" | "GSMPointOnSurface" => Operation::Point,
        "AxisSystem" => Operation::AxisSystem,
        "Line" | "GSMLine" | "GSMLinePtDir" | "GSMLinePtPt" | "GSMAxisLine" => {
            Operation::Curve(Curve::Line)
        }
        "GSMHelix" => Operation::Curve(Curve::Helix),
        "GSMSpiral" => Operation::Curve(Curve::Spiral),
        "GSMIntersect" => Operation::Curve(Curve::Intersection),
        "GSMProject" => Operation::Curve(Curve::Projection),
        "GSMCombine" => Operation::Curve(Curve::Combined),
        "Pad" => Operation::Extrude {
            effect: Effect::Add,
        },
        "Pocket" => Operation::Extrude {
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
        "GSMLoft" => Operation::Loft,
        "EdgeFillet" => Operation::EdgeFillet,
        "TritangentFillet" => Operation::TritangentFillet,
        "Chamfer" => Operation::Chamfer,
        "Shell" => Operation::Shell,
        "Draft" => Operation::Draft,
        "ThickSurface" => Operation::ThickSurface,
        "GSMOffset" => Operation::OffsetSurface,
        "Thickness" => Operation::Thickness,
        "Hole" | "CATSm_Hole3D" => Operation::Hole,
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
        "RectPattern" | "CircPattern" | "UserPattern" | "Mirror" => Operation::Pattern,
        "UdfFeature" => Operation::Template,
        "Split" => Operation::Split,
        "GSMSplit" => Operation::SurfaceSplit,
        "GSMTrim" => Operation::Trim,
        "RemoveFace" => Operation::RemoveFace,
        "GSMFill" => Operation::Fill,
        "GSMAssemble" => Operation::Join,
        "CloseSurface" => Operation::CloseSurface,
        "SewSurface" => Operation::SewSurface,
        "GSMExtract" | "GSMBoundary" => Operation::Extract,
        "GSMExtrapol" => Operation::Extrapolate,
        "GSMTranslate" | "GSMRotate" | "GSMSymmetry" => Operation::Transform,
        "CATSmd_Wall" => Operation::Wall,
        "ShePart"
        | "PredefinedFlange"
        | "CATSmd_Stamp"
        | "CATSmCorner"
        | "CATSmCutOut"
        | "CATSmd_Extrusion"
        | "CATSmd_NewWallOnEdge"
        | "CATSm_ExtrudedHolePunch"
        | "CATSmd_BendExtremity" => Operation::SheetMetal,
        class if PLANES.contains(&class) => Operation::Plane,
        class => boolean(class).map_or_else(
            || Operation::Native {
                class: class.to_owned(),
            },
            |kind| Operation::Boolean { kind, tool: None },
        ),
    }
}

/// The solid feature classes: a set that lists one of them is a body.
pub(super) const BODY_FEATURES: [&str; 21] = [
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

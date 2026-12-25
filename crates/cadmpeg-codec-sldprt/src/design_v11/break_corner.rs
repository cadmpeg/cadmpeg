// SPDX-License-Identifier: Apache-2.0
//! Break Corner (`moBreakCornerFeat_c`), typed as a `BreakCorner` (§6.6).
//!
//! The corners are the edges that the feature's edge objects name by their
//! bounding faces, and the size is the feature's length. The decoder does not
//! read the shape from the record: the solids before and after the feature
//! state it. A round leaves a cylinder of the size that is tangent to both
//! bounding planes, and a chamfer leaves a plane that cuts the size from both.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sheet_metal::{CornerBreak, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// The class of a break corner.
pub(super) const CLASS: &str = "moBreakCornerFeat_c";

/// The largest sine of the angle between two directions that are parallel,
/// and the largest cosine between two that are perpendicular.
const ANGULAR: f64 = 1.0e-8;

/// What the records of the break corners state.
#[derive(Default)]
pub(super) struct Stated {
    /// The operation of each break corner whose corners and size are read. Its
    /// shape is the source's until the solids prove one.
    pub(super) operations: BTreeMap<FeatureId, FeatureOperation>,
    /// What each other break corner lacks.
    pub(super) missing: BTreeMap<FeatureId, &'static str>,
}

/// The operation of the break corner of `corners` and `size`, whose shape no
/// solid has proven.
pub(super) fn operation(
    corners: SetSelection,
    size: Dimension<PositiveLength>,
) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::BreakCorner {
            corners,
            size: Some(size),
            shape: CornerBreak::Native(cadmpeg_core::nonblank_literal!("sldprt:break_corner")),
        },
        allowance: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A corner edge of a stored state between two plane faces.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Corner {
    /// A point of the edge.
    pub(super) point: Point3,
    /// The unit direction of the edge.
    pub(super) along: Vector3,
    /// The unit normals of the planes of its two faces.
    pub(super) normals: [Vector3; 2],
}

/// The surface of a face that a broken corner can leave.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Carrier {
    Plane {
        point: Point3,
        normal: Vector3,
    },
    Cylinder {
        point: Point3,
        axis: Vector3,
        radius: f64,
    },
}

impl Carrier {
    pub(super) fn of(geometry: &SolvedSurfaceGeometry) -> Option<Self> {
        match geometry {
            SolvedSurfaceGeometry::Plane(plane) => Some(Self::Plane {
                point: plane.origin().get(),
                normal: *plane.frame().axis().as_raw(),
            }),
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(Self::Cylinder {
                point: cylinder.origin().get(),
                axis: *cylinder.frame().axis().as_raw(),
                radius: cylinder.radius().get(),
            }),
            _ => None,
        }
    }
}

/// The plane and cylinder surfaces of the faces of `state`.
pub(super) fn carriers(state: &HeldState) -> Vec<Carrier> {
    let faces = state
        .records
        .faces
        .iter()
        .map(|face| &face.surface)
        .collect::<std::collections::HashSet<_>>();
    state
        .records
        .surfaces
        .iter()
        .filter(|surface| faces.contains(&surface.id))
        .filter_map(|surface| Carrier::of(surface.geometry.solved()?))
        .collect()
}

fn near(left: f64, right: f64) -> bool {
    (left - right).abs() <= LINEAR_RESOLUTION_MM
}

impl Corner {
    /// The shape that `carrier` gives this corner when it is broken by `size`.
    fn shape(&self, carrier: &Carrier, size: f64) -> Option<CornerBreak> {
        match carrier {
            Carrier::Cylinder {
                point,
                axis,
                radius,
            } => {
                let offset = point.vector_from(self.point);
                (near(*radius, size)
                    && axis.cross(self.along).norm() <= ANGULAR
                    && self
                        .normals
                        .iter()
                        .all(|normal| near(offset.dot(*normal).abs(), size)))
                .then_some(CornerBreak::Round)
            }
            Carrier::Plane { point, normal } => {
                let height = point.vector_from(self.point).dot(*normal).abs();
                (height > LINEAR_RESOLUTION_MM
                    && normal.dot(self.along).abs() <= ANGULAR
                    && self.normals.iter().all(|side| {
                        let leg = self.along.cross(*side);
                        near(leg.dot(*normal).abs() * size, height)
                    }))
                .then_some(CornerBreak::Chamfer)
            }
        }
    }

    /// The shapes that the surfaces `carriers` give this corner.
    fn shapes(&self, carriers: &[Carrier], size: f64) -> [bool; 2] {
        let mut found = [false; 2];
        for carrier in carriers {
            match self.shape(carrier, size) {
                Some(CornerBreak::Round) => found[0] = true,
                Some(CornerBreak::Chamfer) => found[1] = true,
                Some(CornerBreak::Native(_)) | None => {}
            }
        }
        found
    }
}

/// The one shape that every corner of `corners` takes between the state whose
/// surfaces are `before` and the state whose surfaces are `after`. A shape that
/// a corner's surroundings already have before the feature proves nothing.
pub(super) fn proven(
    corners: &[Corner],
    before: &[Carrier],
    after: &[Carrier],
    size: f64,
) -> Option<CornerBreak> {
    let mut shape = None;
    for corner in corners {
        let (held, left) = (corner.shapes(before, size), corner.shapes(after, size));
        let found = match (held, left) {
            ([false, false], [true, false]) => CornerBreak::Round,
            ([false, false], [false, true]) => CornerBreak::Chamfer,
            _ => return None,
        };
        if shape.get_or_insert_with(|| found.clone()) != &found {
            return None;
        }
    }
    shape
}

/// The operation of a break corner in the state before it.
pub(super) struct JoinedCorners {
    /// The operation with each corner joined to its edge.
    pub(super) operation: FeatureOperation,
    /// The joined edges between two plane faces, one for each corner.
    pub(super) corners: Vec<Corner>,
    /// The surfaces of the state.
    pub(super) before: Vec<Carrier>,
}

/// The operation of `joined` with the shape that the surfaces `after`, those of
/// the state after the feature, prove, or what the solids do not state.
/// `length` gives the length that a parameter holds.
pub(super) fn prove(
    joined: Option<&JoinedCorners>,
    after: Option<&[Carrier]>,
    length: impl Fn(&ParameterId) -> Option<f64>,
) -> Result<FeatureOperation, &'static str> {
    let joined = joined.ok_or(
        "its corners do not each join the one straight edge between two plane faces of the \
         stored input state",
    )?;
    let after = after.ok_or("the file stores no state after it that shows its shape")?;
    let mut operation = joined.operation.clone();
    let FeatureOperation::SheetMetal(sheet) = &mut operation else {
        return Err("its operation is not a sheet-metal operation");
    };
    let SheetMetalKind::BreakCorner { size, shape, .. } = &mut sheet.kind else {
        return Err("its operation is not a break corner");
    };
    let size = match size {
        Some(Dimension::Literal(size)) => Some(size.get()),
        Some(Dimension::Parameter(parameter)) => length(parameter),
        Some(Dimension::Negated(_)) | None => None,
    }
    .ok_or("its size has no value")?;
    *shape = proven(&joined.corners, &joined.before, after, size).ok_or(
        "the stored state after it shows neither a round of its size at every corner nor a \
         chamfer of its size at every corner",
    )?;
    Ok(operation)
}

#[cfg(test)]
mod tests;

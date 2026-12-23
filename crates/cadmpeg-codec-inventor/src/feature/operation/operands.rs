// SPDX-License-Identifier: Apache-2.0
//! Edge, face, and size operands of the dress-up, drilling, and face kinds.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerSeamForm};
use cadmpeg_ir::ids::{HistoricalEdgeId, HistoricalFaceId};
use cadmpeg_ir::scalar::{InteriorAngle, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::thread::HoleThreadFields;

/// An edge that an earlier feature of the timeline generates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GeneratedEdge {
    pub(crate) feature: FeatureId,
    pub(crate) local_id: NonBlankString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContourAttachment {
    pub(crate) native: String,
    pub(crate) selectors: Vec<u32>,
}

/// The seam form and relief that a separate Corner Seam states.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SeamRead {
    pub(crate) form: CornerSeamForm,
    pub(crate) relief: Option<CornerRelief>,
}

/// An edge of the body state that the feature takes in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InputEdge {
    pub(crate) id: HistoricalEdgeId,
    /// Source index of the stored selector that names the edge.
    pub(crate) selector: u32,
    pub(crate) sample: EdgeGeometry,
}

/// The edge operand of a feature. `native` is the record that stores it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EdgeRead {
    Native(String),
    Generated {
        edges: Vec<GeneratedEdge>,
        native: String,
    },
    Historical {
        edges: Vec<InputEdge>,
        native: String,
    },
}

impl EdgeRead {
    /// The stored edges of the input state, when the operand joins them.
    pub(crate) fn input_edges(&self) -> &[InputEdge] {
        match self {
            Self::Historical { edges, .. } => edges,
            Self::Native(_) | Self::Generated { .. } => &[],
        }
    }
}

/// A face of the body state that the feature takes in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InputFace {
    /// Stored surface of the face with its outward normal, in millimetres.
    pub(crate) sample: Option<cadmpeg_ir::geometry::InlineSurface>,
    pub(crate) id: HistoricalFaceId,
    /// Source index of the stored selector that names the face.
    pub(crate) selector: u32,
}

/// The face operand of a feature. `native` is the record that stores it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FaceRead {
    /// The record stores the operand and it selects no face.
    Empty,
    Native(String),
    /// Joined input faces, and the face items that did not join.
    Historical {
        faces: Vec<InputFace>,
        unresolved: Vec<String>,
        native: String,
    },
}

/// One edge set of a fillet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilletSet {
    pub(crate) edges: EdgeRead,
    pub(crate) radius: PositiveLength,
    /// The position, radius, and radius parameter record of each station of a
    /// variable radius.
    pub(crate) stations: Vec<(FinitePoint3, NonNegativeLength, String)>,
}

impl FilletSet {
    /// Whether each station is at an end of the one joined input edge.
    pub(crate) fn stations_on_edge_ends(&self) -> bool {
        const EPS_STATION_ENDPOINT_MM: f64 = 1.0e-5;
        let [edge] = self.edges.input_edges() else {
            return false;
        };
        self.stations.iter().all(|(point, _, _)| {
            [edge.sample.start, edge.sample.end]
                .iter()
                .any(|end| point.as_raw().distance(*end.as_raw()) <= EPS_STATION_ENDPOINT_MM)
        })
    }
}

/// The stored values of a chamfer whose support side does not read. The first
/// value lies on the support side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum UnreadChamfer {
    DistanceAngle {
        distance: PositiveLength,
        angle: InteriorAngle,
    },
    TwoDistances {
        first: PositiveLength,
        second: PositiveLength,
    },
}

/// The size of a chamfer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ChamferSize {
    Distance(PositiveLength),
    /// The two-distance form with one value in both slots.
    Equal(PositiveLength),
    /// Two distances, the first on the support face.
    TwoDistances {
        first: PositiveLength,
        second: PositiveLength,
        support: InputFace,
    },
    /// A distance on the support face and the angle from that face to the cut
    /// face.
    DistanceAngle {
        distance: PositiveLength,
        angle: InteriorAngle,
        support: InputFace,
    },
    /// The faces of the support collection, named by its record id, do not
    /// read.
    Unread {
        values: UnreadChamfer,
        support: String,
    },
}

/// The side of the profile plane that a flat sheet's thickness lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateSide {
    Forward,
    Reverse,
}

/// The lengths of a bend relief. The document style holds its form.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BendRelief {
    pub(crate) width: PositiveLength,
    pub(crate) depth: PositiveLength,
    pub(crate) minimum_remnant: NonNegativeLength,
    pub(crate) seam_gap: NonNegativeLength,
}

/// The relief of a bend, and the radius of its transition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BendControls {
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

/// A plate that stores no attachment selection, named by the bend that joins
/// it to the sheet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnattachedPlate {
    pub(crate) plate: FeatureId,
    /// The attachment control that the plate and the bend share.
    pub(crate) attachment: String,
}

/// The bend between an attached plate and the sheet it attaches to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bend {
    pub(crate) plate: FeatureId,
    pub(crate) attachment: EdgeRead,
    pub(crate) inside_radius: PositiveLength,
    pub(crate) relief: BendRelief,
    /// Radius of the transition. The document style holds its form.
    pub(crate) transition: NonNegativeLength,
}

/// The entry of a drilled hole and, for a drill, its tip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleHead {
    Simple,
    SimpleDrilled {
        tip: InteriorAngle,
    },
    Countersink {
        diameter: PositiveLength,
        angle: InteriorAngle,
    },
    Counterbore {
        diameter: PositiveLength,
        depth: PositiveLength,
    },
    CounterboreDrilled {
        diameter: PositiveLength,
        depth: PositiveLength,
        tip: InteriorAngle,
    },
}

/// Where a hole stops.
#[derive(Clone)]
pub(crate) enum HoleEnd {
    Blind(PositiveLength),
    ThroughNext,
    ThroughAll,
    ToPlane {
        plane: super::PlaneFrame,
        native: NonBlankString,
    },
    ToFace {
        native: String,
    },
}

/// A drilled hole: its centers share one drilling direction.
#[derive(Clone)]
pub(crate) struct Hole {
    pub(crate) head: HoleHead,
    pub(crate) diameter: PositiveLength,
    pub(crate) points: Vec<FinitePoint3>,
    pub(crate) direction: UnitVector3,
    pub(crate) end: HoleEnd,
    /// The thread note the hole owns, when it carries one.
    pub(crate) thread: Option<HoleThreadFields>,
}

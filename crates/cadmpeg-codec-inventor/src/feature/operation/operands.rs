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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SeamRead {
    pub(crate) form: CornerSeamForm,
    pub(crate) relief: Option<CornerRelief>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InputEdge {
    pub(crate) id: HistoricalEdgeId,
    pub(crate) selector: u32,
    pub(crate) sample: EdgeGeometry,
}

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
    pub(crate) fn input_edges(&self) -> &[InputEdge] {
        match self {
            Self::Historical { edges, .. } => edges,
            Self::Native(_) | Self::Generated { .. } => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InputFace {
    pub(crate) sample: Option<cadmpeg_ir::geometry::InlineSurface>,
    pub(crate) id: HistoricalFaceId,
    pub(crate) selector: u32,
}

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilletSet {
    pub(crate) edges: EdgeRead,
    pub(crate) radius: PositiveLength,
    pub(crate) stations: Vec<(FinitePoint3, NonNegativeLength, String)>,
}

impl FilletSet {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateSide {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BendRelief {
    pub(crate) width: PositiveLength,
    pub(crate) depth: PositiveLength,
    pub(crate) minimum_remnant: NonNegativeLength,
    pub(crate) seam_gap: NonNegativeLength,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BendControls {
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnattachedPlate {
    pub(crate) plate: FeatureId,
    pub(crate) attachment: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bend {
    pub(crate) plate: FeatureId,
    pub(crate) attachment: EdgeRead,
    pub(crate) inside_radius: PositiveLength,
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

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

#[derive(Clone)]
pub(crate) struct Hole {
    pub(crate) head: HoleHead,
    pub(crate) diameter: PositiveLength,
    pub(crate) points: Vec<FinitePoint3>,
    pub(crate) direction: UnitVector3,
    pub(crate) end: HoleEnd,
    pub(crate) thread: Option<HoleThreadFields>,
}

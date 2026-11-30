// SPDX-License-Identifier: Apache-2.0
//! Edge, face, and size operands of the dress-up, drilling, and face kinds.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::features::edge_treatments::{
    ChamferForm, ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec,
};
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FeatureSupportPlaneFrame, FinitePoint3};
use cadmpeg_ir::features::holes::{HoleConstruction, HoleKind, HolePlacement, HoleShape};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection, GeneratedEdgeRef};
use cadmpeg_ir::features::sheet_metal_forms::{
    SheetMetalRelief, SheetMetalReliefForm, SheetMetalThicknessSide, SheetMetalTransition,
    SheetMetalTransitionForm,
};
use cadmpeg_ir::features::{FeatureId, FeatureOperation};
use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalEdgeId, HistoricalFaceId};
use cadmpeg_ir::scalar::{InteriorAngle, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::feature::edge_selection::geometry::EdgeGeometry;

/// An edge that an earlier feature of the timeline generates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GeneratedEdge {
    pub(crate) feature: FeatureId,
    pub(crate) local_id: NonBlankString,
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
        state: FeatureInputTopologyId,
        edges: Vec<InputEdge>,
        native: String,
    },
}

impl EdgeRead {
    /// The v10 selection copied from this operand.
    pub(crate) fn arena(&self) -> Option<EdgeSelection> {
        match self {
            Self::Native(native) => Some(EdgeSelection::Native(native.clone())),
            Self::Generated { edges, native } => EdgeSelection::generated(
                edges
                    .iter()
                    .map(|edge| {
                        GeneratedEdgeRef::new(
                            edge.feature.clone(),
                            edge.local_id.as_str().to_owned(),
                        )
                        .ok()
                    })
                    .collect::<Option<_>>()?,
                native.clone(),
            )
            .ok(),
            Self::Historical {
                state,
                edges,
                native,
            } => EdgeSelection::historical(
                state.clone(),
                edges.iter().map(|edge| edge.id.clone()).collect(),
                native.clone(),
            )
            .ok(),
        }
    }

    /// The stored edges of the input state, when the operand joins them.
    pub(crate) fn input_edges(&self) -> &[InputEdge] {
        match self {
            Self::Historical { edges, .. } => edges,
            Self::Native(_) | Self::Generated { .. } => &[],
        }
    }
}

/// A face of the body state that the feature takes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InputFace {
    pub(crate) id: HistoricalFaceId,
    /// Source index of the stored selector that names the face.
    pub(crate) selector: u32,
}

/// The face operand of a feature. `native` is the record that stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FaceRead {
    /// The record stores the operand and it selects no face.
    Empty,
    Native(String),
    /// Joined input faces, and the face items that did not join.
    Historical {
        state: FeatureInputTopologyId,
        faces: Vec<InputFace>,
        unresolved: Vec<String>,
        native: String,
    },
}

impl FaceRead {
    /// The v10 selection copied from this operand.
    pub(crate) fn arena(&self) -> Option<FaceSelection> {
        match self {
            Self::Empty => Some(FaceSelection::Faces(Vec::new())),
            Self::Native(native) => Some(FaceSelection::Native(native.clone())),
            Self::Historical {
                state,
                faces,
                unresolved,
                native,
            } => {
                let faces = faces.iter().map(|face| face.id.clone()).collect();
                if unresolved.is_empty() {
                    FaceSelection::historical(state.clone(), faces, native.clone())
                } else {
                    FaceSelection::historical_partial(
                        state.clone(),
                        faces,
                        unresolved.clone(),
                        native.clone(),
                    )
                }
                .ok()
            }
        }
    }
}

/// One edge set of a fillet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilletSet {
    pub(crate) edges: EdgeRead,
    pub(crate) radius: PositiveLength,
}

impl FilletSet {
    pub(super) fn arena(&self) -> Option<FilletGroup> {
        Some(FilletGroup {
            edges: self.edges.arena()?,
            radius: RadiusSpec::Constant {
                radius: self.radius,
            },
            tangency_weight: None,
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
    /// The faces of the support collection, named by its record id, do not
    /// read.
    Unread {
        values: UnreadChamfer,
        support: String,
    },
}

impl ChamferSize {
    pub(crate) fn arena(&self) -> ChamferSpec {
        match self {
            Self::Distance(distance) => ChamferSpec::Distance {
                distance: *distance,
            },
            Self::Equal(distance) => ChamferSpec::TwoDistances {
                first: *distance,
                second: *distance,
            },
            Self::TwoDistances { first, second, .. } => ChamferSpec::TwoDistances {
                first: *first,
                second: *second,
            },
            Self::Unread { values, .. } => ChamferSpec::Unresolved {
                form: Some(match values {
                    UnreadChamfer::DistanceAngle { .. } => ChamferForm::DistanceAngle,
                    UnreadChamfer::TwoDistances { .. } => ChamferForm::TwoDistances,
                }),
            },
        }
    }
}

pub(super) fn chamfer_arena(
    edges: &EdgeRead,
    size: &ChamferSize,
    flip: bool,
) -> Option<FeatureOperation> {
    Some(FeatureOperation::Chamfer {
        groups: vec![ChamferGroup {
            edges: edges.arena()?,
            spec: size.arena(),
        }]
        .try_into()
        .ok()?,
        flip_direction: flip,
    })
}

/// The side of the profile plane that a flat sheet's thickness lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateSide {
    Forward,
    Reverse,
}

impl PlateSide {
    pub(crate) fn arena(self) -> SheetMetalThicknessSide {
        match self {
            Self::Forward => SheetMetalThicknessSide::Forward,
            Self::Reverse => SheetMetalThicknessSide::Reverse,
        }
    }
}

/// The lengths of a bend relief. The document style holds its form.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BendRelief {
    pub(crate) width: PositiveLength,
    pub(crate) depth: PositiveLength,
    pub(crate) minimum_remnant: NonNegativeLength,
    pub(crate) seam_gap: NonNegativeLength,
}

impl BendRelief {
    pub(crate) fn arena(&self) -> SheetMetalRelief {
        SheetMetalRelief {
            form: SheetMetalReliefForm::StyleDefault,
            width: self.width,
            depth: self.depth,
            minimum_remnant: self.minimum_remnant,
            seam_gap: self.seam_gap,
        }
    }
}

pub(crate) fn transition_arena(radius: NonNegativeLength) -> SheetMetalTransition {
    SheetMetalTransition {
        form: SheetMetalTransitionForm::StyleDefault,
        radius,
    }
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

impl Bend {
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::SheetMetalBend {
            plate: self.plate.clone(),
            attachment: self.attachment.arena()?,
            inside_radius: self.inside_radius,
            relief: self.relief.arena(),
            transition: transition_arena(self.transition),
        })
    }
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
        plane: FeatureSupportPlaneFrame,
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
}

impl Hole {
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let kind = match self.head {
            HoleHead::Simple => HoleKind::Simple,
            HoleHead::SimpleDrilled { tip } => HoleKind::SimpleDrilled {
                drill_point_angle: tip,
            },
            HoleHead::Countersink { diameter, angle } => HoleKind::Countersink { diameter, angle },
            HoleHead::Counterbore { diameter, depth } => HoleKind::Counterbore { diameter, depth },
            HoleHead::CounterboreDrilled {
                diameter,
                depth,
                tip,
            } => HoleKind::CounterboreDrilled {
                diameter,
                depth,
                drill_point_angle: tip,
            },
        };
        Some(FeatureOperation::Hole {
            profile: None,
            profile_filter: None,
            face: None,
            direction: None,
            placements: Some(
                self.points
                    .iter()
                    .map(|point| HolePlacement::Directed {
                        position: *point,
                        direction: FeatureDirection3::from(self.direction),
                    })
                    .collect(),
            ),
            shape: HoleShape::new(
                HoleConstruction::Form {
                    kind,
                    specification: None,
                },
                None,
                Some(self.diameter),
            )
            .ok()?,
            extent: Some(match &self.end {
                HoleEnd::Blind(length) => LinearTermination::Blind {
                    length: (*length).into(),
                },
                HoleEnd::ThroughNext => LinearTermination::ThroughNext {},
                HoleEnd::ThroughAll => LinearTermination::ThroughAll {},
                HoleEnd::ToPlane { plane, native } => LinearTermination::ToPlane {
                    plane: *plane,
                    native: native.clone(),
                    source: None,
                },
                HoleEnd::ToFace { native } => LinearTermination::ToFace {
                    face: FaceSelection::Native(native.clone()),
                    offset: None,
                },
            }),
            bottom: None,
            taper_angle: None,
            allow_multi_profile_faces: None,
        })
    }
}

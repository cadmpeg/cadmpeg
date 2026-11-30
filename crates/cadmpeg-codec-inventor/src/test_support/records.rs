// SPDX-License-Identifier: Apache-2.0
//! Operation records of synthetic features.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::features::direct_edit::FaceMotion;
use cadmpeg_ir::features::edge_treatments::{ChamferForm, ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::features::sheet_metal_forms::SheetMetalThicknessSide;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::UnitVector3;

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::maps::ProfileRead;
use crate::feature::operation::operands::{
    Bend, BendRelief, ChamferSize, EdgeRead, FaceRead, FilletSet, GeneratedEdge, InputEdge,
    InputFace, PlateSide, UnreadChamfer,
};
use crate::feature::operation::{Operation, Operations};

/// The source index at the end of a joined input id, which is
/// `<segment token>-<source index>`.
fn selector(id: &str) -> u32 {
    id.rsplit('-')
        .next()
        .and_then(|index| index.parse().ok())
        .unwrap_or_default()
}

fn point(x: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("point")
}

pub(crate) fn sample() -> EdgeGeometry {
    EdgeGeometry {
        start: point(0.0),
        end: point(2.0),
        interior: point(1.0),
        tangent: UnitVector3::X_AXIS,
    }
}

pub(crate) fn edges(selection: &EdgeSelection) -> EdgeRead {
    match selection {
        EdgeSelection::Native(native) => EdgeRead::Native(native.clone()),
        EdgeSelection::Generated { edges, native } => EdgeRead::Generated {
            edges: edges
                .iter()
                .map(|edge| GeneratedEdge {
                    feature: edge.feature.clone(),
                    local_id: NonBlankString::new(edge.local_id.as_str()).expect("name"),
                })
                .collect(),
            native: native.to_string(),
        },
        EdgeSelection::Historical {
            state,
            edges,
            native,
        } => EdgeRead::Historical {
            state: state.clone(),
            edges: edges
                .iter()
                .map(|id| InputEdge {
                    id: id.clone(),
                    selector: selector(id.as_str()),
                    sample: sample(),
                })
                .collect(),
            native: native.to_string(),
        },
        other => panic!("edge operand of no record: {other:?}"),
    }
}

pub(crate) fn faces(selection: &FaceSelection) -> FaceRead {
    let input = |id: &cadmpeg_ir::ids::HistoricalFaceId| InputFace {
        id: id.clone(),
        selector: selector(id.as_str()),
    };
    match selection {
        FaceSelection::Native(native) => FaceRead::Native(native.clone()),
        FaceSelection::Faces(faces) if faces.is_empty() => FaceRead::Empty,
        FaceSelection::Historical {
            state,
            faces,
            native,
        } => FaceRead::Historical {
            state: state.clone(),
            faces: faces.iter().map(input).collect(),
            unresolved: Vec::new(),
            native: native.to_string(),
        },
        FaceSelection::HistoricalPartial {
            state,
            faces,
            unresolved,
            native,
        } => FaceRead::Historical {
            state: state.clone(),
            faces: faces.iter().map(input).collect(),
            unresolved: unresolved.iter().map(ToString::to_string).collect(),
            native: native.to_string(),
        },
        other => panic!("face operand of no record: {other:?}"),
    }
}

fn size(spec: &ChamferSpec) -> ChamferSize {
    match spec {
        ChamferSpec::Distance { distance } => ChamferSize::Distance(*distance),
        ChamferSpec::TwoDistances { first, second } if first == second => {
            ChamferSize::Equal(*first)
        }
        ChamferSpec::TwoDistances { first, second } => ChamferSize::TwoDistances {
            first: *first,
            second: *second,
            support: InputFace {
                id: cadmpeg_ir::ids::HistoricalFaceId::mint("inventor:input-face#test-0")
                    .expect("face id"),
                selector: 0,
            },
        },
        ChamferSpec::Unresolved {
            form: Some(ChamferForm::DistanceAngle),
        } => ChamferSize::Unread(UnreadChamfer::DistanceAngle),
        ChamferSpec::Unresolved {
            form: Some(ChamferForm::TwoDistances),
        } => ChamferSize::Unread(UnreadChamfer::TwoDistances),
        other => panic!("chamfer size of no record: {other:?}"),
    }
}

fn profile(profile: &PlanarProfileRef) -> ProfileRead {
    match profile {
        PlanarProfileRef::Sketch(sketch) => ProfileRead::Native(sketch.to_string()),
        PlanarProfileRef::Native(native) => ProfileRead::Native(native.clone()),
        other => panic!("profile of no record: {other:?}"),
    }
}

fn side(side: SheetMetalThicknessSide) -> PlateSide {
    match side {
        SheetMetalThicknessSide::Forward => PlateSide::Forward,
        SheetMetalThicknessSide::Reverse => PlateSide::Reverse,
        SheetMetalThicknessSide::Symmetric => panic!("side of no record"),
    }
}

/// The record of an edge, face, or sheet-metal feature. `None` for a kind
/// whose record the tests build themselves.
fn record(operation: &FeatureOperation) -> Option<Operation> {
    Some(match operation {
        FeatureOperation::Fillet { groups } => Operation::Fillet {
            sets: groups
                .iter()
                .map(|group| FilletSet {
                    edges: edges(&group.edges),
                    radius: match &group.radius {
                        RadiusSpec::Constant { radius } => *radius,
                        other => panic!("radius of no record: {other:?}"),
                    },
                })
                .collect(),
        },
        FeatureOperation::Chamfer {
            groups,
            flip_direction,
        } => {
            let [group] = groups.as_slice() else {
                panic!("a chamfer record holds one size")
            };
            Operation::Chamfer {
                edges: edges(&group.edges),
                size: size(&group.spec),
                flip: *flip_direction,
            }
        }
        FeatureOperation::Shell {
            removed_faces,
            thickness,
            ..
        } => Operation::Shell {
            removed: faces(removed_faces),
            thickness: (*thickness)?,
        },
        FeatureOperation::Thicken {
            faces: selection,
            thickness,
            ..
        } => Operation::Thicken {
            faces: faces(selection),
            thickness: (*thickness)?,
        },
        FeatureOperation::MoveFace {
            faces: selection,
            motion: FaceMotion::Offset { distance },
        } => Operation::OffsetFaces {
            faces: faces(selection),
            distance: *distance,
        },
        FeatureOperation::MoveFace {
            faces: selection,
            motion:
                FaceMotion::Translate {
                    direction,
                    distance,
                },
        } => Operation::MoveFaces {
            faces: faces(selection),
            direction: UnitVector3::normalized(direction.get()).expect("direction"),
            distance: *distance,
        },
        FeatureOperation::CosmeticThread {
            face,
            diameter,
            standard,
            designation,
            pitch,
            ..
        } => Operation::Thread {
            face: faces(face),
            diameter: *diameter,
            pitch: *pitch,
            standard: standard.clone(),
            designation: designation.clone(),
        },
        FeatureOperation::SheetMetalBaseFlange {
            profile: section,
            thickness: Some(thickness),
            side: Some(way),
        } => Operation::Wall {
            profile: profile(section),
            thickness: *thickness,
            side: side(*way),
        },
        FeatureOperation::SheetMetalAttachedPlate {
            profile: section,
            thickness,
            side: way,
            attachment,
        } => Operation::AttachedPlate {
            profile: profile(section),
            thickness: *thickness,
            side: side(*way),
            attachment: edges(attachment),
        },
        FeatureOperation::SheetMetalBend {
            plate,
            attachment,
            inside_radius,
            relief,
            transition,
        } => Operation::Bend(Box::new(Bend {
            plate: plate.clone(),
            attachment: edges(attachment),
            inside_radius: *inside_radius,
            relief: BendRelief {
                width: relief.width,
                depth: relief.depth,
                minimum_remnant: relief.minimum_remnant,
                seam_gap: relief.seam_gap,
            },
            transition: transition.radius,
        })),
        FeatureOperation::SheetMetalCorner { bend, .. } => Operation::Corner { bend: bend.clone() },
        FeatureOperation::SheetMetalRefold { .. } => Operation::Refold,
        FeatureOperation::SheetMetalUnfold { construction } => {
            let native = |selection: &Option<FaceSelection>| match selection {
                Some(FaceSelection::Native(native)) => Some(native.clone()),
                _ => None,
            };
            Operation::Unfold {
                stationary: native(&construction.stationary)?,
                bends: native(&construction.bends)?,
            }
        }
        _ => return None,
    })
}

/// The records of the features, keyed by the record id of each feature.
pub(crate) fn records(features: &[Feature]) -> Operations {
    features
        .iter()
        .filter_map(|feature| {
            let FeatureDefinition::Operation(operation) = feature.evaluation.definition() else {
                return None;
            };
            let key = feature
                .native_ref
                .clone()
                .unwrap_or_else(|| feature.id.to_string());
            Some((key, record(operation)?))
        })
        .collect()
}

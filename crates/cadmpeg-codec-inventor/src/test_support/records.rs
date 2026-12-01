// SPDX-License-Identifier: Apache-2.0
//! Operation records of synthetic features.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::features::direct_edit::FaceMotion;
use cadmpeg_ir::features::edge_treatments::{ChamferForm, ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::patterns::{PatternSeed, PatternTransform};
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::features::selections::{BodySelection, EdgeSelection, FaceSelection};
use cadmpeg_ir::features::sheet_metal_forms::SheetMetalThicknessSide;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::maps::{BodyDecision, BodyForm, BodyOperand, ProfileRead};
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::operands::{
    Bend, BendRelief, ChamferSize, EdgeRead, FaceRead, FilletSet, GeneratedEdge, InputEdge,
    InputFace, PlateSide, UnreadChamfer,
};
use crate::feature::operation::{Operation, Operations, PatternLaw, Seed, SplitTool, TrimSide};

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
        } => ChamferSize::Unread {
            values: UnreadChamfer::DistanceAngle {
                distance: PositiveLength::new(1.0).expect("length"),
                angle: cadmpeg_ir::scalar::InteriorAngle::new(0.5).expect("angle"),
            },
            support: "inventor:pmdc:property#test-support".to_owned(),
        },
        ChamferSpec::Unresolved {
            form: Some(ChamferForm::TwoDistances),
        } => ChamferSize::Unread {
            values: UnreadChamfer::TwoDistances {
                first: PositiveLength::new(1.0).expect("length"),
                second: PositiveLength::new(2.0).expect("length"),
            },
            support: "inventor:pmdc:property#test-support".to_owned(),
        },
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
        FeatureOperation::TrimBodies { operands, .. } => Operation::Trim {
            targets: body_operand(operands.targets()),
            tools: body_operand(operands.tools()),
            keep: TrimSide::Unread,
        },
        FeatureOperation::TrimBodiesAtPlane { targets, plane, .. } => Operation::TrimAtPlane {
            targets: body_operand(targets),
            plane: plane.clone(),
            keep: TrimSide::Unread,
        },
        FeatureOperation::SplitBody { targets, .. } => Operation::SplitBody {
            targets: body_operand(targets),
            tool: SplitTool::Surface {
                native: "tool".to_owned(),
            },
            extend: None,
        },
        FeatureOperation::MirrorShape { source, .. } => Operation::MirrorBodies {
            source: body_operand(source),
            origin: point(0.0),
            normal: UnitVector3::X_AXIS,
            plane: None,
        },
        FeatureOperation::Pattern { seeds, pattern } => Operation::Pattern {
            seeds: seeds
                .iter()
                .filter_map(|seed| match seed {
                    PatternSeed::Feature(feature) => Some(Seed::Feature(feature.clone())),
                    PatternSeed::Bodies(bodies) => Some(Seed::Bodies(body_operand(bodies))),
                    _ => None,
                })
                .collect(),
            law: match pattern.definition() {
                PatternTransform::Linear { .. } => PatternLaw::Linear {
                    direction: None,
                    spacing: PositiveLength::new(1.0).expect("spacing"),
                    count: 2,
                    symmetric: false,
                    second: None,
                    omitted: Vec::new(),
                },
                _ => PatternLaw::Mirror {
                    origin: point(0.0),
                    normal: FeatureDirection3::from(UnitVector3::X_AXIS),
                },
            },
        },
        FeatureOperation::SheetMetalContourFlange { .. } => Operation::Contour {
            profile: ProfileRead::Native("profile".to_owned()),
            direction: UnitVector3::Z_AXIS,
            distance: PositiveLength::new(1.0).expect("distance"),
            thickness: PositiveLength::new(1.0).expect("thickness"),
            inside_radius: NonNegativeLength::new(1.0).expect("radius"),
            neutral: None,
        },
        _ => return None,
    })
}

pub(crate) fn body_operand(selection: &BodySelection) -> BodyOperand {
    match selection {
        BodySelection::Native(native) => BodyOperand::one(native.clone()),
        BodySelection::NativeSet(names) => {
            BodyOperand::set(names.iter().map(ToString::to_string).collect())
        }
        BodySelection::Resolved { bodies, native } => BodyOperand {
            form: BodyForm::One(native.clone()),
            decision: BodyDecision::Named {
                native: native.clone(),
                bodies: bodies.iter().cloned().collect(),
            },
        },
        BodySelection::Local { native, bodies } => BodyOperand::local(
            native.to_string(),
            bodies.iter().map(ToString::to_string).collect(),
        ),
        other => panic!("body operand of no record: {other:?}"),
    }
}

/// The history nodes of the features.
pub(crate) fn nodes(features: &[Feature]) -> Vec<Node> {
    let held = |feature: &Feature, key: &str, value: &str| {
        feature
            .source_properties
            .iter()
            .any(|(name, text)| name.as_str() == key && text == value)
    };
    features
        .iter()
        .map(|feature| {
            let kind = match feature.evaluation.definition().operation() {
                FeatureOperation::Native { kind, .. } => match kind.as_str() {
                    crate::design::scope::FLAT_PATTERN_KIND => NodeKind::FlatPattern,
                    crate::feature::work_plane::NATIVE_KIND => NodeKind::WorkPlane(None),
                    kind => NodeKind::Feature(kind.to_owned()),
                },
                FeatureOperation::Sketch { .. } => NodeKind::Sketch,
                FeatureOperation::DatumPlane { frame } => {
                    let unit = |direction| UnitVector3::normalized_nonzero(direction);
                    NodeKind::WorkPlane(Some(PlaneValue {
                        origin: frame.origin(),
                        normal: unit(frame.normal().into()).expect("normal"),
                        x_axis: unit(frame.u_axis().into()).expect("axis"),
                    }))
                }
                _ => NodeKind::Feature("InventorFeature".to_owned()),
            };
            Node {
                id: feature.id.clone(),
                record: feature
                    .native_ref
                    .clone()
                    .unwrap_or_else(|| feature.id.to_string()),
                ordinal: feature.ordinal,
                name: feature.name.clone(),
                placed: feature.suppressed.is_some(),
                suppressed: feature.suppressed.map(|suppressed| {
                    held(feature, "suppressed", "true")
                        || (suppressed && !held(feature, "end_of_part", "below"))
                }),
                below_end: held(feature, "end_of_part", "below"),
                flat_pattern: kind == NodeKind::FlatPattern
                    || feature.source_tag.as_deref() == Some("flat_pattern")
                    || held(feature, "history", "flat_pattern"),
                kind,
            }
        })
        .collect()
}

/// The nodes of the features, with `operations` as their records.
pub(crate) fn read_with(features: &[Feature], operations: &Operations) -> Nodes<'static> {
    Nodes {
        nodes: Box::leak(nodes(features).into_boxed_slice()),
        operations: Box::leak(Box::new(operations.clone())),
    }
}

/// The nodes of the features and the records built from their operations.
pub(crate) fn read(features: &[Feature]) -> Nodes<'static> {
    read_with(features, &records(features))
}

/// The parameter reads the arena parameters copy.
pub(crate) fn read_parameters(
    parameters: &[cadmpeg_ir::features::parameters::DesignParameter],
) -> Vec<crate::design::ReadParameter> {
    use crate::design::PmDcUnitDimension as Dimension;
    use cadmpeg_ir::features::parameters::ParameterValue;
    parameters
        .iter()
        .map(|parameter| {
            let (dimension, number) = match parameter.value.as_ref().expect("value") {
                ParameterValue::Length(value) => (Dimension::Length, value.get()),
                ParameterValue::Angle(value) => (Dimension::Angle, value.get()),
                ParameterValue::Real(value) => (Dimension::Dimensionless, value.get()),
                other => panic!("parameter of no record: {other:?}"),
            };
            crate::design::ReadParameter {
                id: parameter.id.clone(),
                owner: parameter.owner.clone(),
                source_ordinal: parameter.ordinal,
                closure_ordinal: parameter.ordinal,
                name: parameter.name.clone(),
                expression: parameter.expression.clone(),
                dependencies: parameter.dependencies.iter().cloned().collect(),
                dimension,
                number: cadmpeg_ir::scalar::FiniteReal::new(number),
                symbol: None,
                native_ref: parameter.native_ref.clone().expect("native ref"),
            }
        })
        .collect()
}

/// The value that the read of `parameter` states.
pub(crate) fn value(
    parameter: &cadmpeg_ir::features::parameters::DesignParameter,
) -> Option<crate::design::ParameterValue> {
    parameter.value.as_ref()?;
    read_parameters(std::slice::from_ref(parameter))
        .first()?
        .value()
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

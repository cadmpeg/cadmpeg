// SPDX-License-Identifier: Apache-2.0
//! NIST CTC-01 dimension and hole-note expectations from the CTC definitions
//! workbook.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiDefinition, PmiDimensionKind as DimensionKind, PmiTarget,
};
use serde_json::Value;

use crate::InventorCodec;

const VALUE_TOLERANCE: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Expected {
    PlusMinus(f64, f64),
    Limits(f64, f64),
}

/// Whether the stated deviations are the expected ones; expected limits are
/// deviations about `nominal`.
fn tolerance_matches(
    actual: Option<&DimensionTolerance>,
    nominal: f64,
    expected: Expected,
) -> bool {
    let close = |left: f64, right: f64| (left - right).abs() < VALUE_TOLERANCE;
    let (low, high) = match expected {
        Expected::PlusMinus(low, high) => (low, high),
        Expected::Limits(low, high) => (low - nominal, high - nominal),
    };
    matches!(actual, Some(DimensionTolerance::Deviations(Deviations { lower, upper }))
        if close(lower.get(), low) && close(upper.get(), high))
}

/// The radius of the cylinder of a target face, or of the circle of a target
/// edge.
fn target_radius(topology: &Value, target: &PmiTarget) -> Option<f64> {
    let find = |arena: &str, id: &str| {
        topology[arena]
            .as_array()?
            .iter()
            .find(|entry| entry["id"] == id)
            .cloned()
    };
    let geometry = match target {
        PmiTarget::Face { face } => {
            let face = find("faces", face.as_str())?;
            find("surfaces", face["surface"].as_str()?)?["geometry"].clone()
        }
        PmiTarget::Edge { edge } => {
            let edge = find("edges", edge.as_str())?;
            find("curves", edge["carrier"]["curve"].as_str()?)?["geometry"].clone()
        }
        _ => return None,
    };
    geometry["value"]["radius"].as_f64()
}

/// Workbook dimensions, their tolerances and targets, frames and datums, and
/// the same annotations at geometry depth, from one full decode.
#[test]
fn nist_ctc_01_transfers_its_annotations() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/inventor/INV_nist_ctc_01_asme1_2021.ipt");
    let bytes = std::fs::read(path).expect("read Inventor specimen");
    let result = InventorCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode Inventor specimen");
    native_sketch_relation_operands(&result);
    transfers_dimension_tolerances_and_targets(&result);
    transfers_feature_control_frames_and_datums(&result);
    states_its_annotations_at_geometry_depth(&bytes, &result);
}

fn native_sketch_relation_operands(result: &DecodeResult) {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::ops::sketch::{AngleOperands, Operand, SketchRelation};
    use cadmpeg_ir::design::options::NativeOption;
    let ir = result.ir();
    let namespace = ir
        .native
        .namespace_any("inventor")
        .expect("native namespace");
    let constraints: Vec<crate::sketch::PmDcSketchConstraint> = namespace
        .arena_as("pm_dc_sketch_constraints")
        .expect("native constraints");
    let entities: Vec<crate::sketch::PmDcSketchEntity> = namespace
        .arena_as("pm_dc_sketch_entities")
        .expect("native entities");
    let mut checked = false;
    for target in &ir.design.sketch_constraints {
        // An angle between two lines is a typed relation whose operands are
        // the records `first` and `second`; any other two-operand relation
        // stays native and names its operands in its options.
        let (operands, typed) = match &target.relation {
            SketchRelation::Native { operands, .. } if operands.len() == 2 => {
                (operands.clone(), false)
            }
            SketchRelation::Angle {
                between: AngleOperands::Between(operands),
                ..
            } => (operands.to_vec(), true),
            _ => continue,
        };
        let Some(source) = constraints.iter().find(|source| {
            target
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(source.id().as_str())
        }) else {
            continue;
        };
        let source_json = json::to_value(source).expect("native constraint");
        let expected = (0..2)
            .map(|position| {
                let key = |name| {
                    CodecName::new(
                        &cadmpeg_ir::codec_id!("inventor"),
                        &format!("operand.{position}.{name}"),
                    )
                    .expect("option key")
                };
                let field = if typed {
                    ["first", "second"][position]
                } else {
                    let NativeOption::Text(Dimension::Literal(field)) =
                        target.native_options.get(&key("field"))?
                    else {
                        return None;
                    };
                    field.as_str()
                };
                let index = source_json["kind"][field]["index"].as_u64()?;
                if !typed {
                    let NativeOption::Integer(Dimension::Literal(stated)) =
                        target.native_options.get(&key("index"))?
                    else {
                        return None;
                    };
                    if u64::try_from(*stated).ok()? != index {
                        return None;
                    }
                }
                let index = u32::try_from(index).ok()?;
                let raw = entities.iter().find(|entity| {
                    entity.identity.segment_token == source.identity.segment_token
                        && entity.identity.record_ordinal.checked_add(1) == Some(index)
                })?;
                let mut matches = ir.design.sketch_entities.iter().filter(|entity| {
                    entity.sketch == target.sketch
                        && entity
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str)
                            == Some(raw.id().as_str())
                });
                match (matches.next(), matches.next()) {
                    (Some(entity), None) => Some(Operand::Entity(entity.id.clone())),
                    _ => None,
                }
            })
            .collect::<Option<Vec<_>>>();
        if let Some(expected) = expected {
            assert_eq!(operands, expected);
            checked = true;
        }
    }
    assert!(checked, "a two-operand relation with matching operands");
}

fn transfers_dimension_tolerances_and_targets(result: &DecodeResult) {
    let topology = json::to_value(&result.ir().geometry).expect("serialize geometry");
    let half_degree = 0.5_f64.to_radians();
    let expected = [
        (
            DimensionKind::Diameter,
            25.0,
            Expected::PlusMinus(-0.15, 0.15),
            1,
        ),
        (
            DimensionKind::Diameter,
            35.0,
            Expected::Limits(34.8, 35.2),
            2,
        ),
        (
            DimensionKind::Diameter,
            20.0,
            Expected::PlusMinus(-0.05, 0.10),
            1,
        ),
        (
            DimensionKind::Diameter,
            20.0,
            Expected::PlusMinus(-0.10, 0.05),
            1,
        ),
        (
            DimensionKind::Diameter,
            35.0,
            Expected::PlusMinus(-0.2, 0.0),
            1,
        ),
        (
            DimensionKind::Diameter,
            35.0,
            Expected::PlusMinus(0.0, 0.2),
            1,
        ),
        (
            DimensionKind::Angular,
            60.0_f64.to_radians(),
            Expected::PlusMinus(-half_degree, half_degree),
            1,
        ),
    ];
    let dimensions: Vec<_> = result
        .ir()
        .model
        .pmi
        .iter()
        .filter_map(|pmi| match &pmi.definition {
            PmiDefinition::Dimension(dimension) => Some((pmi, dimension)),
            _ => None,
        })
        .collect();
    for (kind, nominal, tolerance, count) in expected {
        let matching: Vec<_> = dimensions
            .iter()
            .filter(|(_, dimension)| {
                dimension.dimension == kind
                    && dimension
                        .literal_nominal()
                        .is_some_and(|value| (value.value.get() - nominal).abs() < 1.0e-9)
                    && tolerance_matches(dimension.tolerance.as_ref(), nominal, tolerance)
            })
            .collect();
        assert_eq!(matching.len(), count, "{kind:?} {nominal} {tolerance:?}");
        for (pmi, _) in matching {
            if kind == DimensionKind::Diameter {
                let [target] = pmi.targets.as_slice() else {
                    panic!("{} has {} targets", pmi.id.as_str(), pmi.targets.len());
                };
                let radius = target_radius(&topology, &target.entity).expect("target radius");
                assert!(
                    (2.0 * radius - nominal).abs() < 1.0e-9,
                    "{}",
                    pmi.id.as_str()
                );
            } else {
                assert_eq!(pmi.targets.len(), 2, "{}", pmi.id.as_str());
            }
        }
    }
    let diameter_targets: std::collections::BTreeSet<_> = dimensions
        .iter()
        .filter(|(_, dimension)| dimension.dimension == DimensionKind::Diameter)
        .flat_map(|(pmi, _)| pmi.targets.iter().map(|target| format!("{target:?}")))
        .collect();
    assert_eq!(diameter_targets.len(), 7);
    // Workbook row 10: the two position frames attach to two location
    // dimensions between plane pairs; the STEP twin gives each two faces and
    // no tolerance.
    let locations: Vec<_> = dimensions
        .iter()
        .filter(|(_, dimension)| dimension.dimension == DimensionKind::Location)
        .collect();
    assert_eq!(locations.len(), 2);
    for (pmi, dimension) in locations {
        assert!(
            dimension.tolerance.as_ref().is_none(),
            "{}",
            pmi.id.as_str()
        );
        assert_eq!(pmi.targets.len(), 2, "{}", pmi.id.as_str());
    }
}

fn transfers_feature_control_frames_and_datums(result: &DecodeResult) {
    let pmi = &result.ir().model.pmi;
    let mut datums: Vec<_> = pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Datum {
                identification: Some(identification),
            } => {
                assert_eq!(annotation.targets.len(), 1, "{}", annotation.id.as_str());
                Some(identification.as_str())
            }
            _ => None,
        })
        .collect();
    let labels: std::collections::HashMap<_, _> = pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Datum {
                identification: Some(identification),
            } => Some((annotation.id.clone(), identification.as_str())),
            _ => None,
        })
        .collect();
    datums.sort_unstable();
    assert_eq!(datums, ["A", "B", "C"]);
    // The workbook frames name their datums in the order A, B, C.
    for annotation in pmi {
        if let PmiDefinition::DatumSystem { references } = &annotation.definition {
            let order: Vec<_> = references
                .as_slice()
                .iter()
                .map(|reference| labels.get(&reference.datum).copied())
                .collect();
            let expected: Vec<_> = ["A", "B", "C"]
                .into_iter()
                .take(order.len())
                .map(Some)
                .collect();
            assert_eq!(order, expected, "{}", annotation.id.as_str());
        }
    }
    // Workbook rows 3 through 12: seven size dimensions, one angular and two
    // location dimensions, six frames, three datums, and five datum systems.
    assert_eq!(pmi.len(), 24);
    let datum_count = |system: &cadmpeg_ir::ids::PmiId| {
        pmi.iter()
            .find(|annotation| annotation.id == *system)
            .and_then(|annotation| match &annotation.definition {
                PmiDefinition::DatumSystem { references } => Some(references.as_slice().len()),
                _ => None,
            })
    };
    let expected = [
        (GeometricToleranceKind::Flatness, 0.2, 0, 1),
        (GeometricToleranceKind::Perpendicularity, 1.5, 1, 1),
        (GeometricToleranceKind::SurfaceProfile, 0.5, 1, 1),
        (GeometricToleranceKind::SurfaceProfile, 1.25, 3, 1),
        (GeometricToleranceKind::Position, 0.75, 3, 2),
    ];
    let frames: Vec<_> = pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance {
                tolerance,
                magnitude,
                datum_system,
                ..
            } => Some((
                annotation,
                tolerance,
                magnitude.as_ref()?.get().value.get(),
                datum_system,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(frames.len(), 6);
    for (kind, magnitude, datums, count) in expected {
        let matching: Vec<_> = frames
            .iter()
            .filter(|(_, tolerance, value, system)| {
                **tolerance == kind
                    && (value - magnitude).abs() < VALUE_TOLERANCE
                    && system.as_ref().map_or(0, |id| datum_count(id).unwrap_or(0)) == datums
            })
            .collect();
        assert_eq!(matching.len(), count, "{kind:?} {magnitude}");
        assert!(matching
            .iter()
            .all(|(annotation, ..)| !annotation.targets.is_empty()));
    }
}

/// The annotations are model records: a geometry-depth decode states the same
/// PMI as the full decode.
fn states_its_annotations_at_geometry_depth(bytes: &[u8], full: &DecodeResult) {
    let geometry = cadmpeg_test_support::depth::assert_geometry_agrees_with_decoded(
        &InventorCodec,
        bytes,
        full,
    );
    assert_eq!(
        geometry.report().depth(),
        cadmpeg_core::decode::DecodeDepth::Geometry
    );
    assert_eq!(geometry.ir().model.pmi.len(), 24);
}

// SPDX-License-Identifier: Apache-2.0
//! NIST FTC specimen PMI against the definition workbook and STEP source.

use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimensionKind as DimensionKind,
    PmiTarget,
};
use cadmpeg_ir::CadIr;

use crate::test_support::nist::{ftc_06, ftc_08};

mod ftc06;
mod ftc08;

const MM_PER_INCH: f64 = 25.4;
const VALUE_TOLERANCE: f64 = 1.0e-8;
const CYLINDER_AXIS_DIRECTION_TOLERANCE: f64 = 1.0e-8;
const CYLINDER_AXIS_ORIGIN_TOLERANCE_MM: f64 = 1.0e-6;

/// Each presentation's text and the sorted names of the annotations it depicts.
fn depicted_names(ir: &CadIr) -> Vec<(Option<String>, Vec<String>)> {
    ir.model
        .pmi
        .iter()
        .filter_map(|annotation| {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                return None;
            };
            let text = &presentation.text;
            let semantics = &presentation.semantics;
            let mut names = semantics
                .iter()
                .map(|id| {
                    ir.model
                        .pmi
                        .iter()
                        .find(|semantic| &semantic.id == id)
                        .and_then(|semantic| semantic.name.clone())
                        .expect("depicted annotation name")
                })
                .collect::<Vec<_>>();
            names.sort();
            Some((text.clone(), names))
        })
        .collect()
}

/// The annotation of `ir` whose name is `name`.
#[track_caller]
fn annotation_named<'a>(ir: &'a CadIr, name: &str) -> &'a PmiAnnotation {
    ir.model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing {name} PMI"))
}

/// The position tolerance `name`, asserted to have `magnitude` inches, the
/// datum references `datums` and `modifiers`.
fn named_tolerance<'a>(
    ir: &'a CadIr,
    name: &str,
    magnitude: f64,
    datums: &[&str],
    modifiers: &[ToleranceModifier],
) -> &'a PmiAnnotation {
    let annotation = annotation_named(ir, name);
    let PmiDefinition::GeometricTolerance {
        tolerance,
        magnitude: Some(actual_magnitude),
        datum_system,
        modifiers: actual_modifiers,
        ..
    } = &annotation.definition
    else {
        panic!("{name} geometric tolerance")
    };
    assert_eq!(tolerance, &GeometricToleranceKind::Position);
    assert!(
        (actual_magnitude.get().value.get() - magnitude * MM_PER_INCH).abs() < VALUE_TOLERANCE,
        "{name} magnitude"
    );
    assert_eq!(
        datum_system
            .as_ref()
            .map(|system| datum_names(ir, system))
            .unwrap_or_default(),
        datums,
        "{name} datum references"
    );
    assert_eq!(actual_modifiers, modifiers, "{name} modifiers");
    annotation
}

fn assert_dimension(ir: &CadIr, kind: &DimensionKind, nominal: f64, deviation: f64) {
    assert!(
        ir.model.pmi.iter().any(|annotation| {
            let PmiDefinition::Dimension(dimension) = &annotation.definition else {
                return false;
            };
            let Some(nominal_value) = dimension.literal_nominal() else {
                return false;
            };
            let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
                dimension.tolerance.as_ref()
            else {
                return false;
            };
            (&dimension.dimension) == kind
                && (nominal_value.value.get() - nominal * MM_PER_INCH).abs() < VALUE_TOLERANCE
                && (lower.get() + deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE
                && (upper.get() - deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE
                && annotation
                    .targets
                    .iter()
                    .any(|target| matches!(&target.entity, PmiTarget::Face { .. }))
        }),
        "missing {kind:?} {nominal} ± {deviation} inches with a face target"
    );
}

fn assert_named_dimension_targets(
    ir: &CadIr,
    name: &str,
    kind: &DimensionKind,
    nominal: f64,
    deviation: f64,
    target_count: usize,
) {
    let annotation = annotation_named(ir, name);
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("{name} dimension")
    };
    assert_eq!((&dimension.dimension), kind);
    let nominal_value = dimension.literal_nominal().expect("dimension nominal");
    assert!((nominal_value.value.get() - nominal * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("{name} plus-minus tolerance")
    };
    assert!((lower.get() + deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    assert!((upper.get() - deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    let faces = annotation
        .targets
        .iter()
        .filter_map(|target| match &target.entity {
            PmiTarget::Face { face } => Some(face),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(annotation.targets.len(), target_count);
    assert_eq!(faces.len(), target_count);
}

fn datum_names(ir: &CadIr, system: &cadmpeg_ir::ids::PmiId) -> Vec<String> {
    let annotation = ir
        .model
        .pmi
        .iter()
        .find(|pmi| &pmi.id == system)
        .expect("datum system");
    let PmiDefinition::DatumSystem { references } = &annotation.definition else {
        panic!("datum system")
    };
    references
        .as_slice()
        .iter()
        .map(|reference| {
            let datum = ir
                .model
                .pmi
                .iter()
                .find(|pmi| pmi.id == reference.datum)
                .expect("referenced datum");
            let PmiDefinition::Datum {
                identification: Some(identification),
            } = &datum.definition
            else {
                panic!("datum")
            };
            identification.as_str().to_owned()
        })
        .collect()
}

fn assert_counterbore_targets(ir: &CadIr) {
    let annotation = ir
        .model
        .pmi
        .iter()
        .find(|annotation| {
            let PmiDefinition::Dimension(dimension) = &annotation.definition else {
                return false;
            };
            dimension.dimension == DimensionKind::Diameter
                && dimension.literal_nominal().is_some_and(|value| {
                    (value.value.get() - 0.625 * MM_PER_INCH).abs() < VALUE_TOLERANCE
                })
        })
        .expect("counterbore dimension");
    let cylinders = annotation
        .targets
        .iter()
        .filter_map(|target| {
            let PmiTarget::Face { face } = &target.entity else {
                return None;
            };
            let face = ir
                .geometry
                .faces
                .iter()
                .find(|candidate| &candidate.id == face)?;
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|candidate| candidate.id == face.surface)?;
            let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
                return None;
            };
            Some(cylinder)
        })
        .collect::<Vec<_>>();
    for (x, z) in [(5.25, -2.25), (-5.25, -2.25), (-5.25, -7.25), (5.25, -7.25)] {
        assert!(
            cylinders.iter().any(|cylinder| {
                let origin = cylinder.origin().get();
                (origin.x - x * MM_PER_INCH).abs() < VALUE_TOLERANCE
                    && (origin.y - 1.25 * MM_PER_INCH).abs() < VALUE_TOLERANCE
                    && (origin.z - z * MM_PER_INCH).abs() < VALUE_TOLERANCE
                    && (cylinder.radius().get() - 0.625 * MM_PER_INCH / 2.0).abs() < VALUE_TOLERANCE
            }),
            "missing counterbore face at ({x}, 1.25, {z}) inches"
        );
    }
}

fn assert_tolerance<'a>(
    ir: &'a CadIr,
    kind: &GeometricToleranceKind,
    magnitude: f64,
    datums: &[&str],
    modifiers: &[ToleranceModifier],
) -> &'a PmiAnnotation {
    ir.model.pmi.iter().find(|annotation| {
        let PmiDefinition::GeometricTolerance { tolerance, magnitude: Some(value), datum_system, modifiers: actual_modifiers, .. } = &annotation.definition else { return false };
        tolerance == kind
            && (value.get().value.get() - magnitude * MM_PER_INCH).abs() < VALUE_TOLERANCE
            && datum_system.as_ref().map(|id| datum_names(ir, id)).unwrap_or_default() == datums
            && actual_modifiers == modifiers
            && annotation.targets.iter().any(|target| matches!(&target.entity, PmiTarget::Face { .. }))
    }).unwrap_or_else(|| panic!("missing {kind:?} {magnitude} inches, datums {datums:?}, modifiers {modifiers:?}, and a face target"))
}

fn assert_cylinder_axes(ir: &CadIr, annotation: &PmiAnnotation, diameter: f64, count: usize) {
    let mut axes: Vec<(Vector3, Point3)> = Vec::new();
    for target in &annotation.targets {
        let PmiTarget::Face { face } = &target.entity else {
            continue;
        };
        let Some(face) = ir
            .geometry
            .faces
            .iter()
            .find(|candidate| &candidate.id == face)
        else {
            continue;
        };
        let Some(surface) = ir
            .geometry
            .surfaces
            .iter()
            .find(|candidate| candidate.id == face.surface)
        else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
            continue;
        };
        if (cylinder.radius().get() * 2.0 - diameter * MM_PER_INCH).abs() >= VALUE_TOLERANCE {
            continue;
        }

        let axis = *cylinder.frame().axis().as_raw();
        let origin = cylinder.origin().get();
        if !axes.iter().any(|(known_axis, known_origin)| {
            known_axis.dot(axis).abs() >= 1.0 - CYLINDER_AXIS_DIRECTION_TOLERANCE
                && Vector3::new(
                    origin.x - known_origin.x,
                    origin.y - known_origin.y,
                    origin.z - known_origin.z,
                )
                .cross(*known_axis)
                .norm()
                    < CYLINDER_AXIS_ORIGIN_TOLERANCE_MM
        }) {
            axes.push((axis, origin));
        }
    }
    assert_eq!(
        axes.len(),
        count,
        "expected {count} distinct cylinder axes of diameter {diameter} inches"
    );
}

fn assert_depth_targets_counterbore(
    ir: &CadIr,
    depth_name: &str,
    counterbore_name: &str,
    nominal: f64,
    deviation: f64,
    counterbore_diameter: f64,
    target_count: usize,
) {
    let annotation = ir
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some(depth_name))
        .unwrap_or_else(|| panic!("missing {depth_name} PMI"));
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("{depth_name} dimension")
    };
    assert_eq!(dimension.dimension, DimensionKind::Size);
    let value = dimension.literal_nominal().expect("depth nominal");
    assert!((value.value.get() - nominal * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("depth plus-minus tolerance")
    };
    assert!((lower.get() + deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    assert!((upper.get() - deviation * MM_PER_INCH).abs() < VALUE_TOLERANCE);
    assert_cylinder_axes(ir, annotation, counterbore_diameter, target_count);

    let counterbore = ir
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some(counterbore_name))
        .unwrap_or_else(|| panic!("missing {counterbore_name} PMI"));
    let PmiDefinition::Dimension(counterbore_dimension) = &counterbore.definition else {
        panic!("{counterbore_name} dimension")
    };
    assert_eq!(counterbore_dimension.dimension, DimensionKind::Diameter);
    let depth_faces = annotation
        .targets
        .iter()
        .filter_map(|target| match &target.entity {
            PmiTarget::Face { face } => Some(face),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    let counterbore_faces = counterbore
        .targets
        .iter()
        .filter_map(|target| match &target.entity {
            PmiTarget::Face { face } => Some(face),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        depth_faces, counterbore_faces,
        "{depth_name} and {counterbore_name} face targets"
    );
}

fn assert_spherical_position(ir: &CadIr) {
    let annotation = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.025,
        &["D", "B", "C"],
        &[],
    );
    let PmiDefinition::GeometricTolerance { zones, .. } = &annotation.definition else {
        panic!("spherical position definition")
    };
    let [zone] = zones.as_slice() else {
        panic!("one spherical tolerance zone")
    };
    assert_eq!(
        zone.form,
        cadmpeg_ir::pmi::zones::ToleranceZoneForm::Spherical
    );
}

#[test]
fn ftc_06_0812_nominal_and_counterbore_parameter_remain_distinct_source_values() {
    let result = ftc_06();
    let ir = result.ir();
    let diameter = ir
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Diameter49"))
        .expect("Diameter49 PMI");
    let PmiDefinition::Dimension(dimension) = &diameter.definition else {
        panic!("Diameter49 dimension")
    };
    let nominal = dimension.literal_nominal().expect("Diameter49 nominal");
    assert!((nominal.value.get() - 0.812 * MM_PER_INCH).abs() < VALUE_TOLERANCE);

    assert!(ir.design.parameters.iter().any(|parameter| {
        parameter
            .name
            .as_ref()
            .is_some_and(|name| name == "C'Bore Dia.")
            && parameter.value.as_ref().is_some_and(|value| {
                let cadmpeg_ir::design::parameter::ParameterValue::Number(value) = value else {
                    return false;
                };
                (value.get() - 0.8125 * MM_PER_INCH).abs() < VALUE_TOLERANCE
            })
    }));
}

#[test]
fn ftc_06_hole_dimensions_match_nist_and_step() {
    let result = ftc_06();
    let ir = result.ir();
    assert_dimension(ir, &DimensionKind::Diameter, 0.415, 0.008);
    assert_dimension(ir, &DimensionKind::Diameter, 0.625, 0.020);
    assert_counterbore_targets(ir);
    // The STEP source gives 0.5625 rather than the workbook's 0.563.
    assert_dimension(ir, &DimensionKind::Diameter, 0.5625, 0.008);
    assert_dimension(ir, &DimensionKind::Diameter, 0.281, 0.008);
    assert_dimension(ir, &DimensionKind::Diameter, 0.40, 0.01);
    // The STEP source gives 0.125 rather than the workbook's 0.12.
    assert_named_dimension_targets(ir, "Radius8", &DimensionKind::Radius, 0.125, 0.02, 24);
    assert_named_dimension_targets(ir, "Radius2", &DimensionKind::Radius, 0.50, 0.02, 2);
    assert_dimension(ir, &DimensionKind::Size, 0.50, 0.02);
    assert_dimension(ir, &DimensionKind::Size, 0.5625, 0.02);
    assert_dimension(ir, &DimensionKind::Size, 0.31, 0.02);
    assert_depth_targets_counterbore(ir, "Depth1", "CounterBore5", 0.50, 0.02, 0.625, 4);
    assert_depth_targets_counterbore(ir, "Depth20", "Diameter49", 0.5625, 0.02, 0.8125, 2);
    assert_depth_targets_counterbore(ir, "Depth4", "Diameter22", 0.31, 0.02, 0.40, 4);
    assert_spherical_position(ir);
    let hole_and_counterbore = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.025,
        &["A", "B", "C"],
        &[ToleranceModifier::MaximumMaterialRequirement],
    );
    assert_cylinder_axes(ir, hole_and_counterbore, 0.415, 4);
    assert_cylinder_axes(ir, hole_and_counterbore, 0.625, 4);
    let hole = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.015,
        &["C", "A", "B"],
        &[],
    );
    assert_cylinder_axes(ir, hole, 0.5625, 2);
    let counterbore = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.025,
        &["C", "A", "B"],
        &[ToleranceModifier::MaximumMaterialRequirement],
    );
    // The STEP source gives 0.8125 rather than the workbook's 0.813.
    assert_cylinder_axes(ir, counterbore, 0.8125, 2);
    let hole = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.015,
        &["E", "A", "B"],
        &[],
    );
    assert_cylinder_axes(ir, hole, 0.281, 4);
    let counterbore = assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.020,
        &["F"],
        &[ToleranceModifier::MaximumMaterialRequirement],
    );
    assert_eq!(counterbore.name.as_deref(), Some("Position14"));
    assert_cylinder_axes(ir, counterbore, 0.40, 4);
}

#[test]
fn ftc_08_tangent_and_free_state_tolerances_match_nist() {
    let result = ftc_08();
    let ir = result.ir();
    assert_tolerance(
        ir,
        &GeometricToleranceKind::Parallelism,
        0.015,
        &["D"],
        &[ToleranceModifier::TangentPlane],
    );
    assert_tolerance(
        ir,
        &GeometricToleranceKind::Position,
        0.020,
        &["A", "B"],
        &[
            ToleranceModifier::MaximumMaterialRequirement,
            ToleranceModifier::FreeState,
        ],
    );
}

#[test]
fn ftc_08_common_datum_compartments_match_nist() {
    let result = ftc_08();
    let ir = result.ir();
    for (magnitude, expected, modifier) in [
        (0.04, ["D", "E", "F"], None),
        (
            0.015,
            ["D", "H", "J"],
            Some(DatumModifier::MaximumMaterialRequirement),
        ),
    ] {
        assert!(
            ir.model.pmi.iter().any(|annotation| {
                let PmiDefinition::GeometricTolerance {
                    tolerance: GeometricToleranceKind::SurfaceProfile,
                    magnitude: Some(value),
                    datum_system: Some(system),
                    ..
                } = &annotation.definition
                else {
                    return false;
                };
                if (value.get().value.get() - magnitude * MM_PER_INCH).abs() >= VALUE_TOLERANCE
                    || datum_names(ir, system) != expected
                    || !annotation
                        .targets
                        .iter()
                        .any(|target| matches!(&target.entity, PmiTarget::Face { .. }))
                {
                    return false;
                }
                let Some(datum_system) = ir.model.pmi.iter().find(|pmi| &pmi.id == system) else {
                    return false;
                };
                let PmiDefinition::DatumSystem { references } = &datum_system.definition else {
                    return false;
                };
                let [primary, second, third] = references.as_slice() else {
                    return false;
                };
                primary.precedence < second.precedence
                    && second.precedence == third.precedence
                    && primary.modifiers.is_empty()
                    && second.modifiers.iter().eq(&modifier)
                    && third.modifiers.iter().eq(&modifier)
            }),
            "missing surface profile {magnitude} inches with common datum references {expected:?}"
        );
    }
}

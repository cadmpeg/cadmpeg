// SPDX-License-Identifier: Apache-2.0
//! Scaled and mirrored assembly occurrences across a STEP write round trip (#5258).

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, CurveId, OccurrenceId, PmiId,
    ProceduralSurfaceId, ProductDefinitionId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;

use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::{decode_source, written_and_decoded, written_step};
use crate::StepSchema;

const SCHEMAS: [StepSchema; 6] = [
    StepSchema::Ap203Edition1,
    StepSchema::Ap203Edition2,
    StepSchema::Ap214,
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];

fn count_loss(report: &ExportReport, code: StepLossCode) -> usize {
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[derive(Debug)]
struct WorldBody {
    volume: f64,
    area: f64,
    centroid: [f64; 3],
    bbox_min: [f64; 3],
    bbox_max: [f64; 3],
}

fn walk_world_bodies(
    def_id: &ProductDefinitionId,
    parent_t: Transform,
    defs: &std::collections::HashMap<&ProductDefinitionId, &ProductDefinition>,
    occs: &std::collections::HashMap<&OccurrenceId, &Occurrence>,
    bodies: &std::collections::HashMap<&str, &cadmpeg_ir::topology::Body>,
    by_body: &std::collections::HashMap<&str, &cadmpeg_measure::report::BodyMeasures>,
    out: &mut Vec<WorldBody>,
) {
    let Some(def) = defs.get(def_id) else {
        return;
    };
    for body_id in &def.bodies {
        let Some(body) = bodies.get(body_id.as_str()) else {
            continue;
        };
        let Some(row) = by_body.get(body_id.as_str()) else {
            continue;
        };
        let wt = parent_t
            .compose(body.transform.unwrap_or_default())
            .expect("finite world transform");
        let cols = wt
            .linear_columns()
            .map(cadmpeg_ir::units::FiniteVector3::get);
        let det = cols[0].dot(cols[1].cross(cols[2])).abs();
        let scale = cols[0].norm();
        let vol = row
            .volume()
            .as_ref()
            .and_then(Quantity::measured)
            .expect("measured volume")
            .value()
            .value
            .get()
            * det;
        let area = row
            .area()
            .as_ref()
            .and_then(Quantity::measured)
            .expect("measured area")
            .value()
            .value
            .get()
            * scale
            * scale;
        let raw_c = row
            .centroid()
            .as_ref()
            .and_then(Quantity::measured)
            .expect("measured centroid")
            .value()
            .value
            .get();
        let c = wt.apply_point(raw_c).expect("finite centroid").get();
        let bbox = row.bbox().measured().expect("measured bbox").value();
        let bmin = bbox.min.get();
        let bmax = bbox.max.get();
        let mut wmin = [f64::INFINITY; 3];
        let mut wmax = [f64::NEG_INFINITY; 3];
        for x in [bmin.x, bmax.x] {
            for y in [bmin.y, bmax.y] {
                for z in [bmin.z, bmax.z] {
                    let p = wt
                        .apply_point(Point3::new(x, y, z))
                        .expect("finite corner")
                        .get();
                    for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                        wmin[k] = wmin[k].min(v);
                        wmax[k] = wmax[k].max(v);
                    }
                }
            }
        }
        out.push(WorldBody {
            volume: vol,
            area,
            centroid: [c.x, c.y, c.z],
            bbox_min: wmin,
            bbox_max: wmax,
        });
    }
    for occ_id in &def.occurrences {
        let Some(occ) = occs.get(occ_id) else {
            continue;
        };
        let ot = parent_t
            .compose(occ.transform.unwrap_or_default())
            .expect("finite occurrence transform");
        walk_world_bodies(&occ.prototype, ot, defs, occs, bodies, by_body, out);
    }
}

fn world_bodies(label: &str, ir: &CadIr) -> Vec<WorldBody> {
    use std::collections::{HashMap, HashSet};

    let report = measured(label, ir).unwrap_or_else(|err| panic!("{label}: measure failed: {err}"));
    let by_body: HashMap<&str, _> = report
        .bodies()
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    let defs: HashMap<&ProductDefinitionId, &ProductDefinition> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| (&d.id, d))
        .collect();
    let occs: HashMap<&OccurrenceId, &Occurrence> =
        ir.model.occurrences.iter().map(|o| (&o.id, o)).collect();
    let bodies: HashMap<&str, _> = ir
        .geometry
        .bodies
        .iter()
        .map(|b| (b.id.as_str(), b))
        .collect();
    let incoming: HashSet<&ProductDefinitionId> =
        ir.model.occurrences.iter().map(|o| &o.prototype).collect();

    let mut out = Vec::new();
    for def in &ir.model.product_definitions {
        if !incoming.contains(&def.id) && !matches!(def.storage, Storage::External(_)) {
            walk_world_bodies(
                &def.id,
                Transform::identity(),
                &defs,
                &occs,
                &bodies,
                &by_body,
                &mut out,
            );
        }
    }
    out.sort_by(|a, b| {
        a.volume
            .total_cmp(&b.volume)
            .then_with(|| a.area.total_cmp(&b.area))
            .then_with(|| a.centroid[0].total_cmp(&b.centroid[0]))
            .then_with(|| a.centroid[1].total_cmp(&b.centroid[1]))
            .then_with(|| a.centroid[2].total_cmp(&b.centroid[2]))
    });
    out
}

fn assert_world_measures_agree(label: &str, before: &CadIr, after: &CadIr) {
    let want = world_bodies(label, before);
    let got = world_bodies(label, after);
    assert_eq!(
        want.len(),
        got.len(),
        "{label}: world instance count mismatch:\n  want: {want:#?}\n  got:  {got:#?}"
    );
    let check = |what: &str, a: f64, b: f64| {
        let tol = 1.0e-4 * a.abs().max(b.abs()).max(1.0);
        assert!(
            (a - b).abs() <= tol,
            "{label}: {what} mismatch: want {a}, got {b} (tol {tol})\n  want: {want:#?}\n  got:  {got:#?}"
        );
    };
    for (i, (w, g)) in want.iter().zip(&got).enumerate() {
        check(&format!("[{i}].volume"), w.volume, g.volume);
        check(&format!("[{i}].area"), w.area, g.area);
        for k in 0..3 {
            check(
                &format!("[{i}].centroid[{k}]"),
                w.centroid[k],
                g.centroid[k],
            );
            check(
                &format!("[{i}].bbox_min[{k}]"),
                w.bbox_min[k],
                g.bbox_min[k],
            );
            check(
                &format!("[{i}].bbox_max[{k}]"),
                w.bbox_max[k],
                g.bbox_max[k],
            );
        }
    }
}

fn assert_no_operator(text: &str, report: &ExportReport) {
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "unexpected CARTESIAN_TRANSFORMATION_OPERATOR_3D:\n{text}"
    );
    assert_eq!(
        count_loss(report, StepLossCode::PlacementOperator),
        0,
        "unexpected PlacementOperator loss: {:#?}",
        report.losses
    );
    assert_eq!(
        count_loss(report, StepLossCode::OccurrencePlacementNotRigid),
        0,
        "unexpected OccurrencePlacementNotRigid loss: {:#?}",
        report.losses
    );
}

fn diag(x: f64, y: f64, z: f64, tx: f64, ty: f64, tz: f64) -> Transform {
    Transform::affine([[x, 0.0, 0.0, tx], [0.0, y, 0.0, ty], [0.0, 0.0, z, tz]])
        .expect("finite diagonal transform")
}

fn single_occurrence_cube(transform: Transform) -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    let body_id = ir.geometry.bodies[0].id.clone();

    let mut root = ProductDefinition::new(
        ProductDefinitionId::mint("test:asm:product-definition#root").unwrap(),
        Storage::Embedded,
    );
    root.kind = Some(ProductDefinitionKind::Assembly);
    let occ_id = OccurrenceId::mint("test:asm:occurrence#part-1").unwrap();
    root.occurrences = vec![occ_id.clone()];

    let mut part = ProductDefinition::new(
        ProductDefinitionId::mint("test:asm:product-definition#part").unwrap(),
        Storage::Embedded,
    );
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![body_id];

    let mut occ = Occurrence::new(occ_id, part.id.clone(), Some(transform));
    occ.name = Some("Part1".to_owned());

    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = vec![occ];
    ir.finalize();
    ir
}

#[test]
fn single_level_scaled_and_mirrored_occurrences_round_trip_across_all_schemas() {
    let transforms = [
        ("scale_10", diag(10.0, 10.0, 10.0, 5.0, -3.0, 2.0)),
        ("scale_0_1", diag(0.1, 0.1, 0.1, 1.0, 2.0, 3.0)),
        ("mirror_x", diag(-1.0, 1.0, 1.0, 4.0, 0.0, 0.0)),
        ("scale_mirror", diag(-10.0, 10.0, 10.0, 12.0, -5.0, 7.0)),
    ];
    for (name, transform) in transforms {
        let ir = single_occurrence_cube(transform);
        for schema in SCHEMAS {
            let label = format!("{name}/{schema:?}");
            let (text, report, decoded) = written_and_decoded(&ir, schema);
            assert_no_operator(&text, &report);
            assert!(
                text.contains("ITEM_DEFINED_TRANSFORMATION"),
                "{label}: expected rigid ITEM_DEFINED_TRANSFORMATION"
            );
            assert_valid(&decoded);
            assert_world_measures_agree(&label, &ir, &decoded);
        }
    }
}

#[test]
fn reflected_occurrences_across_different_planes_share_one_mirrored_variant() {
    let mut ir = unit_cube().expect("unit cube");
    let body_id = ir.geometry.bodies[0].id.clone();

    let mut root = ProductDefinition::new(
        ProductDefinitionId::mint("test:dedup:product-definition#root").unwrap(),
        Storage::Embedded,
    );
    root.kind = Some(ProductDefinitionKind::Assembly);
    let occ_plain_id = OccurrenceId::mint("test:dedup:occurrence#plain").unwrap();
    let occ_mx_id = OccurrenceId::mint("test:dedup:occurrence#mirror-x").unwrap();
    let occ_my_id = OccurrenceId::mint("test:dedup:occurrence#mirror-y").unwrap();
    root.occurrences = vec![occ_plain_id.clone(), occ_mx_id.clone(), occ_my_id.clone()];

    let mut part = ProductDefinition::new(
        ProductDefinitionId::mint("test:dedup:product-definition#part").unwrap(),
        Storage::Embedded,
    );
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![body_id];

    let occ_plain = Occurrence::new(
        occ_plain_id,
        part.id.clone(),
        Some(diag(1.0, 1.0, 1.0, 0.0, 0.0, 0.0)),
    );
    let occ_mx = Occurrence::new(
        occ_mx_id,
        part.id.clone(),
        Some(diag(-1.0, 1.0, 1.0, 5.0, 0.0, 0.0)),
    );
    let occ_my = Occurrence::new(
        occ_my_id,
        part.id.clone(),
        Some(diag(1.0, -1.0, 1.0, 10.0, 0.0, 0.0)),
    );

    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = vec![occ_mx, occ_my, occ_plain];
    ir.finalize();

    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert_no_operator(&text, &report);
    // Root + original unscaled part + one shared mirrored variant = 3 product definitions.
    let pd_count = text.matches(" = PRODUCT_DEFINITION(").count();
    assert_eq!(pd_count, 3, "expected 3 PRODUCT_DEFINITIONs:\n{text}");
    assert_valid(&decoded);
    assert_world_measures_agree("dedup", &ir, &decoded);
}

#[test]
fn nested_assembly_occurrence_propagates_scale_and_reflection() {
    let mut ir = unit_cube().expect("unit cube");
    let body_id = ir.geometry.bodies[0].id.clone();

    let root_id = ProductDefinitionId::mint("test:nest:product-definition#root").unwrap();
    let sub_id = ProductDefinitionId::mint("test:nest:product-definition#sub").unwrap();
    let part_id = ProductDefinitionId::mint("test:nest:product-definition#part").unwrap();

    let occ_sub_id = OccurrenceId::mint("test:nest:occurrence#sub").unwrap();
    let occ_direct_id = OccurrenceId::mint("test:nest:occurrence#direct").unwrap();
    let occ_child_id = OccurrenceId::mint("test:nest:occurrence#child").unwrap();

    let mut root = ProductDefinition::new(root_id, Storage::Embedded);
    root.kind = Some(ProductDefinitionKind::Assembly);
    root.occurrences = vec![occ_direct_id.clone(), occ_sub_id.clone()];

    let mut sub = ProductDefinition::new(sub_id.clone(), Storage::Embedded);
    sub.kind = Some(ProductDefinitionKind::Assembly);
    sub.occurrences = vec![occ_child_id.clone()];

    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![body_id];

    let occ_direct = Occurrence::new(
        occ_direct_id,
        part_id.clone(),
        Some(diag(1.0, 1.0, 1.0, 0.0, 0.0, 0.0)),
    );
    let occ_child = Occurrence::new(
        occ_child_id,
        part_id,
        Some(diag(1.0, 1.0, 1.0, 3.0, 0.0, 0.0)),
    );

    ir.model.product_definitions = vec![part, root, sub];
    for (name, transform) in [
        ("scale_10", diag(10.0, 10.0, 10.0, 2.0, 0.0, 0.0)),
        ("mirror_x", diag(-1.0, 1.0, 1.0, 20.0, 0.0, 0.0)),
        ("scale_mirror", diag(-10.0, 10.0, 10.0, 50.0, 1.0, -2.0)),
    ] {
        let occ_sub = Occurrence::new(occ_sub_id.clone(), sub_id.clone(), Some(transform));
        let mut doc = ir.clone();
        doc.model.occurrences = vec![occ_child.clone(), occ_direct.clone(), occ_sub];
        doc.finalize();

        let (text, report, decoded) = written_and_decoded(&doc, StepSchema::Ap242Edition3);
        assert_no_operator(&text, &report);
        assert_valid(&decoded);
        assert_world_measures_agree(name, &doc, &decoded);
    }
}

#[test]
fn variant_preserves_appearance_layer_attribute_and_pmi_targets() {
    let mut ir = single_occurrence_cube(diag(-2.0, 2.0, 2.0, 10.0, 0.0, 0.0));
    let body_id = ir.geometry.bodies[0].id.clone();
    let face_id = ir.geometry.faces[0].id.clone();
    let occ_id = ir.model.occurrences[0].id.clone();

    let appearance_id = AppearanceId::mint("test:meta:appearance#red").unwrap();
    let mut appearance = Appearance::new(appearance_id.clone());
    appearance.base_color = Some(Color::new(1.0, 0.0, 0.0, 1.0).unwrap());
    ir.model.appearances.push(appearance);
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        AppearanceBindingId::mint("test:meta:appearance-binding#face").unwrap(),
        InstanceTarget::new(AppearanceTarget::Face(face_id.clone())),
        appearance_id.clone(),
    ));
    let path_binding = AppearanceBinding::new(
        AppearanceBindingId::mint("test:meta:appearance-binding#path").unwrap(),
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id.clone()),
            path: Some(OccurrencePath(vec![PathStep {
                occurrence: StepRef::Occurrence(occ_id),
                configuration: None,
            }])),
            state: None,
        },
        appearance_id,
    );
    ir.model.appearance_bindings.push(path_binding);

    ir.model.presentation_layers.push(PresentationLayer {
        id: cadmpeg_ir::ids::LayerId::mint("test:meta:layer#main").unwrap(),
        name: "MainLayer".to_owned(),
        parent: None,
        description: None,
        visible: Some(true),
        items: [InstanceTarget::new(PresentationItem::Body {
            body: body_id.clone(),
        })]
        .into_iter()
        .collect(),
        native_ref: None,
    });
    ir.model.attributes.push(SourceAttribute {
        id: AttributeId::mint("test:meta:attribute#tag").unwrap(),
        target: InstanceTarget::new(AttributeTarget::Body(body_id)),
        name: "tag".to_owned(),
        values: vec![Some(AttributeValue::String("mirror-me".to_owned()))],
    });
    ir.model.pmi.push(PmiAnnotation::new(
        PmiId::mint("test:meta:pmi#datum-a").unwrap(),
        vec![InstanceTarget::new(PmiTarget::Face { face: face_id })],
        PmiDefinition::Datum {
            identification: Some(cadmpeg_core::text::NonBlankString::new("A").unwrap()),
        },
    ));
    ir.finalize();

    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap242Edition3);
    assert_no_operator(&text, &report);
    assert!(
        text.contains("STYLED_ITEM("),
        "expected STYLED_ITEM:\n{text}"
    );
    assert!(
        text.contains("PRESENTATION_LAYER_ASSIGNMENT('MainLayer'"),
        "expected PRESENTATION_LAYER_ASSIGNMENT:\n{text}"
    );
    assert!(
        text.contains("DATUM_FEATURE("),
        "expected DATUM_FEATURE:\n{text}"
    );
    assert_valid(&decoded);
    assert_world_measures_agree("metadata", &ir, &decoded);
}

#[test]
fn asm_nested_fixture_scaled_and_mirrored_round_trips_without_operator() {
    let bytes = include_bytes!("../../../../corpus/alibre/asm_nested.stp");
    let source = decode_source(bytes.as_slice()).ir().clone();
    let last_index = source.model.occurrences.len() - 1;
    let orig_t = source.model.occurrences[last_index]
        .transform
        .unwrap_or_default();
    let orig_rows = orig_t.rows();
    let [tx, ty, tz] = [orig_rows[0][3], orig_rows[1][3], orig_rows[2][3]];

    for (name, linear) in [
        ("scale_10", [10.0, 10.0, 10.0]),
        ("scale_0_1", [0.1, 0.1, 0.1]),
        ("mirror_x", [-1.0, 1.0, 1.0]),
        ("scale_mirror", [-10.0, 10.0, 10.0]),
    ] {
        let mut ir = source.clone();
        ir.model.occurrences[last_index].transform =
            Some(diag(linear[0], linear[1], linear[2], tx, ty, tz));
        ir.finalize();
        for schema in [
            StepSchema::Ap203Edition1,
            StepSchema::Ap203Edition2,
            StepSchema::Ap214,
            StepSchema::Ap242Edition3,
        ] {
            let label = format!("asm_nested/{name}/{schema:?}");
            let (text, report, decoded) = written_and_decoded(&ir, schema);
            assert_no_operator(&text, &report);
            assert_valid(&decoded);
            assert_world_measures_agree(&label, &ir, &decoded);
        }
    }
}

#[test]
fn occurrence_with_procedural_surface_without_solved_form_has_no_operator() {
    let mut ir = single_occurrence_cube(diag(-2.0, 2.0, 2.0, 3.0, 4.0, 5.0));
    let directrix_id = CurveId::mint("test:proc:curve#dir").unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix_id.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            UnitVector3::X_AXIS,
        ))),
    });
    let sweep_id = ProceduralSurfaceId::mint("test:proc:procedural-surface#sweep").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        sweep_id.clone(),
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(
                directrix_id.clone(),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        ),
        None,
    ));
    let rev_id = ProceduralSurfaceId::mint("test:proc:procedural-surface#rev").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        rev_id.clone(),
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                directrix_id,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        None,
    ));
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: sweep_id,
        cache: None,
    };
    ir.geometry.surfaces[1].geometry = SurfaceGeometry::Procedural {
        construction: rev_id,
        cache: None,
    };
    ir.finalize();
    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_no_operator(&text, &report);

    // Opaque unknown procedural surface without solved form still falls back honestly.
    let mut opaque = single_occurrence_cube(diag(10.0, 10.0, 10.0, 0.0, 0.0, 0.0));
    opaque.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    opaque.finalize();
    let (text, report) = written_step(&opaque, StepSchema::Ap242Edition3);
    assert!(
        text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "expected operator fallback for opaque carrier"
    );
    assert_eq!(count_loss(&report, StepLossCode::PlacementOperator), 1);
}

#[test]
fn double_scaled_nested_assembly_prunes_intermediate_variants() {
    let mut ir = unit_cube().expect("unit cube");
    let body_id = ir.geometry.bodies[0].id.clone();

    let root_id = ProductDefinitionId::mint("test:dbl:product-definition#root").unwrap();
    let sub_id = ProductDefinitionId::mint("test:dbl:product-definition#sub").unwrap();
    let part_id = ProductDefinitionId::mint("test:dbl:product-definition#part").unwrap();
    let occ_sub_id = OccurrenceId::mint("test:dbl:occurrence#parent").unwrap();
    let occ_child_id = OccurrenceId::mint("test:dbl:occurrence#child").unwrap();

    let mut root = ProductDefinition::new(root_id, Storage::Embedded);
    root.kind = Some(ProductDefinitionKind::Assembly);
    root.occurrences = vec![occ_sub_id.clone()];

    let mut sub = ProductDefinition::new(sub_id.clone(), Storage::Embedded);
    sub.kind = Some(ProductDefinitionKind::Assembly);
    sub.occurrences = vec![occ_child_id.clone()];

    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![body_id];

    // Child occurrence ID sorts before parent occurrence ID.
    let occ_child = Occurrence::new(
        occ_child_id,
        part_id,
        Some(diag(5.0, 5.0, 5.0, 1.0, 0.0, 0.0)),
    );
    let occ_sub = Occurrence::new(occ_sub_id, sub_id, Some(diag(2.0, 2.0, 2.0, 0.0, 3.0, 0.0)));

    ir.model.product_definitions = vec![part, root, sub];
    ir.model.occurrences = vec![occ_child, occ_sub];
    ir.finalize();

    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap242Edition3);
    assert_no_operator(&text, &report);
    // Only root + sub@v + part@v = 3 product definitions; no orphan intermediate variant.
    assert_eq!(
        text.matches(" = PRODUCT_DEFINITION(").count(),
        3,
        "unexpected orphan product definition:\n{text}"
    );
    assert_valid(&decoded);
    assert_world_measures_agree("double_scaled", &ir, &decoded);
}

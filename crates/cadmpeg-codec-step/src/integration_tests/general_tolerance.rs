// SPDX-License-Identifier: Apache-2.0
//! AP242 general tolerance export and round-trip contracts (#5566).

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::{
    AngleSelection, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity,
    PmiTarget, PmiValue,
};
use cadmpeg_ir::products::{
    AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass, Occurrence,
    ProductDefinition, ProductDefinitionKind,
};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use crate::loss::StepLossCode;
use crate::pmi_words;
use crate::test_support::assert_valid;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

fn deviations(half: f64) -> Deviations {
    Deviations {
        lower: FiniteReal::new(-half).expect("finite lower"),
        upper: FiniteReal::new(half).expect("finite upper"),
    }
}

fn width_dimension(
    id: &str,
    name: &str,
    face: cadmpeg_ir::ids::FaceId,
    nominal: f64,
    tolerance: Option<Tolerance>,
    decimals: Option<u8>,
) -> PmiAnnotation {
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(nominal, PmiQuantity::Length).expect("finite nominal"),
    ));
    dimension.tolerance = tolerance;
    dimension.decimals = decimals;
    let mut annotation = PmiAnnotation::new(
        PmiId::mint(id).expect("annotation identity"),
        vec![PmiTarget::Face { face }.into()],
        PmiDefinition::Dimension(dimension),
    );
    annotation.name = Some(name.to_owned());
    annotation
}

fn effective_limits(
    ir: &cadmpeg_ir::CadIr,
    definition_id: &str,
    dimension: &PmiDimension,
) -> Option<(f64, f64)> {
    let nominal = dimension.literal_nominal()?.value.get();
    let dev = match &dimension.tolerance {
        Some(Tolerance::Deviations(d)) => d.clone(),
        Some(Tolerance::General) => {
            let def = ir
                .model
                .product_definitions
                .iter()
                .find(|d| d.id.as_str() == definition_id)?;
            let general = def.general_tolerance.as_ref()?;
            pmi_words::resolve_general_deviations(
                general,
                dimension.quantity()?,
                dimension.decimals,
                Some(nominal),
            )?
        }
        _ => return None,
    };
    Some((nominal + dev.lower.get(), nominal + dev.upper.get()))
}

fn find_dim<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a PmiDimension {
    let ann = ir
        .model
        .pmi
        .iter()
        .find(|ann| ann.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing dimension {name:?}"));
    match &ann.definition {
        PmiDefinition::Dimension(dim) => dim,
        other => panic!("expected dimension {name:?}, got {other:?}"),
    }
}

fn approx_limits(actual: Option<(f64, f64)>, expected: (f64, f64)) {
    let (lo, hi) = actual.expect("effective limits");
    assert!(
        (lo - expected.0).abs() < 1e-9 && (hi - expected.1).abs() < 1e-9,
        "expected {expected:?}, got ({lo}, {hi})"
    );
}

#[test]
fn ap242_e2_and_e3_keep_inherited_explicit_and_unspecified_and_track_rule_changes() {
    for schema in [StepSchema::Ap242Edition2, StepSchema::Ap242Edition3] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
        let root_id = {
            let definition = ir
                .model
                .product_definitions
                .iter_mut()
                .find(|definition| definition.is_root())
                .expect("root definition");
            definition.general_tolerance = Some(GeneralTolerance {
                linear: Some(LinearGeneral::Uniform(deviations(0.1))),
                ..GeneralTolerance::new()
            });
            definition.id.as_str().to_owned()
        };
        let face0 = ir.geometry.faces[0].id.clone();
        let face1 = ir.geometry.faces[1].id.clone();
        let face2 = ir.geometry.faces[2].id.clone();
        ir.model.pmi.push(width_dimension(
            "test:model:pmi#inherited",
            "inherited",
            face0,
            12.5,
            Some(Tolerance::General),
            None,
        ));
        ir.model.pmi.push(width_dimension(
            "test:model:pmi#explicit",
            "explicit",
            face1,
            12.5,
            Some(Tolerance::Deviations(deviations(0.02))),
            None,
        ));
        ir.model.pmi.push(width_dimension(
            "test:model:pmi#unspecified",
            "unspecified",
            face2,
            12.5,
            None,
            None,
        ));

        let (text, report) = written_step(&ir, schema);
        assert!(
            !report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "general_tolerance.dropped"),
            "{schema:?}: {:?}",
            report.losses
        );
        assert!(!report
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::PmiAnnotationNotWritten.kind()));
        assert!(text.contains("'general tolerance'"), "{text}");
        assert!(text.contains("DIMENSIONAL_SIZE("), "{text}");
        assert!(
            text.contains("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION("),
            "{text}"
        );
        assert_eq!(text.matches("PLUS_MINUS_TOLERANCE(").count(), 1, "{text}");

        let back = decode_source(&text);
        let back_ir = back.ir();
        assert_valid(back_ir);
        let back_def_id = back_ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.general_tolerance.is_some())
            .expect("general tolerance definition")
            .id
            .as_str();
        assert_eq!(
            find_dim(back_ir, "inherited").tolerance,
            Some(Tolerance::General)
        );
        approx_limits(
            effective_limits(back_ir, back_def_id, find_dim(back_ir, "inherited")),
            (12.4, 12.6),
        );
        assert_eq!(
            find_dim(back_ir, "explicit").tolerance,
            Some(Tolerance::Deviations(deviations(0.02)))
        );
        approx_limits(
            effective_limits(back_ir, back_def_id, find_dim(back_ir, "explicit")),
            (12.48, 12.52),
        );
        assert_eq!(find_dim(back_ir, "unspecified").tolerance, None);

        // Change the part's general rule from ±0.1 mm to ±0.2 mm: only the
        // inherited dimension moves; explicit stays ±0.02 mm and unspecified stays None.
        let mut updated_ir = back_ir.clone();
        updated_ir
            .model
            .product_definitions
            .iter_mut()
            .find(|def| def.general_tolerance.is_some())
            .expect("general tolerance definition")
            .general_tolerance = Some(GeneralTolerance {
            linear: Some(LinearGeneral::Uniform(deviations(0.2))),
            ..GeneralTolerance::new()
        });
        let (updated_text, updated_report) = written_step(&updated_ir, schema);
        assert!(!updated_report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "general_tolerance.dropped"));
        let updated_back = decode_source(updated_text);
        let updated_back_ir = updated_back.ir();
        assert_valid(updated_back_ir);
        let updated_def_id = updated_back_ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.general_tolerance.is_some())
            .expect("general tolerance definition")
            .id
            .as_str();
        assert_eq!(
            find_dim(updated_back_ir, "inherited").tolerance,
            Some(Tolerance::General)
        );
        approx_limits(
            effective_limits(
                updated_back_ir,
                updated_def_id,
                find_dim(updated_back_ir, "inherited"),
            ),
            (12.3, 12.7),
        );
        approx_limits(
            effective_limits(
                updated_back_ir,
                updated_def_id,
                find_dim(updated_back_ir, "explicit"),
            ),
            (12.48, 12.52),
        );
        assert_eq!(find_dim(updated_back_ir, "unspecified").tolerance, None);

        // Also mutate the rule directly inside the exported Part 21 text from
        // ±0.1 mm to ±0.2 mm and re-read: only the inherited dimension moves.
        let mutated_text = text
            .replace("LENGTH_MEASURE(-0.1)", "LENGTH_MEASURE(-0.2)")
            .replace("LENGTH_MEASURE(0.1)", "LENGTH_MEASURE(0.2)");
        assert_ne!(mutated_text, text, "general rule measures must be in STEP");
        let mutated_back = decode_source(mutated_text);
        let mutated_ir = mutated_back.ir();
        assert_valid(mutated_ir);
        let mutated_def_id = mutated_ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.general_tolerance.is_some())
            .expect("general tolerance definition")
            .id
            .as_str();
        assert_eq!(
            find_dim(mutated_ir, "inherited").tolerance,
            Some(Tolerance::General)
        );
        approx_limits(
            effective_limits(
                mutated_ir,
                mutated_def_id,
                find_dim(mutated_ir, "inherited"),
            ),
            (12.3, 12.7),
        );
        approx_limits(
            effective_limits(mutated_ir, mutated_def_id, find_dim(mutated_ir, "explicit")),
            (12.48, 12.52),
        );
        assert_eq!(find_dim(mutated_ir, "unspecified").tolerance, None);
        let _ = root_id;
    }
}

#[test]
fn ap242_iso2768_and_by_decimals_round_trip() {
    // ISO 2768-m for 12.5 mm => ±0.2 mm => [12.3, 12.7].
    let mut iso_ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    iso_ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.is_root())
        .expect("root")
        .general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Iso2768(LinearGeneralClass::Medium)),
        ..GeneralTolerance::new()
    });
    let face = iso_ir.geometry.faces[0].id.clone();
    iso_ir.model.pmi.push(width_dimension(
        "test:model:pmi#iso-width",
        "iso_width",
        face,
        12.5,
        Some(Tolerance::General),
        None,
    ));
    let (text, report) = written_step(&iso_ir, StepSchema::Ap242Edition3);
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "general_tolerance.dropped"));
    let back = decode_source(text);
    let back_ir = back.ir();
    assert_valid(back_ir);
    let def = back_ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.general_tolerance.is_some())
        .expect("iso definition");
    assert_eq!(
        def.general_tolerance
            .as_ref()
            .and_then(|g| g.linear.as_ref()),
        Some(&LinearGeneral::Iso2768(LinearGeneralClass::Medium))
    );
    approx_limits(
        effective_limits(back_ir, def.id.as_str(), find_dim(back_ir, "iso_width")),
        (12.3, 12.7),
    );

    // ByDecimals: 1 => ±0.2 mm, 2 => ±0.05 mm; dimension with decimals=2 => [12.45, 12.55].
    let mut dec_ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    let mut map = BTreeMap::new();
    map.insert(1_u8, deviations(0.2));
    map.insert(2_u8, deviations(0.05));
    dec_ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.is_root())
        .expect("root")
        .general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::ByDecimals(map.clone())),
        ..GeneralTolerance::new()
    });
    let face = dec_ir.geometry.faces[0].id.clone();
    dec_ir.model.pmi.push(width_dimension(
        "test:model:pmi#dec-width",
        "dec_width",
        face,
        12.5,
        Some(Tolerance::General),
        Some(2),
    ));
    let (text, report) = written_step(&dec_ir, StepSchema::Ap242Edition3);
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "general_tolerance.dropped"));
    let back = decode_source(text);
    let back_ir = back.ir();
    assert_valid(back_ir);
    let def = back_ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.general_tolerance.is_some())
        .expect("by-decimals definition");
    assert_eq!(
        def.general_tolerance
            .as_ref()
            .and_then(|g| g.linear.as_ref()),
        Some(&LinearGeneral::ByDecimals(map))
    );
    let dim = find_dim(back_ir, "dec_width");
    assert_eq!(dim.tolerance, Some(Tolerance::General));
    assert_eq!(dim.decimals, Some(2));
    approx_limits(
        effective_limits(back_ir, def.id.as_str(), dim),
        (12.45, 12.55),
    );
}

fn two_part_assembly() -> (
    cadmpeg_ir::CadIr,
    cadmpeg_ir::ids::FaceId,
    cadmpeg_ir::ids::FaceId,
) {
    let mut part_a = cadmpeg_ir::examples::unit_cube().expect("cube A");
    let part_b = cadmpeg_ir::examples::unit_cube().expect("cube B");
    let cube_b_json = serde_json::to_string(&part_b)
        .expect("serialize B")
        .replace("synthetic:cube:", "synthetic:cube_b:");
    let mut doc_b: cadmpeg_ir::CadIr = serde_json::from_str(&cube_b_json).expect("deserialize B");

    let def_a_id = ProductDefinitionId::mint("test:asm:product#part-a").expect("id A");
    let def_b_id = ProductDefinitionId::mint("test:asm:product#part-b").expect("id B");
    let asm_id = ProductDefinitionId::mint("test:asm:product#assembly").expect("asm id");

    let body_a = part_a.geometry.bodies[0].id.clone();
    let body_b = doc_b.geometry.bodies[0].id.clone();
    let face_a = part_a.geometry.faces[0].id.clone();
    let face_b = doc_b.geometry.faces[0].id.clone();

    part_a.geometry.points.append(&mut doc_b.geometry.points);
    part_a.geometry.curves.append(&mut doc_b.geometry.curves);
    part_a
        .geometry
        .surfaces
        .append(&mut doc_b.geometry.surfaces);
    part_a.geometry.pcurves.append(&mut doc_b.geometry.pcurves);
    part_a
        .geometry
        .vertices
        .append(&mut doc_b.geometry.vertices);
    part_a.geometry.edges.append(&mut doc_b.geometry.edges);
    part_a.geometry.coedges.append(&mut doc_b.geometry.coedges);
    part_a.geometry.loops.append(&mut doc_b.geometry.loops);
    part_a.geometry.faces.append(&mut doc_b.geometry.faces);
    part_a.geometry.shells.append(&mut doc_b.geometry.shells);
    part_a.geometry.regions.append(&mut doc_b.geometry.regions);
    part_a.geometry.bodies.append(&mut doc_b.geometry.bodies);

    let occ_a = cadmpeg_ir::ids::OccurrenceId::mint("test:asm:occ#a").expect("occ A");
    let occ_b = cadmpeg_ir::ids::OccurrenceId::mint("test:asm:occ#b").expect("occ B");
    let mut def_a =
        ProductDefinition::new(def_a_id.clone(), cadmpeg_ir::products::Storage::Embedded);
    def_a.kind = Some(ProductDefinitionKind::Part);
    def_a.part_number = Some("PART-A".to_owned());
    def_a.bodies = vec![body_a];
    def_a.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Uniform(deviations(0.1))),
        ..GeneralTolerance::new()
    });
    let mut def_b =
        ProductDefinition::new(def_b_id.clone(), cadmpeg_ir::products::Storage::Embedded);
    def_b.kind = Some(ProductDefinitionKind::Part);
    def_b.part_number = Some("PART-B".to_owned());
    def_b.bodies = vec![body_b];
    def_b.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Uniform(deviations(0.5))),
        ..GeneralTolerance::new()
    });
    let mut asm =
        ProductDefinition::root(asm_id, cadmpeg_ir::provenance::ExternalDocument::default());
    asm.kind = Some(ProductDefinitionKind::Assembly);
    asm.part_number = Some("ASM".to_owned());
    asm.occurrences = vec![occ_a.clone(), occ_b.clone()];
    part_a.model.product_definitions = vec![asm, def_a, def_b];
    part_a.model.occurrences = vec![
        Occurrence::new(occ_a, def_a_id, Some(Transform::identity())),
        Occurrence::new(
            occ_b,
            def_b_id,
            Transform::affine([
                [1.0, 0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]),
        ),
    ];
    part_a.finalize();
    (part_a, face_a, face_b)
}

#[test]
fn ap242_angular_general_tolerance_round_trips() {
    let angle = std::f64::consts::FRAC_PI_2;
    let half = 0.5_f64.to_radians();
    let mut uniform_ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    uniform_ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.is_root())
        .expect("root")
        .general_tolerance = Some(GeneralTolerance {
        angular: Some(AngularGeneral::Uniform(deviations(half))),
        ..GeneralTolerance::new()
    });
    let face = uniform_ir.geometry.faces[0].id.clone();
    let mut dim = PmiDimension::new(PmiDimensionKind::AngularSize);
    dim.nominal = Some(Dimension::Literal(
        PmiValue::new(angle, PmiQuantity::Angle).expect("finite angle"),
    ));
    dim.angle_selection = Some(AngleSelection::Small);
    dim.tolerance = Some(Tolerance::General);
    let mut ann = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#angle-uniform").expect("id"),
        vec![PmiTarget::Face { face }.into()],
        PmiDefinition::Dimension(dim),
    );
    ann.name = Some("angle_uniform".to_owned());
    uniform_ir.model.pmi.push(ann);

    let (text, report) = written_step(&uniform_ir, StepSchema::Ap242Edition3);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "general_tolerance.dropped"),
        "{:?}",
        report.losses
    );
    let back = decode_source(text);
    let back_ir = back.ir();
    assert_valid(back_ir);
    let def = back_ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.general_tolerance.is_some())
        .expect("angular definition");
    assert_eq!(
        def.general_tolerance
            .as_ref()
            .and_then(|g| g.angular.as_ref()),
        Some(&AngularGeneral::Uniform(deviations(half)))
    );
    assert_eq!(
        find_dim(back_ir, "angle_uniform").tolerance,
        Some(Tolerance::General)
    );
    approx_limits(
        effective_limits(back_ir, def.id.as_str(), find_dim(back_ir, "angle_uniform")),
        (angle - half, angle + half),
    );
}

#[test]
fn two_part_assembly_keeps_distinct_general_tolerance_defaults_per_part() {
    let (mut part_a, face_a, face_b) = two_part_assembly();
    part_a.model.pmi.push(width_dimension(
        "test:asm:pmi#width-a",
        "width_a",
        face_a,
        12.5,
        Some(Tolerance::General),
        None,
    ));
    part_a.model.pmi.push(width_dimension(
        "test:asm:pmi#width-b",
        "width_b",
        face_b,
        12.5,
        Some(Tolerance::General),
        None,
    ));

    let (text, report) = written_step(&part_a, StepSchema::Ap242Edition3);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "general_tolerance.dropped"),
        "{:?}",
        report.losses
    );

    let back = decode_source(text);
    let back_ir = back.ir();
    assert_valid(back_ir);
    let back_a = back_ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.part_number.as_deref() == Some("PART-A"))
        .expect("PART-A");
    let back_b = back_ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.part_number.as_deref() == Some("PART-B"))
        .expect("PART-B");
    approx_limits(
        effective_limits(back_ir, back_a.id.as_str(), find_dim(back_ir, "width_a")),
        (12.4, 12.6),
    );
    approx_limits(
        effective_limits(back_ir, back_b.id.as_str(), find_dim(back_ir, "width_b")),
        (12.0, 13.0),
    );
}

#[test]
fn ap242_edition1_flattens_resolved_limits_and_reports_inheritance_loss() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    let definition_id = {
        let definition = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.is_root())
            .expect("root definition");
        definition.general_tolerance = Some(GeneralTolerance {
            linear: Some(LinearGeneral::Uniform(deviations(0.1))),
            ..GeneralTolerance::new()
        });
        definition.id.as_str().to_owned()
    };
    let face0 = ir.geometry.faces[0].id.clone();
    let face1 = ir.geometry.faces[1].id.clone();
    let annotation_id = "test:model:pmi#width";
    ir.model.pmi.push(width_dimension(
        annotation_id,
        "width",
        face0,
        12.5,
        Some(Tolerance::General),
        None,
    ));
    ir.model.pmi.push(width_dimension(
        "test:model:pmi#unspecified",
        "unspecified",
        face1,
        12.5,
        None,
        None,
    ));

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition1);
    let dropped: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "general_tolerance.dropped")
        .collect();
    let [loss] = dropped.as_slice() else {
        panic!("one general-tolerance loss: {dropped:?}");
    };
    assert_eq!(loss.code.namespace(), "export");
    assert_eq!(loss.severity, Severity::Warning);
    assert!(
        names(loss.message.as_str(), annotation_id),
        "{}",
        loss.message
    );
    assert!(
        names(loss.message.as_str(), &definition_id),
        "{}",
        loss.message
    );
    assert_eq!(text.matches("PLUS_MINUS_TOLERANCE(").count(), 1, "{text}");

    let back = decode_source(text);
    let back_ir = back.ir();
    assert_valid(back_ir);
    assert_eq!(
        find_dim(back_ir, "width").tolerance,
        Some(Tolerance::Deviations(deviations(0.1)))
    );
    assert_eq!(find_dim(back_ir, "unspecified").tolerance, None);
}

#[test]
fn fail_closed_on_missing_table_unsupported_range_and_ambiguous_rules() {
    // 1. Missing table: no default invented, loss names annotation and definition.
    let mut missing = cadmpeg_ir::examples::unit_cube().expect("cube");
    let def_id = missing
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root")
        .id
        .as_str()
        .to_owned();
    let face = missing.geometry.faces[0].id.clone();
    let ann_id = "test:model:pmi#missing";
    missing.model.pmi.push(width_dimension(
        ann_id,
        "missing",
        face,
        12.5,
        Some(Tolerance::General),
        None,
    ));
    let (text, report) = written_step(&missing, StepSchema::Ap242Edition3);
    let dropped: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "general_tolerance.dropped")
        .collect();
    let [loss] = dropped.as_slice() else {
        panic!("expected one dropped loss: {dropped:?}");
    };
    assert!(names(loss.message.as_str(), ann_id), "{}", loss.message);
    assert!(names(loss.message.as_str(), &def_id), "{}", loss.message);
    assert!(!text.contains("PLUS_MINUS_TOLERANCE("), "{text}");
    let back = decode_source(text);
    assert_eq!(find_dim(back.ir(), "missing").tolerance, None);

    // 2. Unsupported ISO 2768 nominal range (0.2 mm <= 0.5 mm).
    let mut out_of_range = cadmpeg_ir::examples::unit_cube().expect("cube");
    let def_id = {
        let def = out_of_range
            .model
            .product_definitions
            .iter_mut()
            .find(|def| def.is_root())
            .expect("root");
        def.general_tolerance = Some(GeneralTolerance {
            linear: Some(LinearGeneral::Iso2768(LinearGeneralClass::Medium)),
            ..GeneralTolerance::new()
        });
        def.id.as_str().to_owned()
    };
    let face = out_of_range.geometry.faces[0].id.clone();
    let ann_id = "test:model:pmi#tiny";
    out_of_range.model.pmi.push(width_dimension(
        ann_id,
        "tiny",
        face,
        0.2,
        Some(Tolerance::General),
        None,
    ));
    let (text, report) = written_step(&out_of_range, StepSchema::Ap242Edition3);
    let dropped: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "general_tolerance.dropped")
        .collect();
    let [loss] = dropped.as_slice() else {
        panic!("expected one dropped loss: {dropped:?}");
    };
    assert!(names(loss.message.as_str(), ann_id), "{}", loss.message);
    assert!(names(loss.message.as_str(), &def_id), "{}", loss.message);
    assert!(!text.contains("PLUS_MINUS_TOLERANCE("), "{text}");
    let back = decode_source(text);
    assert_eq!(find_dim(back.ir(), "tiny").tolerance, None);

    // 3. Ambiguous duplicate general-tolerance properties on one part when reading.
    let mut dup_ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    dup_ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.is_root())
        .expect("root")
        .general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Uniform(deviations(0.1))),
        ..GeneralTolerance::new()
    });
    let face = dup_ir.geometry.faces[0].id.clone();
    dup_ir.model.pmi.push(width_dimension(
        "test:model:pmi#ambiguous",
        "ambiguous",
        face,
        12.5,
        Some(Tolerance::General),
        None,
    ));
    let (text, _) = written_step(&dup_ir, StepSchema::Ap242Edition3);
    let shape_line = text
        .lines()
        .find(|line| line.contains("PROPERTY_DEFINITION('general tolerance','',"))
        .expect("general tolerance property line")
        .to_owned();
    let shape_ref = shape_line
        .split(',')
        .nth(2)
        .expect("shape ref")
        .trim()
        .trim_end_matches(");");
    let max_id = text
        .lines()
        .filter_map(|line| {
            line.strip_prefix('#')?
                .split('=')
                .next()?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .max()
        .expect("max id");
    let end = text.rfind("ENDSEC;").expect("DATA ENDSEC");
    let mut dup_text = text;
    dup_text.insert_str(
        end,
        &format!(
            "#{}=PROPERTY_DEFINITION('general tolerance','',{shape_ref});\n",
            max_id + 1
        ),
    );
    let decoded = decode_source(dup_text);
    assert!(
        decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .all(|def| def.general_tolerance.is_none()),
        "conflicting general tolerance must fail closed"
    );
    assert_eq!(find_dim(decoded.ir(), "ambiguous").tolerance, None);
    let dup_def_id = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("decoded root definition")
        .id
        .as_str();
    let dup_dim_id = decoded
        .ir()
        .model
        .pmi
        .iter()
        .find(|ann| ann.name.as_deref() == Some("ambiguous"))
        .expect("decoded ambiguous dimension")
        .id
        .as_str();
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::DecodeWarning.kind()
                && loss.severity == Severity::Warning
                && names(loss.message.as_str(), dup_def_id)
                && !names(loss.message.as_str(), dup_dim_id)
        }),
        "{:?}",
        decoded.report().losses
    );
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::DecodeWarning.kind()
                && loss.severity == Severity::Warning
                && names(loss.message.as_str(), dup_dim_id)
                && names(loss.message.as_str(), dup_def_id)
        }),
        "{:?}",
        decoded.report().losses
    );

    // 4. Ambiguous scope on write: dimension targeting two distinct parts.
    let (mut asm, face_a, face_b) = two_part_assembly();
    let mut dim = PmiDimension::new(PmiDimensionKind::Size);
    dim.nominal = Some(Dimension::Literal(
        PmiValue::new(12.5, PmiQuantity::Length).expect("finite nominal"),
    ));
    dim.tolerance = Some(Tolerance::General);
    let ann_id = "test:asm:pmi#cross-part";
    let mut ann = PmiAnnotation::new(
        PmiId::mint(ann_id).expect("id"),
        vec![
            PmiTarget::Face { face: face_a }.into(),
            PmiTarget::Face { face: face_b }.into(),
        ],
        PmiDefinition::Dimension(dim),
    );
    ann.name = Some("cross_part".to_owned());
    asm.model.pmi.push(ann);
    let (text, report) = written_step(&asm, StepSchema::Ap242Edition3);
    assert!(
        !text.contains("PLUS_MINUS_TOLERANCE("),
        "cross-part dimension must not invent a tolerance"
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == StepLossCode::PmiAnnotationNotWritten.kind()
                && loss.message.contains(ann_id)
        }),
        "expected cross-part dimension loss: {:?}",
        report.losses
    );
}

/// Whether `message` names `id` as a whole token (§3.2).
fn names(message: &str, id: &str) -> bool {
    message
        .split(|character: char| character.is_whitespace() || matches!(character, ',' | ';'))
        .any(|token| token == id)
}

// SPDX-License-Identifier: Apache-2.0
//! Tests for AP242 Domain Model edition-accurate PMI export, offline schema
//! and content-model validation, namespace-qualified `xsi:type` resolution, and
//! Schematron rule preservation for duplicate pattern IDs (issue #5815).

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::num::NonZeroU32;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{DeviationPair, Tolerance};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{FaceId, OccurrenceId, PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use super::schema::{
    validate_content_model, validate_schematron, ContentModelMode, OfflineSchemaResolver,
    ValidationStatus, COMMON_ED2_SCHEMA_LOCATION, DM_ED5_SCHEMATRON_TOTAL_PATTERNS,
};
use super::tests::{plate_with_bore_p21, zip_of, DM_ED5_NS};
use crate::codec::StepCodec;
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::options::{Ap242XmlSchemaVersion, StepWriteOptions, StepXmlWriteOptions};

fn read_zip_members(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP package");
    let mut map = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("zip entry");
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read zip entry");
        map.insert(entry.name().expect("entry name").into_owned(), data);
    }
    map
}

/// Builds a fresh CADIR document with `source = None` containing one part
/// placed twice, an 8 +/- 0.05 mm bore diameter on the cylinder face, a 0.15 mm
/// position control on that bore face, and ordered datums A, B, C on planes.
fn build_sourceless_cadir() -> CadIr {
    let p21 = plate_with_bore_p21()
        .replace("'PLATE-1'", "'P'")
        .replace("'2;1'", "'4;2'")
        .replace("(25.,10.,", "(24.,10.,")
        .replace("(15.,10.,", "(16.,10.,")
        .replace(",5.);", ",4.);")
        .replace(",5.);\n", ",4.);\n");

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(p21.as_bytes()), &DecodeOptions::default())
        .expect("decode synthetic plate geometry");
    let src_ir = decoded.ir();

    // Find the r=4.0 mm bore cylinder face and three distinct planar faces.
    let mut bore_face: Option<FaceId> = None;
    let mut plane_faces: Vec<FaceId> = Vec::new();
    for face in &src_ir.geometry.faces {
        let Some(surf) = src_ir
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == face.surface)
        else {
            continue;
        };
        match &surf.geometry {
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(c))
                if (c.radius().get() - 4.0).abs() < 1e-6 =>
            {
                bore_face = Some(face.id.clone());
            }
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                if plane_faces.len() < 3 =>
            {
                plane_faces.push(face.id.clone());
            }
            _ => {}
        }
    }
    let bore_face = bore_face.expect("r=4 mm bore cylinder face");
    assert_eq!(
        plane_faces.len(),
        3,
        "need three distinct planar datum faces"
    );

    let mut ir = CadIr::empty();
    ir.source = None;
    ir.tolerances = src_ir.tolerances;
    ir.geometry = src_ir.geometry.clone();

    let part_id: ProductDefinitionId = "test:product:definition#plate-p".try_into().unwrap();
    let assy_id: ProductDefinitionId = "test:product:definition#assy-1".try_into().unwrap();
    let mut part_def = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part_def.kind = Some(ProductDefinitionKind::Part);
    part_def.part_number = Some("P".to_owned());
    part_def.source_name = Some("Plate P".to_owned());
    part_def.bodies = src_ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .collect();

    let occ1_id: OccurrenceId = "test:product:occurrence#use-1".try_into().unwrap();
    let occ2_id: OccurrenceId = "test:product:occurrence#use-2".try_into().unwrap();
    let mut occ1 = Occurrence::new(
        occ1_id.clone(),
        part_id.clone(),
        Some(Transform::identity()),
    );
    occ1.name = Some("plate.1".to_owned());
    let mut occ2 = Occurrence::new(
        occ2_id.clone(),
        part_id,
        Transform::affine([
            [1.0, 0.0, 0.0, 65.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]),
    );
    occ2.name = Some("plate.2".to_owned());

    let mut assy_def = ProductDefinition::root(assy_id, ExternalDocument::default());
    assy_def.kind = Some(ProductDefinitionKind::Assembly);
    assy_def.part_number = Some("ASSY-1".to_owned());
    assy_def.source_name = Some("Plate Assembly".to_owned());
    assy_def.occurrences = vec![occ1_id, occ2_id];

    ir.model.product_definitions.push(assy_def);
    ir.model.product_definitions.push(part_def);
    ir.model.occurrences.push(occ1);
    ir.model.occurrences.push(occ2);

    // Ordered datums A, B, C.
    let dat_a_id: PmiId = "test:model:pmi#dat-a".try_into().unwrap();
    let dat_b_id: PmiId = "test:model:pmi#dat-b".try_into().unwrap();
    let dat_c_id: PmiId = "test:model:pmi#dat-c".try_into().unwrap();
    for (id, label, face) in [
        (&dat_a_id, "A", &plane_faces[0]),
        (&dat_b_id, "B", &plane_faces[1]),
        (&dat_c_id, "C", &plane_faces[2]),
    ] {
        ir.model.pmi.push(PmiAnnotation::new(
            id.clone(),
            vec![InstanceTarget::new(PmiTarget::Face { face: face.clone() })],
            PmiDefinition::Datum {
                identification: NonBlankString::new(label),
            },
        ));
    }

    let ds_id: PmiId = "test:model:pmi#ds-abc".try_into().unwrap();
    ir.model.pmi.push(PmiAnnotation::new(
        ds_id.clone(),
        Vec::new(),
        PmiDefinition::DatumSystem {
            references: vec![
                DatumReference::new(dat_a_id, NonZeroU32::new(1).unwrap()),
                DatumReference::new(dat_b_id, NonZeroU32::new(2).unwrap()),
                DatumReference::new(dat_c_id, NonZeroU32::new(3).unwrap()),
            ],
        },
    ));

    // 8 +/- 0.05 mm bore diameter.
    let mut dim = PmiDimension::new(PmiDimensionKind::Diameter);
    dim.nominal = PmiValue::new(8.0, PmiQuantity::Length).map(Dimension::Literal);
    let DeviationPair::Ordered(devs) = DeviationPair::new(
        FiniteReal::new(-0.05).unwrap(),
        FiniteReal::new(0.05).unwrap(),
    ) else {
        panic!("expected ordered deviations");
    };
    dim.tolerance = Some(Tolerance::Deviations(devs));
    let dim_id: PmiId = "test:model:pmi#dim-bore".try_into().unwrap();
    let mut dim_ann = PmiAnnotation::new(
        dim_id,
        vec![InstanceTarget::new(PmiTarget::Face {
            face: bore_face.clone(),
        })],
        PmiDefinition::Dimension(dim),
    );
    dim_ann.name = Some("Bore Diameter".to_owned());
    ir.model.pmi.push(dim_ann);

    // 0.15 mm position tolerance referencing datum system A|B|C.
    let pos_id: PmiId = "test:model:pmi#gt-pos".try_into().unwrap();
    let mut pos_ann = PmiAnnotation::new(
        pos_id,
        vec![InstanceTarget::new(PmiTarget::Face { face: bore_face })],
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Position,
            magnitude: PmiValue::new(0.15, PmiQuantity::Length).and_then(PmiMagnitude::new),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system: Some(ds_id),
            modifiers: Vec::new(),
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: vec![ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular)],
        },
    );
    pos_ann.name = Some("Bore Position".to_owned());
    ir.model.pmi.push(pos_ann);

    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.occurrences.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.pmi.sort_by(|a, b| a.id.cmp(&b.id));

    let validation = validate_neutral(&ir).expect("validate sourceless ir");
    assert_eq!(
        validation.error_count(),
        0,
        "sourceless ir validation errors: {validation:#?}"
    );
    ir
}

fn note_value<'a>(notes: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    notes.iter().find_map(|note| {
        note.split(';')
            .map(str::trim)
            .find_map(|part| part.strip_prefix(&prefix))
    })
}

fn extract_root_xml(zip_bytes: &[u8]) -> (String, Vec<u8>, BTreeMap<String, Vec<u8>>) {
    let members = read_zip_members(zip_bytes);
    let stpa = std::str::from_utf8(&members["stpa.ini"]).expect("utf8 stpa.ini");
    let root_name = stpa
        .lines()
        .find_map(|l| l.trim().strip_prefix("Names = "))
        .map(|s| s.trim_matches('"').to_owned())
        .expect("root XML name in stpa.ini");
    let xml = members[&root_name].clone();
    (root_name, xml, members)
}

#[test]
fn issue_5815_matrix_ed2_ed3_ed5_and_bo_model_loss_control() {
    let ir = build_sourceless_cadir();
    assert!(
        ir.source.is_none(),
        "must write from CADIR without source bytes"
    );
    let resolver = OfflineSchemaResolver::new_pinned();
    let resolver_no_common = resolver
        .clone()
        .without_resource(COMMON_ED2_SCHEMA_LOCATION);

    let cases = [
        (
            "step:ap242-domain-model-xml",
            Ap242XmlSchemaVersion::DomainModelEd1,
            "ap242-ed2",
            StepSchema::Ap214,
            false,
            true,
        ),
        (
            "step:ap242-domain-model-xml",
            Ap242XmlSchemaVersion::DomainModelEd3,
            "ap242-ed4",
            StepSchema::Ap242Edition2,
            false,
            true,
        ),
        (
            "step:ap242-domain-model-xml",
            Ap242XmlSchemaVersion::DomainModelEd5,
            "ap242-ed4",
            StepSchema::Ap242Edition3,
            true,
            false,
        ),
        (
            "step:ap242-bo-model-xml",
            Ap242XmlSchemaVersion::BoModelEd2,
            "ap242-ed1",
            StepSchema::Ap242Edition2,
            false,
            true,
        ),
    ];

    for (target_id, schema_ver, ap_label, part_schema, expects_pmi, expects_common_import) in cases
    {
        let writer = StepCodec {
            options: StepWriteOptions {
                product_name: "bore_plate".to_owned(),
                xml: StepXmlWriteOptions {
                    schema_version: Some(schema_ver),
                    application_protocol_edition: Some(ap_label.to_owned()),
                    part21_schema: Some(part_schema),
                    root_member_name: Some("root.stpx".to_owned()),
                    standalone_xml: false,
                },
                ..StepWriteOptions::default()
            },
        };

        // Lossless/strict request must fail at planning time before writing
        // whenever semantic PMI cannot legally travel in the chosen edition.
        if !expects_pmi {
            let strict = Strictness::default().with_code("step/pmi.annotation-not-written");
            let err = writer
                .plan(
                    EncodeInput::new(&ir, None)
                        .with_target(TargetRequest::Explicit(target_id))
                        .with_strictness(&strict),
                )
                .expect_err("strict/lossless request must fail before writing");
            assert!(
                matches!(err, EncodeError::StrictRejected(_)),
                "{}: expected StrictRejected, got {err:?}",
                schema_ver.version_id()
            );
        }

        // Permissive write produces output and records independent metadata.
        let plan = writer
            .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(target_id)))
            .expect("plan write");
        let mut zip_bytes = Vec::new();
        let report = plan.write_to(&mut zip_bytes).expect("write package");

        assert_eq!(
            note_value(&report.notes, "xml_schema_version"),
            Some(schema_ver.version_id())
        );
        assert_eq!(
            note_value(&report.notes, "xml_root_namespace"),
            Some(schema_ver.namespace())
        );
        assert!(note_value(&report.notes, "xml_schema_resource").is_some());
        assert_eq!(
            note_value(&report.notes, "application_protocol_edition"),
            Some(ap_label)
        );
        assert_eq!(
            note_value(&report.notes, "part21_schema"),
            Some(part_schema.descriptor().id.as_str())
        );
        let imports = note_value(&report.notes, "xml_schema_imports").expect("imports note");
        if expects_common_import {
            assert!(imports.contains(COMMON_ED2_SCHEMA_LOCATION));
            assert!(
                matches!(
                    validate_content_model(&[], schema_ver, &resolver_no_common, ContentModelMode::StrictXsd),
                    ValidationStatus::Unavailable { missing_dependencies, .. }
                        if missing_dependencies.iter().any(|d| d == COMMON_ED2_SCHEMA_LOCATION)
                ),
                "{}: missing common.xsd import must leave validation Unavailable",
                schema_ver.version_id()
            );
        } else {
            assert_eq!(imports, "none");
        }

        let (root_name, xml_bytes, members) = extract_root_xml(&zip_bytes);
        assert_eq!(root_name, "root.stpx");
        let part_text = std::str::from_utf8(&members["parts/P.stp"]).expect("utf8 part");
        assert!(part_text.contains(part_schema.file_schema()));

        let mode = if expects_pmi {
            ContentModelMode::WriterProfile
        } else {
            ContentModelMode::StrictXsd
        };
        let status = validate_content_model(&xml_bytes, schema_ver, &resolver, mode);
        assert_eq!(
            status,
            ValidationStatus::Valid,
            "{}: exported XML failed offline schema validation",
            schema_ver.version_id()
        );

        let redecoded = StepCodec::default()
            .decode(&mut Cursor::new(&zip_bytes), &DecodeOptions::default())
            .expect("redecode exported package");
        let rir = redecoded.ir();
        let part_def = rir
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("P"))
            .expect("plate P");
        let mut xs: Vec<f64> = rir
            .model
            .occurrences
            .iter()
            .filter(|o| o.prototype == part_def.id)
            .map(|o| o.transform.expect("transform").affine_rows()[0][3])
            .collect();
        xs.sort_by(f64::total_cmp);
        assert_eq!(xs.len(), 2, "{}", schema_ver.version_id());
        assert!((xs[0] - 0.0).abs() < 1e-9 && (xs[1] - 65.0).abs() < 1e-9);

        if expects_pmi {
            assert!(
                !report
                    .losses
                    .iter()
                    .any(|l| l.code == StepLossCode::PmiAnnotationNotWritten.kind()),
                "Ed.5 must emit semantic PMI without edition omission losses: {:?}",
                report.losses
            );
            let xml_str = std::str::from_utf8(&xml_bytes).unwrap();
            assert!(
                xml_str.contains("<GeometryType>circular_or_cylindrical_diameter</GeometryType>")
            );
            let sch = validate_schematron(&xml_bytes, schema_ver.namespace())
                .expect("schematron on exported Ed.5 XML");
            assert!(
                sch.findings.is_empty(),
                "exported Ed.5 XML failed Schematron checks: {:?}",
                sch.findings
            );
            assert_eq!(rir.model.pmi.len(), 6, "3 datums + DS + diam + pos");

            // Check bore diameter = 8.0 +/- 0.05 mm.
            let diam = rir
                .model
                .pmi
                .iter()
                .find_map(|a| match &a.definition {
                    PmiDefinition::Dimension(d) if d.dimension == PmiDimensionKind::Diameter => {
                        Some((a, d))
                    }
                    _ => None,
                })
                .expect("redecoded DiameterSize");
            let nom = diam.1.literal_nominal().expect("nominal").value.get();
            let devs = diam
                .1
                .tolerance
                .as_ref()
                .expect("tolerance")
                .deviations()
                .expect("deviations");
            assert!((nom - 8.0).abs() < 1e-9);
            assert!((devs.lower.get() + 0.05).abs() < 1e-9);
            assert!((devs.upper.get() - 0.05).abs() < 1e-9);

            // Check position control = 0.15 mm on same bore face and datum order A, B, C.
            let (pos_ann, mag, ds_id) = rir
                .model
                .pmi
                .iter()
                .find_map(|a| match &a.definition {
                    PmiDefinition::GeometricTolerance {
                        tolerance: GeometricToleranceKind::Position,
                        magnitude,
                        datum_system,
                        ..
                    } => Some((
                        a,
                        magnitude.unwrap().get().value.get(),
                        datum_system.as_ref().unwrap(),
                    )),
                    _ => None,
                })
                .expect("redecoded PositionTolerance");
            assert!((mag - 0.15).abs() < 1e-9);
            assert_eq!(pos_ann.targets.len(), 1);
            assert_eq!(pos_ann.targets[0].entity, diam.0.targets[0].entity);
            let ds_refs = rir
                .model
                .pmi
                .iter()
                .find_map(|a| match &a.definition {
                    PmiDefinition::DatumSystem { references } if &a.id == ds_id => Some(references),
                    _ => None,
                })
                .expect("redecoded DatumSystem");
            let order: Vec<(u32, String)> = ds_refs
                .iter()
                .map(|r| {
                    let label = rir
                        .model
                        .pmi
                        .iter()
                        .find_map(|a| match &a.definition {
                            PmiDefinition::Datum {
                                identification: Some(id),
                            } if a.id == r.datum => Some(id.as_str().to_owned()),
                            _ => None,
                        })
                        .expect("datum label");
                    (r.precedence.get(), label)
                })
                .collect();
            assert_eq!(
                order,
                vec![
                    (1, "A".to_owned()),
                    (2, "B".to_owned()),
                    (3, "C".to_owned()),
                ]
            );
        } else {
            // Every PMI record must be explicitly accounted for by ID and edition.
            let pmi_losses: Vec<_> = report
                .losses
                .iter()
                .filter(|l| l.code == StepLossCode::PmiAnnotationNotWritten.kind())
                .collect();
            assert_eq!(
                pmi_losses.len(),
                ir.model.pmi.len(),
                "{}: expected one PmiAnnotationNotWritten loss per PMI record: {pmi_losses:?}",
                schema_ver.version_id()
            );
            for ann in &ir.model.pmi {
                assert!(
                    pmi_losses
                        .iter()
                        .any(|l| l.message.contains(ann.id.as_str())),
                    "{}: missing per-record loss for {}",
                    schema_ver.version_id(),
                    ann.id
                );
            }
            assert!(
                rir.model.pmi.is_empty(),
                "{}: reduced output must contain no illegal semantic PMI",
                schema_ver.version_id()
            );
            if schema_ver.is_domain_model() {
                assert!(
                    pmi_losses
                        .iter()
                        .all(|l| l.message.contains(schema_ver.version_id())),
                    "{}: Domain Model edition omission loss must name edition",
                    schema_ver.version_id()
                );
            }
        }
    }
}

#[test]
fn issue_5815_ed5_missing_geometry_type_rejected() {
    let resolver = OfflineSchemaResolver::new_pinned();
    let valid_ed5_xsd_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header>
    <Name>diam_ed5.stpx</Name>
    <TimeStamp>2026-12-01T00:00:00Z</TimeStamp>
  </Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <Unit uid="u-mm">
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <GeometricDimension uid="dim-bore" xsi:type="n0:DiameterSize">
      <Auxiliary>false</Auxiliary>
      <DimensionValue xsi:type="n0:NumericalValue">
        <Unit uidRef="u-mm"/>
        <ValueComponent>8.0</ValueComponent>
      </DimensionValue>
      <Id id="D1"/>
      <TheoreticalExact>false</TheoreticalExact>
      <TolerancePrinciple>default</TolerancePrinciple>
      <IsAppliedTo uidRef="u-mm"/>
      <GeometryType>circular_or_cylindrical_diameter</GeometryType>
    </GeometricDimension>
  </DataContainer>
</n0:Uos>"#
    );

    assert_eq!(
        validate_content_model(
            valid_ed5_xsd_xml.as_bytes(),
            Ap242XmlSchemaVersion::DomainModelEd5,
            &resolver,
            ContentModelMode::StrictXsd
        ),
        ValidationStatus::Valid
    );

    let missing_gt = valid_ed5_xsd_xml.replace(
        "<GeometryType>circular_or_cylindrical_diameter</GeometryType>",
        "",
    );
    let status = validate_content_model(
        missing_gt.as_bytes(),
        Ap242XmlSchemaVersion::DomainModelEd5,
        &resolver,
        ContentModelMode::StrictXsd,
    );
    match status {
        ValidationStatus::Invalid(errors) => {
            assert!(
                errors.iter().any(|e| {
                    e.uid.as_deref() == Some("dim-bore") && e.message.contains("GeometryType")
                }),
                "expected GeometryType error on dim-bore, got {errors:?}"
            );
        }
        other => panic!("expected Invalid status when GeometryType removed, got {other:?}"),
    }

    // Also verify removing GeometryType from writer output fails validation.
    let ir = build_sourceless_cadir();
    let writer = StepCodec {
        options: StepWriteOptions {
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::DomainModelEd5),
                root_member_name: Some("root.stpx".to_owned()),
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(&ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan ed5");
    let mut zip_bytes = Vec::new();
    plan.write_to(&mut zip_bytes).expect("write ed5");
    let (_, xml_bytes, _) = extract_root_xml(&zip_bytes);
    let xml_str = std::str::from_utf8(&xml_bytes).expect("utf8 xml");
    let stripped = xml_str.replace(
        "<GeometryType>circular_or_cylindrical_diameter</GeometryType>",
        "",
    );
    assert_ne!(stripped, xml_str, "writer must have emitted GeometryType");
    match validate_content_model(
        stripped.as_bytes(),
        Ap242XmlSchemaVersion::DomainModelEd5,
        &resolver,
        ContentModelMode::WriterProfile,
    ) {
        ValidationStatus::Invalid(errors) => {
            assert!(errors
                .iter()
                .any(|e| e.element == "DiameterSize" && e.message.contains("GeometryType")));
        }
        other => panic!("expected Invalid status on stripped writer output, got {other:?}"),
    }
}

#[test]
fn issue_5815_xsi_type_prefix_rename_and_foreign_namespace_isolation() {
    let ir = build_sourceless_cadir();
    let writer = StepCodec {
        options: StepWriteOptions {
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::DomainModelEd5),
                root_member_name: Some("root.stpx".to_owned()),
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(&ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan ed5");
    let mut zip_bytes = Vec::new();
    plan.write_to(&mut zip_bytes).expect("write ed5");
    let (_, orig_xml, members) = extract_root_xml(&zip_bytes);
    let orig_str = std::str::from_utf8(&orig_xml).expect("utf8 xml");
    let resolver = OfflineSchemaResolver::new_pinned();

    let repack = |xml: &str| {
        zip_of(&[
            ("stpa.ini", &members["stpa.ini"]),
            ("root.stpx", xml.as_bytes()),
            ("parts/P.stp", &members["parts/P.stp"]),
        ])
    };

    // 1. Rename prefix on DataContainer while preserving binding to DM_ED5_NS.
    let renamed = orig_str.replace(
        r#"<DataContainer xsi:type="n0:AP242DataContainer">"#,
        &format!(r#"<DataContainer xmlns:dm="{DM_ED5_NS}" xsi:type="dm:AP242DataContainer">"#),
    );
    assert_ne!(renamed, orig_str);
    assert_eq!(
        validate_content_model(
            renamed.as_bytes(),
            Ap242XmlSchemaVersion::DomainModelEd5,
            &resolver,
            ContentModelMode::WriterProfile
        ),
        ValidationStatus::Valid
    );
    let renamed_pkg = repack(&renamed);
    let decoded_renamed = StepCodec::default()
        .decode(&mut Cursor::new(&renamed_pkg), &DecodeOptions::default())
        .expect("decode renamed prefix");
    let r_ir = decoded_renamed.ir();
    assert_eq!(
        r_ir.model.occurrences.len(),
        2,
        "both placements must survive"
    );
    assert_eq!(r_ir.model.pmi.len(), 6, "all PMI must survive");
    assert!(
        !decoded_renamed
            .report()
            .losses
            .iter()
            .any(|l| l.message.contains("foreign or unbound xsi:type")),
        "valid renamed prefix must not report foreign type diagnostic"
    );

    // 2. Bind ONLY the DataContainer xsi:type prefix to a foreign namespace while
    //    keeping the root <n0:Uos> namespace unchanged.
    let foreign = orig_str.replace(
        r#"<DataContainer xsi:type="n0:AP242DataContainer">"#,
        r#"<DataContainer xmlns:dm="urn:example:other" xsi:type="dm:AP242DataContainer">"#,
    );
    assert!(foreign.contains(&format!(r#"xmlns:n0="{DM_ED5_NS}""#)));
    assert!(matches!(
        validate_content_model(
            foreign.as_bytes(),
            Ap242XmlSchemaVersion::DomainModelEd5,
            &resolver,
            ContentModelMode::WriterProfile
        ),
        ValidationStatus::Invalid(errors)
            if errors.iter().any(|e| e.message.contains("urn:example:other"))
    ));
    let foreign_pkg = repack(&foreign);
    let inspected_foreign = StepCodec::default()
        .inspect(&mut Cursor::new(&foreign_pkg), &InspectOptions::default())
        .expect("inspect foreign prefix");
    assert!(
        inspected_foreign.losses.iter().any(|l| {
            l.code == StepLossCode::OpaqueRecordPreserved.kind()
                && l.message.contains("urn:example:other")
        }),
        "inspect must diagnose foreign namespace prefix: {:?}",
        inspected_foreign.losses
    );
    let decoded_foreign = StepCodec::default()
        .decode(&mut Cursor::new(&foreign_pkg), &DecodeOptions::default())
        .expect("decode foreign prefix");
    assert!(
        decoded_foreign.ir().model.occurrences.is_empty(),
        "foreign DataContainer must not be decoded as AP242"
    );
    assert!(
        decoded_foreign.ir().model.pmi.is_empty(),
        "foreign DataContainer PMI must not be decoded as AP242"
    );
    assert!(
        decoded_foreign.report().losses.iter().any(|l| {
            l.code == StepLossCode::OpaqueRecordPreserved.kind()
                && l.message.contains("urn:example:other")
        }),
        "decode must diagnose foreign namespace prefix: {:?}",
        decoded_foreign.report().losses
    );

    // 3. Unbound prefix on DataContainer xsi:type must also be isolated.
    let unbound = orig_str.replace(
        r#"<DataContainer xsi:type="n0:AP242DataContainer">"#,
        r#"<DataContainer xsi:type="ghost:AP242DataContainer">"#,
    );
    let unbound_pkg = repack(&unbound);
    let decoded_unbound = StepCodec::default()
        .decode(&mut Cursor::new(&unbound_pkg), &DecodeOptions::default())
        .expect("decode unbound prefix");
    assert!(decoded_unbound.ir().model.occurrences.is_empty());
    assert!(decoded_unbound.ir().model.pmi.is_empty());
    assert!(decoded_unbound.report().losses.iter().any(|l| {
        l.code == StepLossCode::OpaqueRecordPreserved.kind()
            && l.message.contains("ghost:AP242DataContainer")
    }));

    // 4. Foreign-namespaced xsi:type on a PMI element inside a valid container
    //    must be isolated with an explicit diagnostic.
    let foreign_pmi_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header><Name>foreign_pmi.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <GeometricDimension uid="dim-foreign" xmlns:other="urn:example:other" xsi:type="other:DiameterSize"/>
  </DataContainer>
</n0:Uos>"#
    );
    let decoded_fpmi = StepCodec::default()
        .decode(
            &mut Cursor::new(foreign_pmi_xml.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode foreign PMI xsi:type");
    assert!(decoded_fpmi.ir().model.pmi.is_empty());
    assert!(
        decoded_fpmi.report().losses.iter().any(|l| {
            l.code == StepLossCode::OpaqueRecordPreserved.kind()
                && l.message.contains("dim-foreign")
                && l.message.contains("urn:example:other")
        }),
        "foreign PMI xsi:type must emit OpaqueRecordPreserved diagnostic: {:?}",
        decoded_fpmi.report().losses
    );
}

#[test]
fn issue_5815_schematron_duplicate_rule_id_patterns_1339_and_1344() {
    let make_xml = |rel1_inner: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header><Name>nauo_sch.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <Unit uid="u-len">
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <Part uid="p-assy">
      <Id id="ASSY"/>
      <Versions>
        <PartVersion uid="pv-assy">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-assy" xsi:type="n0:AssemblyDefinition">
              <Id id="design"/>
              <ViewOccurrenceRelationship uid="nauo-1" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="use.1"/>
                <Related uidRef="occ-p"/>
                <RelationType>{rel1_inner}</RelationType>
              </ViewOccurrenceRelationship>
              <ViewOccurrenceRelationship uid="nauo-2" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="use.2"/>
                <Related uidRef="occ-p"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
              </ViewOccurrenceRelationship>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <Part uid="p-child">
      <Id id="P"/>
      <Versions>
        <PartVersion uid="pv-child">
          <Id id="A"/>
          <Views>
            <PartView uid="pvv-child">
              <Id id="design"/>
              <Occurrence uid="occ-p" xsi:type="n0:SingleOccurrence"><Id id="P.1"/></Occurrence>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
  </DataContainer>
</n0:Uos>"#
        )
    };

    let valid_xml = make_xml("<ClassString>next assembly occurrence</ClassString>");
    let baseline =
        validate_schematron(valid_xml.as_bytes(), DM_ED5_NS).expect("schematron baseline");
    assert!(
        baseline.findings.is_empty(),
        "baseline findings: {:?}",
        baseline.findings
    );
    let dup_rules: Vec<_> = baseline
        .evaluated_rules
        .iter()
        .filter(|r| r.rule_id == "NextAssemblyOccurrenceUsage_RelationType")
        .collect();
    assert_eq!(
        dup_rules.len(),
        2,
        "both patterns sharing NextAssemblyOccurrenceUsage_RelationType must be tracked independently"
    );
    assert_eq!(dup_rules[0].pattern_index, 1339);
    assert_eq!(
        dup_rules[0].source_location,
        "DomainModel.sch#pattern[1339]"
    );
    assert_eq!(dup_rules[1].pattern_index, 1344);
    assert_eq!(
        dup_rules[1].source_location,
        "DomainModel.sch#pattern[1344]"
    );
    assert_ne!(dup_rules[0].context, dup_rules[1].context);
    assert_eq!(
        baseline.unevaluated.total_patterns,
        DM_ED5_SCHEMATRON_TOTAL_PATTERNS
    );
    assert_eq!(
        baseline.unevaluated.unevaluated_count,
        DM_ED5_SCHEMATRON_TOTAL_PATTERNS - baseline.evaluated_rules.len()
    );

    // Mutation (a): change nauo-1 ClassString to 'other' -> pattern 1339 fails
    // on nauo-1; pattern 1344 passes; nauo-2 unaffected.
    let bad_value_xml = make_xml("<ClassString>other</ClassString>");
    let report_val =
        validate_schematron(bad_value_xml.as_bytes(), DM_ED5_NS).expect("schematron value check");
    assert!(
        report_val
            .findings
            .iter()
            .any(|f| f.pattern_index == 1339 && f.usage_uid.as_deref() == Some("nauo-1")),
        "expected pattern 1339 finding on nauo-1: {:?}",
        report_val.findings
    );
    assert!(
        !report_val.findings.iter().any(|f| f.pattern_index == 1344),
        "ClassString 'other' still satisfies pattern 1344 type check: {:?}",
        report_val.findings
    );
    assert!(
        !report_val
            .findings
            .iter()
            .any(|f| f.usage_uid.as_deref() == Some("nauo-2")),
        "unaffected usage nauo-2 must have no findings"
    );

    // Mutation (b): independently replace ClassString with reference to length
    // unit -> pattern 1344 fails on nauo-1 (referenced object type assertion),
    // distinct from pattern 1339; nauo-2 unaffected.
    let bad_ref_xml = make_xml(r#"<Class uidRef="u-len"/>"#);
    let report_ref =
        validate_schematron(bad_ref_xml.as_bytes(), DM_ED5_NS).expect("schematron ref type check");
    let f1344: Vec<_> = report_ref
        .findings
        .iter()
        .filter(|f| f.pattern_index == 1344 && f.usage_uid.as_deref() == Some("nauo-1"))
        .collect();
    assert_eq!(
        f1344.len(),
        1,
        "expected pattern 1344 finding on nauo-1: {:?}",
        report_ref.findings
    );
    assert!(f1344[0].message.contains("u-len") && f1344[0].message.contains("Unit"));
    assert!(
        report_ref
            .findings
            .iter()
            .any(|f| f.pattern_index == 1339 && f.usage_uid.as_deref() == Some("nauo-1")),
        "pattern 1339 and 1344 results must both be preserved independently"
    );
    assert!(
        !report_ref
            .findings
            .iter()
            .any(|f| f.usage_uid.as_deref() == Some("nauo-2")),
        "unaffected usage nauo-2 must have no findings"
    );

    // Restoring original clears all findings.
    let restored = validate_schematron(valid_xml.as_bytes(), DM_ED5_NS).expect("restored check");
    assert!(restored.findings.is_empty());
}

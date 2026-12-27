// SPDX-License-Identifier: Apache-2.0
//! Tests for AP242 Domain Model XML (ISO/TS 10303-4442 Ed.5) semantic PMI
//! decoding and cross-file Part 21 target binding.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

use super::tests::{plate_with_bore_p21, sorted_occurrence_translations, zip_of, DM_ED5_NS};
use crate::codec::StepCodec;
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::test_support::exchange::written_step;

fn plate_with_bore_and_anchors_p21() -> String {
    let base = plate_with_bore_p21();
    let header_end = base.find("DATA;").expect("DATA section");
    let header = base[..header_end].replace("'2;1'", "'4;2'");
    let data = &base[header_end..];
    format!(
        "{header}ANCHOR;\n<bore_face>=#154;\n<datum_a>=#108;\n<datum_b>=#126;\n<datum_c>=#147;\n<bore_cyl>=#97;\nENDSEC;\n{data}"
    )
}

fn face_step_entity_of(target: &cadmpeg_ir::pmi::PmiTarget) -> Option<u64> {
    let cadmpeg_ir::pmi::PmiTarget::Face { face } = target else {
        return None;
    };
    let (_, after) = face.as_str().rsplit_once("face#")?;
    let digits = after.bytes().take_while(u8::is_ascii_digit).count();
    after[..digits].parse::<u64>().ok()
}

fn face_surface_is_bore_cylinder(
    ir: &cadmpeg_ir::CadIr,
    target: &cadmpeg_ir::pmi::PmiTarget,
) -> bool {
    let cadmpeg_ir::pmi::PmiTarget::Face { face } = target else {
        return false;
    };
    let Some(face_rec) = ir.geometry.faces.iter().find(|f| &f.id == face) else {
        return false;
    };
    let Some(surf) = ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == face_rec.surface)
    else {
        return false;
    };
    matches!(
        surf.geometry.solved(),
        Some(SolvedSurfaceGeometry::Cylinder(c)) if (c.radius().get() - 5.0).abs() < 1e-6
    )
}

fn face_surface_is_plane(ir: &cadmpeg_ir::CadIr, target: &cadmpeg_ir::pmi::PmiTarget) -> bool {
    let cadmpeg_ir::pmi::PmiTarget::Face { face } = target else {
        return false;
    };
    let Some(face_rec) = ir.geometry.faces.iter().find(|f| &f.id == face) else {
        return false;
    };
    let Some(surf) = ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == face_rec.surface)
    else {
        return false;
    };
    matches!(
        surf.geometry.solved(),
        Some(SolvedSurfaceGeometry::Plane(_))
    )
}

fn datum_order_of(
    ir: &cadmpeg_ir::CadIr,
    datum_system_id: &cadmpeg_ir::ids::PmiId,
) -> Vec<(u32, String)> {
    let ds = ir
        .model
        .pmi
        .iter()
        .find(|a| &a.id == datum_system_id)
        .expect("datum system annotation");
    let cadmpeg_ir::pmi::PmiDefinition::DatumSystem { references } = &ds.definition else {
        panic!("expected DatumSystem definition");
    };
    references
        .iter()
        .map(|r| {
            let datum = ir
                .model
                .pmi
                .iter()
                .find(|a| a.id == r.datum)
                .expect("datum annotation");
            let cadmpeg_ir::pmi::PmiDefinition::Datum { identification } = &datum.definition else {
                panic!("expected Datum definition");
            };
            (
                r.precedence.get(),
                identification
                    .as_ref()
                    .map(|s| s.as_str().to_owned())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

#[derive(Clone, Copy)]
struct PmiFixture<'a> {
    plate_path: &'a str,
    bore_target: &'a str,
    datum_order_xml: &'a str,
    unit_prefix: &'a str,
    unit_name: &'a str,
    nom: &'a str,
    plus_minus: &'a str,
    pos_mag: &'a str,
}

fn dm_ed5_plate_pmi_xml(f: PmiFixture<'_>) -> String {
    let PmiFixture {
        plate_path,
        bore_target,
        datum_order_xml,
        unit_prefix,
        unit_name,
        nom,
        plus_minus,
        pos_mag,
    } = f;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header>
    <Name>assembly.stpx</Name>
    <TimeStamp>2026-06-01T10:00:00Z</TimeStamp>
  </Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1">
      <DefaultUnit uidRef="u-len"/>
    </ExchangeContext>
    <Unit uid="u-len">
      <Kind><ClassString>SI system</ClassString></Kind>
      <Name><ClassString>{unit_name}</ClassString></Name>
      {unit_prefix}
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <File xsi:type="n0:DigitalFile" uid="df-plate">
      <Id id="plate.stp"/>
      <VersionId id="B"/>
      <FileLocations>
        <FileLocationIdentification uid="fli-plate">
          <ExternalId>PLATE-EXT</ExternalId>
          <SourceId>{plate_path}</SourceId>
          <SourceType>local</SourceType>
        </FileLocationIdentification>
      </FileLocations>
    </File>
    <RepresentationContext uid="rc-1" xsi:type="n0:GeometricCoordinateSpace">
      <Representations>
        <Representation uid="egm-plate" xsi:type="n0:ExternalGeometricModel">
          <Id id="plate.stp"/>
          <ExternalFile uidRef="df-plate"/>
        </Representation>
      </Representations>
      <DimensionCount>3</DimensionCount>
    </RepresentationContext>
    <Part uid="p-assy">
      <Id id="ASSY-1"/>
      <Name><CharacterString>Plate Assembly</CharacterString></Name>
      <PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-assy">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-assy" xsi:type="n0:AssemblyDefinition">
              <ViewOccurrenceRelationship uid="nauo-plate-1" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="plate.1"/>
                <Related uidRef="occ-plate"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <CartesianTransformation uid="ct-1">
                    <RotationMatrix>1 0 0 0 1 0 0 0 1</RotationMatrix>
                    <TranslationVector>0.0 0.0 0.0</TranslationVector>
                  </CartesianTransformation>
                </Placement>
              </ViewOccurrenceRelationship>
              <ViewOccurrenceRelationship uid="nauo-plate-2" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="plate.2"/>
                <Related uidRef="occ-plate"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <CartesianTransformation uid="ct-2">
                    <RotationMatrix>1 0 0 0 1 0 0 0 1</RotationMatrix>
                    <TranslationVector>{pos_x} 0.0 0.0</TranslationVector>
                  </CartesianTransformation>
                </Placement>
              </ViewOccurrenceRelationship>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <Part uid="p-plate">
      <Id id="PLATE-1"/>
      <Name><CharacterString>Plate</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-plate">
          <Id id="B"/>
          <Views>
            <PartView uid="pvv-plate">
              <Id id="design"/>
              <DefiningGeometry uidRef="egm-plate"/>
              <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-plate">
                <Id id="plate.1"/>
              </Occurrence>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <ShapeElement uid="se-bore">
      <Name><CharacterString>Bore</CharacterString></Name>
      <ExternalElementReference uid="eer-bore">
        <ExternalGeometricModel uidRef="egm-plate"/>
        <Anchor>{bore_target}</Anchor>
      </ExternalElementReference>
    </ShapeElement>
    <Datum uid="dat-a">
      <Identification>A</Identification>
    </Datum>
    <DatumFeature uid="df-a">
      <OfDatum uidRef="dat-a"/>
      <ExternalElementReference uid="eer-a">
        <ExternalFile uidRef="df-plate"/>
        <Anchor>datum_a</Anchor>
      </ExternalElementReference>
    </DatumFeature>
    <Datum uid="dat-b">
      <Identification>B</Identification>
    </Datum>
    <DatumFeature uid="df-b">
      <OfDatum uidRef="dat-b"/>
      <ExternalElementReference uid="eer-b">
        <ExternalFile uidRef="df-plate"/>
        <EntityLabel>#126</EntityLabel>
      </ExternalElementReference>
    </DatumFeature>
    <Datum uid="dat-c">
      <Identification>C</Identification>
    </Datum>
    <DatumFeature uid="df-c">
      <OfDatum uidRef="dat-c"/>
      <ExternalElementReference uid="eer-c">
        <ExternalFile uidRef="df-plate"/>
        <Anchor>datum_c</Anchor>
      </ExternalElementReference>
    </DatumFeature>
    <DatumSystem uid="ds-abc">
      <Name><CharacterString>DRF</CharacterString></Name>
      <Constituents>
        {datum_order_xml}
      </Constituents>
    </DatumSystem>
    <DiameterSize uid="dim-bore">
      <Name><CharacterString>Bore Diameter</CharacterString></Name>
      <Target uidRef="se-bore"/>
      <NominalValue>{nom}</NominalValue>
      <PlusMinusTolerance>
        <ToleranceValue>{plus_minus}</ToleranceValue>
      </PlusMinusTolerance>
    </DiameterSize>
    <PositionTolerance uid="gt-pos">
      <Name><CharacterString>Bore Position</CharacterString></Name>
      <Target uidRef="se-bore"/>
      <Magnitude>{pos_mag}</Magnitude>
      <ToleranceZone>
        <Form>cylindrical</Form>
      </ToleranceZone>
      <DatumSystem uidRef="ds-abc"/>
      <Modifiers>
        <Modifier>MMC</Modifier>
      </Modifiers>
    </PositionTolerance>
  </DataContainer>
</n0:Uos>"#,
        pos_x = if unit_name == "metre" && unit_prefix.is_empty() {
            "0.08"
        } else {
            "80.0"
        },
    )
}

#[test]
fn ed5_domain_model_semantic_pmi_decodes_cross_file_targets_and_round_trips() {
    // List constituents out of order (3, 1, 2) to prove explicit precedence sorting.
    let datum_order = r#"
        <DatumReference precedence="3"><Datum uidRef="dat-c"/></DatumReference>
        <DatumReference precedence="1"><Datum uidRef="dat-a"/></DatumReference>
        <DatumReference precedence="2"><Datum uidRef="dat-b"/></DatumReference>
    "#;
    let xml = dm_ed5_plate_pmi_xml(PmiFixture {
        plate_path: "parts/plate.stp",
        bore_target: "#154",
        datum_order_xml: datum_order,
        unit_prefix: "<Prefix><ClassString>milli</ClassString></Prefix>",
        unit_name: "metre",
        nom: "10.0",
        plus_minus: "0.05",
        pos_mag: "0.20",
    });
    let plate = plate_with_bore_and_anchors_p21();
    let package = zip_of(&[
        ("assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ]);

    let codec = StepCodec::default();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&package),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode Ed.5 Domain Model XML with semantic PMI");
    let ir = decoded.ir();
    let val = validate_neutral(ir).expect("validate");
    assert_eq!(val.error_count(), 0, "{val:?}");

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("xml_schema_version")
            .map(String::as_str),
        Some("10303-4442-ed-5")
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    let plate_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
        .expect("plate def");
    assert_eq!(
        sorted_occurrence_translations(ir, &plate_def.id),
        vec![[0.0, 0.0, 0.0], [80.0, 0.0, 0.0]]
    );

    // Check DiameterSize.
    let diam = ir
        .model
        .pmi
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                cadmpeg_ir::pmi::PmiDefinition::Dimension(d)
                    if d.dimension == cadmpeg_ir::pmi::PmiDimensionKind::Diameter
            )
        })
        .expect("DiameterSize annotation");
    let cadmpeg_ir::pmi::PmiDefinition::Dimension(dim) = &diam.definition else {
        panic!("expected Dimension definition");
    };
    assert_eq!(dim.literal_nominal().map(|v| v.value.get()), Some(10.0));
    let devs = dim
        .tolerance
        .as_ref()
        .and_then(|t| t.deviations())
        .expect("plus/minus deviations");
    assert!((devs.lower.get() + 0.05).abs() < 1e-12);
    assert!((devs.upper.get() - 0.05).abs() < 1e-12);
    assert_eq!(diam.targets.len(), 1);
    assert_eq!(face_step_entity_of(&diam.targets[0].entity), Some(154));
    assert!(face_surface_is_bore_cylinder(ir, &diam.targets[0].entity));

    // Check PositionTolerance.
    let pos = ir
        .model
        .pmi
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
                    tolerance: cadmpeg_ir::pmi::GeometricToleranceKind::Position,
                    ..
                }
            )
        })
        .expect("PositionTolerance annotation");
    let cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
        magnitude,
        datum_system,
        zones,
        modifiers,
        ..
    } = &pos.definition
    else {
        panic!("expected GeometricTolerance definition");
    };
    let mag_val = magnitude.expect("position magnitude").get();
    assert!((mag_val.value.get() - 0.20).abs() < 1e-12);
    assert_eq!(mag_val.quantity, cadmpeg_ir::pmi::PmiQuantity::Length);
    assert_eq!(zones.len(), 1);
    assert_eq!(
        zones[0].form,
        cadmpeg_ir::pmi::zones::ToleranceZoneForm::CylindricalOrCircular
    );
    assert!(modifiers
        .contains(&cadmpeg_ir::pmi::modifiers::ToleranceModifier::MaximumMaterialRequirement));
    assert_eq!(pos.targets.len(), 1);
    assert_eq!(face_step_entity_of(&pos.targets[0].entity), Some(154));
    assert!(face_surface_is_bore_cylinder(ir, &pos.targets[0].entity));
    let ds_id = datum_system.as_ref().expect("datum system ref");
    assert_eq!(
        datum_order_of(ir, ds_id),
        vec![
            (1, "A".to_owned()),
            (2, "B".to_owned()),
            (3, "C".to_owned()),
        ]
    );

    // Check Datums A, B, C cross-file targets resolved via ANCHOR and #entity.
    for (label, expected_entity) in [("A", 108), ("B", 126), ("C", 147)] {
        let dat = ir
            .model
            .pmi
            .iter()
            .find(|a| {
                matches!(
                    &a.definition,
                    cadmpeg_ir::pmi::PmiDefinition::Datum { identification: Some(id) }
                        if id.as_str() == label
                )
            })
            .unwrap_or_else(|| panic!("datum {label}"));
        assert_eq!(dat.targets.len(), 1, "datum {label} targets");
        assert_eq!(
            face_step_entity_of(&dat.targets[0].entity),
            Some(expected_entity),
            "datum {label} entity"
        );
        assert!(face_surface_is_plane(ir, &dat.targets[0].entity));
    }

    // Export to STEP Part 21 (AP242 E2 and E3) and re-read.
    for schema in [StepSchema::Ap242Edition2, StepSchema::Ap242Edition3] {
        let (exported, _report) = written_step(ir, schema);
        let back = codec
            .decode(
                &mut Cursor::new(exported.as_bytes()),
                &DecodeOptions::default(),
            )
            .expect("re-read exported STEP Part 21");
        let ir2 = back.ir();
        let val2 = validate_neutral(ir2).expect("validate round-trip");
        assert_eq!(val2.error_count(), 0, "{schema:?}: {val2:?}");
        assert_eq!(ir2.geometry.bodies.len(), 1, "{schema:?}");

        let plate2 = ir2
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
            .expect("round-trip plate def");
        assert_eq!(
            sorted_occurrence_translations(ir2, &plate2.id),
            vec![[0.0, 0.0, 0.0], [80.0, 0.0, 0.0]],
            "{schema:?}"
        );

        let diam2 = ir2
            .model
            .pmi
            .iter()
            .find(|a| {
                matches!(
                    &a.definition,
                    cadmpeg_ir::pmi::PmiDefinition::Dimension(d)
                        if d.dimension == cadmpeg_ir::pmi::PmiDimensionKind::Diameter
                )
            })
            .unwrap_or_else(|| panic!("{schema:?}: missing round-trip Diameter dimension"));
        let cadmpeg_ir::pmi::PmiDefinition::Dimension(d2) = &diam2.definition else {
            panic!("expected round-trip Dimension definition");
        };
        assert_eq!(
            d2.literal_nominal().map(|v| v.value.get()),
            Some(10.0),
            "{schema:?}"
        );
        let devs2 = d2
            .tolerance
            .as_ref()
            .and_then(|t| t.deviations())
            .expect("round-trip deviations");
        assert!((devs2.lower.get() + 0.05).abs() < 1e-9, "{schema:?}");
        assert!((devs2.upper.get() - 0.05).abs() < 1e-9, "{schema:?}");
        assert_eq!(diam2.targets.len(), 1, "{schema:?}");
        assert!(
            face_surface_is_bore_cylinder(ir2, &diam2.targets[0].entity),
            "{schema:?}: diameter target must stay bound to bore cylinder face"
        );

        let pos2 = ir2
            .model
            .pmi
            .iter()
            .find(|a| {
                matches!(
                    &a.definition,
                    cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
                        tolerance: cadmpeg_ir::pmi::GeometricToleranceKind::Position,
                        ..
                    }
                )
            })
            .unwrap_or_else(|| panic!("{schema:?}: missing round-trip Position tolerance"));
        let cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
            magnitude: mag2,
            datum_system: ds2,
            zones: zones2,
            ..
        } = &pos2.definition
        else {
            panic!("expected round-trip GeometricTolerance definition");
        };
        assert!(
            (mag2
                .expect("round-trip position magnitude")
                .get()
                .value
                .get()
                - 0.20)
                .abs()
                < 1e-9,
            "{schema:?}"
        );
        assert_eq!(zones2.len(), 1, "{schema:?}");
        assert_eq!(
            zones2[0].form,
            cadmpeg_ir::pmi::zones::ToleranceZoneForm::CylindricalOrCircular,
            "{schema:?}"
        );
        assert_eq!(
            datum_order_of(ir2, ds2.as_ref().expect("round-trip datum system")),
            vec![
                (1, "A".to_owned()),
                (2, "B".to_owned()),
                (3, "C".to_owned()),
            ],
            "{schema:?}"
        );
        assert_eq!(pos2.targets.len(), 1, "{schema:?}");
        assert!(
            face_surface_is_bore_cylinder(ir2, &pos2.targets[0].entity),
            "{schema:?}: position tolerance target must stay bound to bore cylinder face"
        );
    }
}

#[test]
fn ed5_pmi_preserves_reversed_datum_order_and_scales_units_to_mm() {
    let datum_order = r#"
        <DatumReference><Datum uidRef="dat-b"/></DatumReference>
        <DatumReference><Datum uidRef="dat-a"/></DatumReference>
    "#;
    let xml = dm_ed5_plate_pmi_xml(PmiFixture {
        plate_path: "parts/plate.stp",
        bore_target: "bore_face",
        datum_order_xml: datum_order,
        unit_prefix: "",
        unit_name: "metre",
        nom: "0.010",
        plus_minus: "0.00005",
        pos_mag: "0.0002",
    });
    let plate = plate_with_bore_and_anchors_p21();
    let package = zip_of(&[
        ("assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ]);
    let decoded = StepCodec::default()
        .decode_root(
            &mut Cursor::new(&package),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode metre-scaled Ed.5 PMI");
    let ir = decoded.ir();
    assert_eq!(validate_neutral(ir).expect("validate").error_count(), 0);

    let diam = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            cadmpeg_ir::pmi::PmiDefinition::Dimension(d) => Some((a, d)),
            _ => None,
        })
        .expect("diameter");
    assert!(
        (diam.1.literal_nominal().unwrap().value.get() - 10.0).abs() < 1e-12,
        "metre nominal must scale to 10.0 mm"
    );
    let devs = diam.1.tolerance.as_ref().unwrap().deviations().unwrap();
    assert!((devs.lower.get() + 0.05).abs() < 1e-12);
    assert!((devs.upper.get() - 0.05).abs() < 1e-12);
    assert_eq!(face_step_entity_of(&diam.0.targets[0].entity), Some(154));

    let pos = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
                magnitude,
                datum_system,
                ..
            } => Some((magnitude, datum_system)),
            _ => None,
        })
        .expect("position tolerance");
    assert!((pos.0.unwrap().get().value.get() - 0.20).abs() < 1e-12);
    assert_eq!(
        datum_order_of(ir, pos.1.as_ref().unwrap()),
        vec![(1, "B".to_owned()), (2, "A".to_owned())]
    );
}

#[test]
fn ed5_pmi_unresolved_and_malformed_elements_stay_honest_without_guessing() {
    // 1. Missing linked Part 21 file: target stays External, never misbound to a face.
    let datum_order = r#"<DatumReference><Datum uidRef="dat-a"/></DatumReference>"#;
    let xml_missing = dm_ed5_plate_pmi_xml(PmiFixture {
        plate_path: "parts/missing.stp",
        bore_target: "#154",
        datum_order_xml: datum_order,
        unit_prefix: "<Prefix><ClassString>milli</ClassString></Prefix>",
        unit_name: "metre",
        nom: "10.0",
        plus_minus: "0.05",
        pos_mag: "0.20",
    });
    let missing_pkg = zip_of(&[("assembly.stpx", xml_missing.as_bytes())]);
    let decoded_missing = StepCodec::default()
        .decode_root(
            &mut Cursor::new(&missing_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("missing part still decodes");
    let ir_missing = decoded_missing.ir();
    assert_eq!(
        validate_neutral(ir_missing)
            .expect("validate")
            .error_count(),
        0
    );
    assert!(ir_missing.geometry.bodies.is_empty());
    let pos_missing = ir_missing
        .model
        .pmi
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance { .. }
            )
        })
        .expect("position tolerance kept");
    assert!(matches!(
        &pos_missing.targets[0].entity,
        cadmpeg_ir::pmi::PmiTarget::External { document, object }
            if document.as_str() == "parts/missing.stp" && object.as_str() == "#154"
    ));
    assert!(decoded_missing
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::ContainerReferenceUnresolved.kind()));

    // 2. Present Part 21 file, unknown entity label #9999 -> stays External.
    let xml_bad_ref = dm_ed5_plate_pmi_xml(PmiFixture {
        plate_path: "parts/plate.stp",
        bore_target: "#9999",
        datum_order_xml: datum_order,
        unit_prefix: "<Prefix><ClassString>milli</ClassString></Prefix>",
        unit_name: "metre",
        nom: "10.0",
        plus_minus: "0.05",
        pos_mag: "0.20",
    });
    let plate = plate_with_bore_and_anchors_p21();
    let bad_ref_pkg = zip_of(&[
        ("assembly.stpx", xml_bad_ref.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ]);
    let decoded_bad_ref = StepCodec::default()
        .decode_root(
            &mut Cursor::new(&bad_ref_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("unknown target ref does not panic");
    assert_eq!(
        validate_neutral(decoded_bad_ref.ir())
            .expect("validate")
            .error_count(),
        0
    );
    let diam_bad_ref = decoded_bad_ref
        .ir()
        .model
        .pmi
        .iter()
        .find(|a| matches!(&a.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_)))
        .expect("diameter kept");
    assert!(matches!(
        &diam_bad_ref.targets[0].entity,
        cadmpeg_ir::pmi::PmiTarget::External { document, object }
            if document.as_str() == "parts/plate.stp" && object.as_str() == "#9999"
    ));
    assert!(decoded_bad_ref.report().losses.iter().any(|l| {
        l.code == StepLossCode::ContainerReferenceUnresolved.kind() && l.message.contains("#9999")
    }));

    // 3. Malformed magnitude, unknown unit, unknown datum ref, and unsupported PMI subtypes.
    let malformed_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header><Name>bad_pmi.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1"><DefaultUnit uidRef="u-mm"/></ExchangeContext>
    <Unit uid="u-mm">
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <DiameterSize uid="d-range">
      <Range>
        <LowerLimit>9.95</LowerLimit>
        <UpperLimit>10.05</UpperLimit>
      </Range>
    </DiameterSize>
    <DiameterSize uid="d-bad-unit">
      <NominalValue><ValueComponent>10.0</ValueComponent><Unit uidRef="u-missing"/></NominalValue>
    </DiameterSize>
    <PositionTolerance uid="p-bad">
      <Magnitude>-0.20</Magnitude>
      <ToleranceZone><Form>hexagonal</Form></ToleranceZone>
      <DatumSystem>
        <DatumReference><Datum uidRef="no-such-datum"/></DatumReference>
      </DatumSystem>
    </PositionTolerance>
    <GeometricTolerance uid="gt-flat" xsi:type="n0:FlatnessTolerance"/>
    <DimensionalSize uid="ds-lin" xsi:type="n0:LinearSize"/>
  </DataContainer>
</n0:Uos>"#
    );
    let decoded_bad = StepCodec::default()
        .decode(
            &mut Cursor::new(malformed_xml.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("malformed PMI decodes with losses");
    let ir_bad = decoded_bad.ir();
    assert_eq!(validate_neutral(ir_bad).expect("validate").error_count(), 0);
    let d_range = ir_bad
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            cadmpeg_ir::pmi::PmiDefinition::Dimension(d) if d.literal_nominal().is_some() => {
                Some(d)
            }
            _ => None,
        })
        .expect("range diameter computes midpoint");
    assert!((d_range.literal_nominal().unwrap().value.get() - 10.0).abs() < 1e-12);
    let r_devs = d_range.tolerance.as_ref().unwrap().deviations().unwrap();
    assert!((r_devs.lower.get() + 0.05).abs() < 1e-12);
    assert!((r_devs.upper.get() - 0.05).abs() < 1e-12);

    let codes: Vec<_> = decoded_bad
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    assert!(
        codes.contains(&StepLossCode::PmiLengthUnitUnresolved.kind()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&StepLossCode::PmiToleranceMagnitudeUnread.kind()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&StepLossCode::PmiZoneUnresolved.kind()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&StepLossCode::PmiDatumSystemUnresolved.kind()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&StepLossCode::OpaqueRecordPreserved.kind()),
        "{codes:?}"
    );
}

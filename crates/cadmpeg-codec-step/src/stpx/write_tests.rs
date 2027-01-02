// SPDX-License-Identifier: Apache-2.0
//! Tests for AP242 BO-Model XML and Domain Model XML package writing.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimensionKind, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::transform::Transform;
use roxmltree::{Document, Node};

use super::tests::{plate_with_bore_p21, zip_of, DM_ED5_NS};
use super::xml;
use crate::archive::{ArchiveRootKind, ArchiveRootSource};
use crate::codec::StepCodec;
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::options::{Ap242XmlSchemaVersion, StepWriteOptions, StepXmlWriteOptions};

/// Plate `P` at revision `A` with an 8 mm bore (radius 4.0 mm) and explicit
/// Part 21 anchors for the bore face and datum planes A, B, C.
fn plate_8mm_bore_p21(part_number: &str, revision: &str, schema: &str) -> String {
    let base = plate_with_bore_p21()
        .replace("'PLATE-1'", &format!("'{part_number}'"))
        .replace("'B','',#4", &format!("'{revision}','',#4"))
        .replace(
            "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }",
            schema,
        )
        .replace("'2;1'", "'4;2'")
        .replace("(25.,10.,", "(24.,10.,")
        .replace("(15.,10.,", "(16.,10.,")
        .replace(",5.);", ",4.);")
        .replace(",5.);\n", ",4.);\n");
    let header_end = base.find("DATA;").expect("DATA section");
    let header = &base[..header_end];
    let data = &base[header_end..];
    format!(
        "{header}ANCHOR;\n<bore_face>=#154;\n<datum_a>=#108;\n<datum_b>=#126;\n<datum_c>=#147;\nENDSEC;\n{data}"
    )
}

fn source_domain_model_xml(
    ns: &str,
    plate_path: &str,
    doc_id: &str,
    pos_x: f64,
    pos_tol: f64,
) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{ns}">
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
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <File xsi:type="n0:DigitalFile" uid="df-plate">
      <Id id="{doc_id}"/>
      <VersionId id="A"/>
      <FileLocations>
        <FileLocationIdentification uid="fli-plate">
          <ExternalId>{doc_id}</ExternalId>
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
              <Id id="design"/>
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
      <Id id="P"/>
      <Name><CharacterString>Plate P</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-plate">
          <Id id="A"/>
          <Views>
            <PartView uid="pvv-plate">
              <Id id="design"/>
              <DefiningGeometry uidRef="egm-plate"/>
              <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-plate">
                <Id id="P.1"/>
              </Occurrence>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <ShapeElement uid="se-bore">
      <ExternalElementReference uid="eer-bore">
        <ExternalGeometricModel uidRef="egm-plate"/>
        <Anchor>bore_face</Anchor>
      </ExternalElementReference>
    </ShapeElement>
    <Datum uid="dat-a"><Identification>A</Identification></Datum>
    <DatumFeature uid="df-a">
      <OfDatum uidRef="dat-a"/>
      <ExternalElementReference uid="eer-a">
        <ExternalFile uidRef="df-plate"/>
        <Anchor>datum_a</Anchor>
      </ExternalElementReference>
    </DatumFeature>
    <Datum uid="dat-b"><Identification>B</Identification></Datum>
    <DatumFeature uid="df-b">
      <OfDatum uidRef="dat-b"/>
      <ExternalElementReference uid="eer-b">
        <ExternalFile uidRef="df-plate"/>
        <Anchor>datum_b</Anchor>
      </ExternalElementReference>
    </DatumFeature>
    <Datum uid="dat-c"><Identification>C</Identification></Datum>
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
        <DatumReference precedence="3"><Datum uidRef="dat-c"/></DatumReference>
        <DatumReference precedence="1"><Datum uidRef="dat-a"/></DatumReference>
        <DatumReference precedence="2"><Datum uidRef="dat-b"/></DatumReference>
      </Constituents>
    </DatumSystem>
    <DiameterSize uid="dim-bore">
      <Name><CharacterString>Bore Diameter</CharacterString></Name>
      <Target uidRef="se-bore"/>
      <NominalValue>8.0</NominalValue>
      <PlusMinusTolerance><ToleranceValue>0.05</ToleranceValue></PlusMinusTolerance>
    </DiameterSize>
    <PositionTolerance uid="gt-pos">
      <Name><CharacterString>Bore Position</CharacterString></Name>
      <Target uidRef="se-bore"/>
      <Magnitude>{pos_tol}</Magnitude>
      <ToleranceZone><Form>cylindrical</Form></ToleranceZone>
      <DatumSystem uidRef="ds-abc"/>
      <Modifiers><Modifier>MMC</Modifier></Modifiers>
    </PositionTolerance>
  </DataContainer>
</n0:Uos>"#
    )
}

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

/// Independent structural and schema validator for AP242 BO-Model and Domain
/// Model XML documents, verifying namespace, header sequence order, container
/// element order, uid uniqueness, uidRef integrity, `DigitalFile` layout,
/// transform cardinality, datum precedence ordering, and package links.
fn validate_ap242_xml_schema(
    xml_bytes: &[u8],
    expected_version: Ap242XmlSchemaVersion,
    expected_members: &BTreeSet<String>,
) {
    // Header sequence order per ISO/TS 10303-3001 / 4442.
    const HEADER_ORDER: &[&str] = &[
        "Name",
        "TimeStamp",
        "Author",
        "Organization",
        "PreprocessorVersion",
        "OriginatingSystem",
        "Authorization",
        "Documentation",
        "uuid5namespace",
    ];
    let text = std::str::from_utf8(xml_bytes).expect("UTF-8 XML");
    let doc = Document::parse(text).expect("well-formed XML");
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "Uos", "root element must be Uos");
    assert_eq!(
        root.tag_name().namespace(),
        Some(expected_version.namespace()),
        "root Uos namespace must match selected schema version"
    );

    // Uos children order: Header, DataContainer+
    let uos_children: Vec<Node<'_, '_>> = root.children().filter(Node::is_element).collect();
    assert!(
        uos_children.len() >= 2,
        "Uos requires Header and DataContainer"
    );
    assert_eq!(uos_children[0].tag_name().name(), "Header");
    assert_eq!(uos_children[1].tag_name().name(), "DataContainer");
    assert_eq!(
        xml::xsi_type_local(uos_children[1]),
        Some("AP242DataContainer")
    );

    let mut last_rank = 0usize;
    for el in uos_children[0].children().filter(Node::is_element) {
        let name = el.tag_name().name();
        let rank = HEADER_ORDER
            .iter()
            .position(|&expected| expected == name)
            .unwrap_or_else(|| panic!("unexpected Header child element {name}"));
        assert!(
            rank >= last_rank,
            "Header element {name} is out of schema sequence order"
        );
        last_rank = rank;
    }

    // Collect all uids (must be globally unique in XML document) and uidRefs.
    let mut uids = BTreeSet::new();
    let mut refs = Vec::new();
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(u) = node.attribute("uid") {
            assert!(
                !u.trim().is_empty(),
                "empty uid on {}",
                node.tag_name().name()
            );
            assert!(uids.insert(u.to_owned()), "duplicate XML uid {u:?}");
        }
        for attr in node.attributes() {
            if attr.name().ends_with("Ref") {
                refs.push((node.tag_name().name().to_owned(), attr.value().to_owned()));
            }
        }
    }
    for (el_name, target_uid) in refs {
        assert!(
            uids.contains(&target_uid),
            "dangling uidRef {target_uid:?} on element <{el_name}>"
        );
    }

    let container = uos_children[1];
    let mut pmi_element_count = 0usize;
    let mut file_paths = BTreeSet::new();
    let mut file_doc_ids = BTreeSet::new();

    for el in container.children().filter(Node::is_element) {
        match el.tag_name().name() {
            "File" => {
                assert_eq!(xml::xsi_type_local(el), Some("DigitalFile"));
                let file_id = xml::read_id(el).expect("DigitalFile requires Id");
                file_doc_ids.insert(file_id.to_owned());
                if expected_version.is_bo_model() {
                    assert!(
                        xml::child(el, "Locations").is_some(),
                        "BO-Model DigitalFile must use Locations/ExternalItem"
                    );
                    assert!(
                        xml::child(el, "FileLocations").is_none(),
                        "BO-Model DigitalFile must not emit Domain Model FileLocations"
                    );
                    let item = xml::child(xml::child(el, "Locations").unwrap(), "ExternalItem")
                        .expect("ExternalItem");
                    let name = xml::read_id(item).expect("ExternalItem Id");
                    let source = xml::child(item, "Source")
                        .and_then(|s| xml::child(s, "Identifier"))
                        .and_then(|i| i.attribute("id"));
                    let full = match source {
                        Some(dir) => format!("{dir}/{name}"),
                        None => name.to_owned(),
                    };
                    file_paths.insert(full);
                } else {
                    let flocs = xml::child(el, "FileLocations")
                        .expect("Domain Model DigitalFile must use FileLocations");
                    let fli = xml::child(flocs, "FileLocationIdentification")
                        .expect("FileLocationIdentification");
                    let src_id = xml::child(fli, "SourceId")
                        .and_then(xml::non_empty_text)
                        .expect("SourceId");
                    let ext_id = xml::child(fli, "ExternalId")
                        .and_then(xml::non_empty_text)
                        .expect("ExternalId");
                    assert_eq!(ext_id, file_id, "ExternalId must agree with DigitalFile Id");
                    file_paths.insert(src_id.to_owned());
                }
            }
            "Part" => {
                assert!(xml::read_id(el).is_some(), "Part requires Id");
                let versions = xml::child(el, "Versions").expect("Part requires Versions");
                for pv in xml::children(versions, "PartVersion") {
                    assert!(xml::read_id(pv).is_some(), "PartVersion requires Id");
                    let views = xml::child(pv, "Views").expect("PartVersion requires Views");
                    for view in xml::children(views, "PartView") {
                        for rel in xml::children(view, "ViewOccurrenceRelationship") {
                            let ct = xml::child(rel, "Placement")
                                .and_then(|p| xml::child(p, "CartesianTransformation"))
                                .expect("placement CartesianTransformation");
                            let rot = xml::child(ct, "RotationMatrix")
                                .and_then(xml::non_empty_text)
                                .expect("RotationMatrix");
                            let tr = xml::child(ct, "TranslationVector")
                                .and_then(xml::non_empty_text)
                                .expect("TranslationVector");
                            assert_eq!(
                                rot.split_whitespace().count(),
                                9,
                                "RotationMatrix must have 9 entries"
                            );
                            assert_eq!(
                                tr.split_whitespace().count(),
                                3,
                                "TranslationVector must have 3 entries"
                            );
                        }
                    }
                }
            }
            "Datum" | "DatumFeature" | "DatumSystem" | "DiameterSize" | "PositionTolerance" => {
                pmi_element_count += 1;
                if el.tag_name().name() == "DatumSystem" {
                    let cons = xml::child(el, "Constituents").expect("DatumSystem Constituents");
                    let mut precs = Vec::new();
                    for dr in xml::children(cons, "DatumReference") {
                        let p: u32 = dr
                            .attribute("precedence")
                            .expect("DatumReference precedence")
                            .parse()
                            .expect("numeric precedence");
                        assert!(p >= 1, "precedence must be >= 1");
                        precs.push(p);
                    }
                    let mut sorted = precs.clone();
                    sorted.sort_unstable();
                    assert_eq!(
                        precs, sorted,
                        "DatumReference elements must be ordered by precedence"
                    );
                }
                if el.tag_name().name() == "DatumFeature" {
                    let eer = xml::child(el, "ExternalElementReference")
                        .expect("DatumFeature ExternalElementReference");
                    assert!(
                        xml::child(eer, "ExternalFile").is_some()
                            || xml::child(eer, "SourceFile").is_some(),
                        "ExternalElementReference must carry explicit file qualifier"
                    );
                }
            }
            "ShapeElement" => {
                pmi_element_count += 1;
                let eer = xml::child(el, "ExternalElementReference")
                    .expect("ShapeElement ExternalElementReference");
                assert!(
                    xml::child(eer, "ExternalFile").is_some()
                        || xml::child(eer, "SourceFile").is_some(),
                    "ShapeElement ExternalElementReference must carry explicit file qualifier"
                );
            }
            _ => {}
        }
    }

    if expected_version.is_bo_model() {
        assert_eq!(
            pmi_element_count, 0,
            "BO-Model XML must not emit Domain Model semantic PMI elements"
        );
    }

    for path in &file_paths {
        assert!(
            expected_members.contains(path),
            "XML DigitalFile link {path:?} missing from package members {expected_members:?}"
        );
    }
    assert!(
        !file_doc_ids.is_empty(),
        "expected at least one DigitalFile"
    );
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
    let PmiDefinition::DatumSystem { references } = &ds.definition else {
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
            let PmiDefinition::Datum { identification } = &datum.definition else {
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

fn face_is_bore_cylinder_r4(ir: &cadmpeg_ir::CadIr, target: &PmiTarget) -> bool {
    let PmiTarget::Face { face } = target else {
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
        Some(SolvedSurfaceGeometry::Cylinder(c)) if (c.radius().get() - 4.0).abs() < 1e-6
    )
}

fn face_is_plane(ir: &cadmpeg_ir::CadIr, target: &PmiTarget) -> bool {
    let PmiTarget::Face { face } = target else {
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

fn has_loss(losses: &[cadmpeg_ir::report::loss::LossNote], code: StepLossCode) -> bool {
    let expected = code.note(String::new()).code;
    losses.iter().any(|loss| loss.code == expected)
}

fn build_source_package() -> Vec<u8> {
    let xml = source_domain_model_xml(DM_ED5_NS, "parts/plate.stp", "PLATE-DOC-A", 60.0, 0.20);
    let plate = plate_8mm_bore_p21("P", "A", StepSchema::Ap242Edition2.file_schema());
    zip_of(&[
        ("assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ])
}

#[test]
fn issue_5561_exchange_test_edit_write_reload_and_missing_member_isolation() {
    let codec = StepCodec::default();
    let source_pkg = build_source_package();

    // Step 1: Decode source Domain Model XML package (plate P rev A, X=0 and X=60,
    // 8 mm bore diameter, 0.20 mm position tolerance, datums A, B, C).
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source package");
    let mut ir = decoded.ir().clone();
    assert_eq!(validate_neutral(&ir).expect("validate").error_count(), 0);

    // Step 2: Move ONLY the second placement from X=60 to X=65 mm, and change
    // the position tolerance from 0.20 to 0.15 mm.
    let plate_def_id = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("P"))
        .expect("plate P")
        .id
        .clone();
    let mut moved = false;
    for occ in &mut ir.model.occurrences {
        if occ.prototype == plate_def_id {
            let x = occ.transform.expect("transform").affine_rows()[0][3];
            if (x - 60.0).abs() < 1e-9 {
                occ.transform = Transform::affine([
                    [1.0, 0.0, 0.0, 65.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ]);
                moved = true;
            }
        }
    }
    assert!(moved, "must find and move the X=60 mm placement");

    let mut tol_edited = false;
    for ann in &mut ir.model.pmi {
        if let PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Position,
            magnitude,
            ..
        } = &mut ann.definition
        {
            *magnitude = PmiValue::new(0.15, PmiQuantity::Length).and_then(PmiMagnitude::new);
            tol_edited = true;
        }
    }
    assert!(tol_edited, "must find and edit the position tolerance");

    // Write as Domain Model XML package with explicit options.
    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "plate_assembly".to_owned(),
            timestamp: Some("2026-07-01T12:00:00Z".to_owned()),
            originating_system: "cadmpeg-test".to_owned(),
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::DomainModelEd5),
                application_protocol_edition: Some("ap242-ed3".to_owned()),
                part21_schema: Some(StepSchema::Ap242Edition2),
                root_member_name: Some("assembly.stpx".to_owned()),
                standalone_xml: false,
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(&ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan Domain Model XML package write");
    let mut written_zip = Vec::new();
    let export_report = plan.write_to(&mut written_zip).expect("write ZIP package");
    assert_eq!(
        export_report
            .target()
            .map(cadmpeg_core::dialect::DialectId::as_str),
        Some("step:ap242-domain-model-xml")
    );

    // Independently verify archive structure, stpa.ini root, member names, and XML schema.
    let members = read_zip_members(&written_zip);
    assert!(
        members.contains_key("stpa.ini"),
        "package must contain stpa.ini"
    );
    assert!(
        members.contains_key("assembly.stpx"),
        "package must contain root assembly.stpx"
    );
    assert!(
        members.contains_key("parts/plate.stp"),
        "package must contain single linked geometry member parts/plate.stp"
    );
    let stp_members: Vec<&String> = members
        .keys()
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("stp"))
        })
        .collect();
    assert_eq!(stp_members.len(), 1, "exactly one Part 21 member expected");

    let member_names: BTreeSet<String> = members.keys().cloned().collect();
    validate_ap242_xml_schema(
        &members["assembly.stpx"],
        Ap242XmlSchemaVersion::DomainModelEd5,
        &member_names,
    );

    let roots = codec
        .list_archive_roots(
            &mut Cursor::new(&written_zip),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("list roots");
    assert_eq!(roots.source, ArchiveRootSource::StpaIndex);
    assert_eq!(roots.choices.len(), 1);
    assert_eq!(roots.choices[0].name, "assembly.stpx");
    assert_eq!(roots.choices[0].kind, ArchiveRootKind::Ap242DomainModelXml);

    // Step 3: Fresh-session decode (no source files).
    let fresh_codec = StepCodec::default();
    let redecoded = fresh_codec
        .decode(&mut Cursor::new(&written_zip), &DecodeOptions::default())
        .expect("fresh-session decode");
    let reloaded = redecoded.ir();
    assert_eq!(
        validate_neutral(reloaded)
            .expect("validate reloaded")
            .error_count(),
        0
    );

    // One shared part P revision A, one linked geometry resource, one body.
    let parts: Vec<_> = reloaded
        .model
        .product_definitions
        .iter()
        .filter(|d| d.part_number.as_deref() == Some("P"))
        .collect();
    assert_eq!(parts.len(), 1, "exactly one shared part P expected");
    assert_eq!(
        parts[0]
            .bom_properties
            .get("part_version")
            .map(String::as_str),
        Some("A")
    );
    let Storage::File { document, source } = &parts[0].storage else {
        panic!(
            "expected Storage::File for linked part P, got {:?}",
            parts[0].storage
        );
    };
    assert_eq!(
        document
            .path
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("parts/plate.stp")
    );
    assert_eq!(
        document
            .document_id
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("PLATE-DOC-A")
    );
    assert_eq!(
        source
            .as_ref()
            .expect("part source meta")
            .dialects()
            .expect("part dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:ap242-e2"
    );
    assert_eq!(reloaded.geometry.bodies.len(), 1);

    // Two placements at X=0 and X=65 mm.
    let mut xs: Vec<f64> = reloaded
        .model
        .occurrences
        .iter()
        .filter(|o| o.prototype == parts[0].id)
        .map(|o| o.transform.expect("placement").affine_rows()[0][3])
        .collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 2);
    assert!(
        (xs[0] - 0.0).abs() < 1e-9,
        "first placement stays at X=0: {xs:?}"
    );
    assert!(
        (xs[1] - 65.0).abs() < 1e-9,
        "second placement moved to X=65: {xs:?}"
    );

    // Bore DiameterSize = 8.0 mm on the 4.0 mm radius cylinder face.
    let diam = reloaded
        .model
        .pmi
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                PmiDefinition::Dimension(d) if d.dimension == PmiDimensionKind::Diameter
            )
        })
        .expect("DiameterSize");
    let PmiDefinition::Dimension(dim) = &diam.definition else {
        panic!("expected Dimension definition");
    };
    assert!((dim.literal_nominal().unwrap().value.get() - 8.0).abs() < 1e-9);
    assert_eq!(diam.targets.len(), 1);
    assert!(
        face_is_bore_cylinder_r4(reloaded, &diam.targets[0].entity),
        "DiameterSize must stay attached to the 8 mm bore cylinder face"
    );

    // PositionTolerance = 0.15 mm on the SAME bore face with datum order A, B, C.
    let pos = reloaded
        .model
        .pmi
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                PmiDefinition::GeometricTolerance {
                    tolerance: GeometricToleranceKind::Position,
                    ..
                }
            )
        })
        .expect("PositionTolerance");
    let PmiDefinition::GeometricTolerance {
        magnitude,
        datum_system,
        ..
    } = &pos.definition
    else {
        panic!("expected GeometricTolerance definition");
    };
    assert!((magnitude.unwrap().get().value.get() - 0.15).abs() < 1e-9);
    assert_eq!(pos.targets.len(), 1);
    assert_eq!(
        pos.targets[0].entity, diam.targets[0].entity,
        "PositionTolerance must attach to the exact same bore face as DiameterSize"
    );
    let ds_id = datum_system.as_ref().expect("datum system");
    assert_eq!(
        datum_order_of(reloaded, ds_id),
        vec![
            (1, "A".to_owned()),
            (2, "B".to_owned()),
            (3, "C".to_owned()),
        ]
    );
    for letter in ["A", "B", "C"] {
        let dat = reloaded
            .model
            .pmi
            .iter()
            .find(|a| {
                matches!(
                    &a.definition,
                    PmiDefinition::Datum { identification: Some(id) } if id.as_str() == letter
                )
            })
            .expect("datum");
        assert_eq!(dat.targets.len(), 1);
        assert!(face_is_plane(reloaded, &dat.targets[0].entity));
    }

    // Step 4: Remove parts/plate.stp AND add a decoy member sharing the exact same
    // local face #id. Both placements must survive, the unresolved link must be
    // reported, and the decoy member must NEVER become the PMI target.
    let decoy_bytes = members["parts/plate.stp"].clone();
    let broken_zip = zip_of(&[
        ("stpa.ini", &members["stpa.ini"]),
        ("assembly.stpx", &members["assembly.stpx"]),
        ("parts/decoy.stp", &decoy_bytes),
    ]);
    let broken_decoded = fresh_codec
        .decode(&mut Cursor::new(&broken_zip), &DecodeOptions::default())
        .expect("decode with missing part member");
    let broken_ir = broken_decoded.ir();
    assert!(
        has_loss(
            &broken_decoded.report().losses,
            StepLossCode::ContainerReferenceUnresolved
        ),
        "missing linked part member must report step/container.reference-unresolved"
    );

    let broken_part = broken_ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("P"))
        .expect("plate P still present");
    assert!(
        matches!(&broken_part.storage, Storage::External(doc) if doc.path.as_ref().map(cadmpeg_core::text::NonBlankString::as_str) == Some("parts/plate.stp")),
        "missing part must stay Storage::External pointing to parts/plate.stp"
    );
    let mut broken_xs: Vec<f64> = broken_ir
        .model
        .occurrences
        .iter()
        .filter(|o| o.prototype == broken_part.id)
        .map(|o| o.transform.expect("placement").affine_rows()[0][3])
        .collect();
    broken_xs.sort_by(f64::total_cmp);
    assert_eq!(broken_xs.len(), 2);
    assert!((broken_xs[0] - 0.0).abs() < 1e-9);
    assert!((broken_xs[1] - 65.0).abs() < 1e-9);

    for ann in &broken_ir.model.pmi {
        for target in &ann.targets {
            match &target.entity {
                PmiTarget::External { document, .. } => {
                    assert_eq!(document.as_str(), "parts/plate.stp");
                }
                PmiTarget::Face { face } => {
                    panic!("PMI target must never bind to decoy member face {face:?}");
                }
                other => panic!("unexpected target when part member is missing: {other:?}"),
            }
        }
    }
}

#[test]
fn bo_model_xml_separates_profile_and_reports_pmi_down_conversion_loss() {
    let codec = StepCodec::default();
    let source_pkg = build_source_package();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source");
    let ir = decoded.ir();
    assert!(!ir.model.pmi.is_empty(), "source carries Domain Model PMI");

    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "bo_assy".to_owned(),
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::BoModelEd2),
                application_protocol_edition: Some("ap242-ed2".to_owned()),
                part21_schema: Some(StepSchema::Ap242Edition3),
                root_member_name: Some("bo_assy.stpx".to_owned()),
                standalone_xml: false,
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-bo-model-xml")),
        )
        .expect("plan BO-Model XML write");
    let mut zip_bytes = Vec::new();
    let report = plan.write_to(&mut zip_bytes).expect("write BO-Model XML");
    assert_eq!(
        report
            .target()
            .map(cadmpeg_core::dialect::DialectId::as_str),
        Some("step:ap242-bo-model-xml")
    );
    assert!(
        has_loss(&report.losses, StepLossCode::PmiAnnotationNotWritten),
        "BO-Model XML must explicitly report omitted semantic PMI"
    );

    let members = read_zip_members(&zip_bytes);
    let member_names: BTreeSet<String> = members.keys().cloned().collect();
    validate_ap242_xml_schema(
        &members["bo_assy.stpx"],
        Ap242XmlSchemaVersion::BoModelEd2,
        &member_names,
    );

    let redecoded = StepCodec::default()
        .decode(&mut Cursor::new(&zip_bytes), &DecodeOptions::default())
        .expect("decode BO-Model XML");
    assert_eq!(
        redecoded
            .ir()
            .source
            .as_ref()
            .unwrap()
            .dialects()
            .expect("source dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:ap242-bo-model-xml"
    );
    assert_eq!(
        redecoded
            .ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("xml_schema_version")
            .map(String::as_str),
        Some("10303-3001-ed-2")
    );
    assert!(redecoded.ir().model.pmi.is_empty());
    assert_eq!(redecoded.ir().geometry.bodies.len(), 1);
}

#[test]
fn xml_schema_ap_edition_and_part21_edition_remain_independent() {
    let codec = StepCodec::default();
    let source_pkg = build_source_package();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source");
    let ir = decoded.ir();

    // Write Domain Model Ed.3 with AP242 Ed.4 label and Part 21 AP214 member.
    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "indep".to_owned(),
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::DomainModelEd3),
                application_protocol_edition: Some("ap242-ed4".to_owned()),
                part21_schema: Some(StepSchema::Ap214),
                root_member_name: Some("indep.stpx".to_owned()),
                standalone_xml: false,
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan independent editions write");
    let mut zip_bytes = Vec::new();
    let report = plan.write_to(&mut zip_bytes).expect("write package");
    assert!(report
        .notes
        .iter()
        .any(|n| n.contains("application_protocol_edition=ap242-ed4")));

    let members = read_zip_members(&zip_bytes);
    let member_names: BTreeSet<String> = members.keys().cloned().collect();
    validate_ap242_xml_schema(
        &members["indep.stpx"],
        Ap242XmlSchemaVersion::DomainModelEd3,
        &member_names,
    );
    let part_text = std::str::from_utf8(&members["parts/plate.stp"]).expect("utf8 part");
    assert!(
        part_text.contains(StepSchema::Ap214.file_schema()),
        "linked Part 21 member must use requested Ap214 schema independently of XML schema"
    );

    let redecoded = StepCodec::default()
        .decode(&mut Cursor::new(&zip_bytes), &DecodeOptions::default())
        .expect("redecode");
    let src = redecoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        src.attributes.get("xml_schema_version").map(String::as_str),
        Some("10303-4442-ed-3")
    );
    let part_def = redecoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("P"))
        .expect("plate P");
    let Storage::File {
        source: Some(ps), ..
    } = &part_def.storage
    else {
        panic!("expected linked part source metadata");
    };
    assert_eq!(
        ps.dialects()
            .expect("part dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:ap214"
    );

    // Reject mismatched XML schema version family.
    let mismatch = StepCodec {
        options: StepWriteOptions {
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::BoModelEd1),
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let err = mismatch
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect_err("mismatched XML schema version family must fail");
    assert!(
        matches!(err, cadmpeg_ir::codec::write::EncodeError::Failed(_))
            && err.to_string().contains("does not match target profile"),
        "unexpected mismatch error: {err:?}"
    );
}

#[test]
fn unsupported_pmi_and_standalone_xml_report_explicit_losses() {
    let codec = StepCodec::default();
    let source_pkg = build_source_package();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source");
    let mut ir = decoded.ir().clone();
    ir.model.pmi.push(PmiAnnotation::new(
        "test:model:pmi#note-1".try_into().expect("valid pmi id"),
        Vec::new(),
        PmiDefinition::Note {
            text: "BREAK SHARP EDGES".to_owned(),
        },
    ));

    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "standalone".to_owned(),
            xml: StepXmlWriteOptions {
                standalone_xml: true,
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
        .expect("plan standalone XML");
    let mut xml_bytes = Vec::new();
    let report = plan.write_to(&mut xml_bytes).expect("write standalone XML");
    assert!(
        has_loss(&report.losses, StepLossCode::PmiAnnotationNotWritten),
        "unsupported Note PMI must report step/pmi.annotation-not-written"
    );
    assert!(
        has_loss(&report.losses, StepLossCode::ContainerReferenceUnresolved),
        "standalone XML must report unbundled external Part 21 member"
    );
    assert!(
        std::str::from_utf8(&xml_bytes)
            .expect("utf8")
            .starts_with("<?xml"),
        "standalone_xml must emit bare XML bytes"
    );
}

#[test]
fn loaded_decoy_member_with_same_face_id_never_captures_missing_member_pmi() {
    let codec = StepCodec::default();
    let source_pkg = build_source_package();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source");
    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "decoy_test".to_owned(),
            xml: StepXmlWriteOptions {
                root_member_name: Some("assembly.stpx".to_owned()),
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan write");
    let mut written_zip = Vec::new();
    plan.write_to(&mut written_zip).expect("write package");
    let members = read_zip_members(&written_zip);
    let decoy_bytes = members["parts/plate.stp"].clone();

    // Inject a second referenced Part whose linked member parts/decoy.stp IS
    // loaded and decoded, sharing the exact same local Part 21 face #id values.
    let xml_text = std::str::from_utf8(&members["assembly.stpx"]).expect("utf8 xml");
    let injected_xml = xml_text.replace(
        "</DataContainer>",
        r#"    <File xsi:type="n0:DigitalFile" uid="df-decoy">
      <Id id="DECOY-DOC"/>
      <FileLocations>
        <FileLocationIdentification uid="fli-decoy">
          <ExternalId>DECOY-DOC</ExternalId>
          <SourceId>parts/decoy.stp</SourceId>
          <SourceType>local</SourceType>
        </FileLocationIdentification>
      </FileLocations>
    </File>
    <Part uid="p-decoy">
      <Id id="DECOY"/>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-decoy">
          <Id id="A"/>
          <Views>
            <PartView uid="pvv-decoy">
              <Id id="design"/>
              <DocumentAssignment uid="da-decoy">
                <AssignedDocument uidRef="df-decoy"/>
                <Role><ClassString>mandatory</ClassString></Role>
              </DocumentAssignment>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
  </DataContainer>"#,
    );
    let broken_zip = zip_of(&[
        ("stpa.ini", &members["stpa.ini"]),
        ("assembly.stpx", injected_xml.as_bytes()),
        ("parts/decoy.stp", &decoy_bytes),
    ]);
    let broken_decoded = codec
        .decode(&mut Cursor::new(&broken_zip), &DecodeOptions::default())
        .expect("decode package with missing primary part and loaded decoy");
    let broken_ir = broken_decoded.ir();

    // Prove the decoy member WAS actually decoded and loaded into the IR.
    assert_eq!(
        broken_ir.geometry.bodies.len(),
        1,
        "decoy member must be loaded so the negative isolation assertion is meaningful"
    );
    assert!(
        has_loss(
            &broken_decoded.report().losses,
            StepLossCode::ContainerReferenceUnresolved
        ),
        "missing primary part member must report step/container.reference-unresolved"
    );
    let plate = broken_ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("P"))
        .expect("plate P remains in assembly");
    assert!(
        matches!(&plate.storage, Storage::External(doc) if doc.path.as_ref().map(cadmpeg_core::text::NonBlankString::as_str) == Some("parts/plate.stp")),
        "plate P must stay unresolved Storage::External pointing to parts/plate.stp"
    );
    assert_eq!(
        broken_ir
            .model
            .occurrences
            .iter()
            .filter(|o| o.prototype == plate.id)
            .count(),
        2,
        "both placements of plate P must remain"
    );
    for ann in &broken_ir.model.pmi {
        for target in &ann.targets {
            match &target.entity {
                PmiTarget::External { document, .. } => {
                    assert_eq!(document.as_str(), "parts/plate.stp");
                }
                PmiTarget::Face { face } => {
                    panic!("PMI target must never bind to loaded decoy face {face:?}");
                }
                other => panic!("unexpected target: {other:?}"),
            }
        }
    }
}

fn round_trip_domain_model_xml_for_hardening(
    ir: &cadmpeg_ir::CadIr,
    standalone_xml: bool,
) -> (Vec<u8>, cadmpeg_ir::report::export::ExportReport) {
    let writer = StepCodec {
        options: StepWriteOptions {
            xml: StepXmlWriteOptions {
                schema_version: Some(Ap242XmlSchemaVersion::DomainModelEd5),
                root_member_name: Some("assembly.stpx".to_owned()),
                standalone_xml,
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan domain model XML write");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write domain model XML");
    (bytes, report)
}

#[test]
fn ed5_pmi_duplicate_shape_uid_fails_closed_in_both_orders_and_round_trips() {
    use super::pmi_tests::{
        dm_ed5_plate_pmi_xml, face_step_entity_of, face_surface_is_bore_cylinder,
        plate_with_bore_and_anchors_p21, PmiFixture,
    };

    let datum_order = r#"
        <DatumReference precedence="1"><Datum uidRef="dat-a"/></DatumReference>
        <DatumReference precedence="2"><Datum uidRef="dat-b"/></DatumReference>
        <DatumReference precedence="3"><Datum uidRef="dat-c"/></DatumReference>
    "#;
    let base_xml = dm_ed5_plate_pmi_xml(PmiFixture {
        plate_path: "parts/plate.stp",
        bore_target: "bore_face",
        datum_order_xml: datum_order,
        unit_prefix: "<Prefix><ClassString>milli</ClassString></Prefix>",
        unit_name: "metre",
        nom: "10.0",
        plus_minus: "0.05",
        pos_mag: "0.20",
    });
    let bore_shape = r#"    <ShapeElement uid="se-bore">
      <Name><CharacterString>Bore</CharacterString></Name>
      <ExternalElementReference uid="eer-bore">
        <ExternalGeometricModel uidRef="egm-plate"/>
        <Anchor>bore_face</Anchor>
      </ExternalElementReference>
    </ShapeElement>"#;
    let datum_b_shape = r#"    <ShapeElement uid="se-bore">
      <Name><CharacterString>Bore Duplicate</CharacterString></Name>
      <ExternalElementReference uid="eer-bore-2">
        <ExternalGeometricModel uidRef="egm-plate"/>
        <Anchor>datum_b</Anchor>
      </ExternalElementReference>
    </ShapeElement>"#;
    assert!(
        base_xml.contains(bore_shape),
        "fixture must contain original se-bore shape element"
    );

    let plate = plate_with_bore_and_anchors_p21();
    let codec = StepCodec::default();

    for (label, replacement) in [
        (
            "bore_first_datum_b_second",
            format!("{bore_shape}\n{datum_b_shape}"),
        ),
        (
            "datum_b_first_bore_second",
            format!("{datum_b_shape}\n{bore_shape}"),
        ),
    ] {
        let dup_xml = base_xml.replace(bore_shape, &replacement);
        let pkg = zip_of(&[
            ("assembly.stpx", dup_xml.as_bytes()),
            ("parts/plate.stp", plate.as_bytes()),
        ]);
        let decoded = codec
            .decode_root(
                &mut Cursor::new(&pkg),
                "assembly.stpx",
                &DecodeOptions::default(),
            )
            .expect("decode duplicate shape uid");
        assert_eq!(
            validate_neutral(decoded.ir())
                .expect("validate")
                .error_count(),
            0,
            "{label}"
        );

        let dim = decoded
            .ir()
            .model
            .pmi
            .iter()
            .find(|a| matches!(&a.definition, PmiDefinition::Dimension(_)))
            .expect("diameter annotation kept");
        let pos = decoded
            .ir()
            .model
            .pmi
            .iter()
            .find(|a| matches!(&a.definition, PmiDefinition::GeometricTolerance { .. }))
            .expect("position annotation kept");

        for (ann_name, ann) in [("diameter", dim), ("position", pos)] {
            assert_eq!(ann.targets.len(), 1, "{label} {ann_name}");
            assert!(
                matches!(&ann.targets[0].entity, PmiTarget::Unresolved { .. }),
                "{label} {ann_name} must stay Unresolved, got {:?}",
                ann.targets[0].entity
            );
            assert_ne!(
                face_step_entity_of(&ann.targets[0].entity),
                Some(154),
                "{label} {ann_name} must not pick bore face"
            );
            assert_ne!(
                face_step_entity_of(&ann.targets[0].entity),
                Some(126),
                "{label} {ann_name} must not pick datum B face"
            );
        }

        let losses = &decoded.report().losses;
        assert!(
            losses.iter().any(|l| {
                l.code == StepLossCode::ContainerReferenceUnresolved.kind()
                    && l.message.contains("se-bore")
                    && l.message.contains("eer-bore")
                    && l.message.contains("bore_face")
                    && l.message.contains("eer-bore-2")
                    && l.message.contains("datum_b")
            }),
            "{label}: expected duplicate uid loss naming se-bore and both references: {losses:?}"
        );
        for affected in ["dim-bore", "gt-pos"] {
            assert!(
                losses.iter().any(|l| {
                    l.code == StepLossCode::ContainerReferenceUnresolved.kind()
                        && l.message.contains(affected)
                        && l.message.contains("se-bore")
                }),
                "{label}: expected unresolved loss naming {affected} and se-bore: {losses:?}"
            );
        }

        let (written, write_report) =
            round_trip_domain_model_xml_for_hardening(decoded.ir(), false);
        assert!(
            write_report
                .losses
                .iter()
                .any(|l| l.code == StepLossCode::ContainerReferenceUnresolved.kind()),
            "{label}: write must report unresolved target loss"
        );
        let reopened = codec
            .decode_root(
                &mut Cursor::new(&written),
                "assembly.stpx",
                &DecodeOptions::default(),
            )
            .expect("reopen written package with unresolved targets");
        for ann in &reopened.ir().model.pmi {
            if matches!(
                &ann.definition,
                PmiDefinition::Dimension(_) | PmiDefinition::GeometricTolerance { .. }
            ) {
                assert!(
                    ann.targets.iter().all(|t| !matches!(
                        t.entity,
                        PmiTarget::Face { .. } | PmiTarget::Surface { .. }
                    )),
                    "{label}: reopened annotation {:?} must not gain a face/surface target: {:?}",
                    ann.name,
                    ann.targets
                );
            }
        }
    }

    // Valid control: distinct unused UID on the second shape keeps both annotations on bore #154.
    let distinct_shape = datum_b_shape.replace("uid=\"se-bore\"", "uid=\"se-unused\"");
    let control_xml = base_xml.replace(bore_shape, &format!("{bore_shape}\n{distinct_shape}"));
    let control_pkg = zip_of(&[
        ("assembly.stpx", control_xml.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ]);
    let control_dec = codec
        .decode_root(
            &mut Cursor::new(&control_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode distinct uid control");
    assert!(
        !control_dec
            .report()
            .losses
            .iter()
            .any(|l| l.code == StepLossCode::ContainerReferenceUnresolved.kind()),
        "control must have no unresolved losses: {:?}",
        control_dec.report().losses
    );
    for ann in &control_dec.ir().model.pmi {
        if matches!(
            &ann.definition,
            PmiDefinition::Dimension(_) | PmiDefinition::GeometricTolerance { .. }
        ) {
            assert_eq!(ann.targets.len(), 1);
            assert_eq!(face_step_entity_of(&ann.targets[0].entity), Some(154));
            assert!(face_surface_is_bore_cylinder(
                control_dec.ir(),
                &ann.targets[0].entity
            ));
        }
    }
    let (control_written, _) = round_trip_domain_model_xml_for_hardening(control_dec.ir(), false);
    let control_reopened = codec
        .decode_root(
            &mut Cursor::new(&control_written),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("reopen valid control");
    for ann in &control_reopened.ir().model.pmi {
        if matches!(
            &ann.definition,
            PmiDefinition::Dimension(_) | PmiDefinition::GeometricTolerance { .. }
        ) {
            assert_eq!(ann.targets.len(), 1);
            assert!(face_surface_is_bore_cylinder(
                control_reopened.ir(),
                &ann.targets[0].entity
            ));
        }
    }

    // Separate XML document reusing local uid="se-bore" still resolves cleanly.
    let second_pkg = zip_of(&[
        ("assembly.stpx", base_xml.as_bytes()),
        ("parts/plate.stp", plate.as_bytes()),
    ]);
    let second_dec = codec
        .decode_root(
            &mut Cursor::new(&second_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode independent document");
    assert!(!second_dec
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::ContainerReferenceUnresolved.kind()));
    let second_dim = second_dec
        .ir()
        .model
        .pmi
        .iter()
        .find(|a| matches!(&a.definition, PmiDefinition::Dimension(_)))
        .expect("second doc diameter");
    assert_eq!(
        face_step_entity_of(&second_dim.targets[0].entity),
        Some(154)
    );
}

#[test]
fn ed5_pmi_duplicate_datum_and_zone_uids_fail_closed() {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header><Name>dup_datum_zone.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1"><DefaultUnit uidRef="u-mm"/></ExchangeContext>
    <Unit uid="u-mm">
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <Datum uid="dat-a"><Identification>A</Identification></Datum>
    <Datum uid="dat-b"><Identification>B</Identification></Datum>
    <Datum uid="dat-b"><Identification>B2</Identification></Datum>
    <DatumSystem uid="ds-ab">
      <Constituents>
        <DatumReference precedence="1"><Datum uidRef="dat-a"/></DatumReference>
        <DatumReference precedence="2"><Datum uidRef="dat-b"/></DatumReference>
      </Constituents>
    </DatumSystem>
    <ToleranceZone uid="tz-1"><Form>cylindrical</Form></ToleranceZone>
    <ToleranceZone uid="tz-1"><Form>spherical</Form></ToleranceZone>
    <PositionTolerance uid="gt-dup">
      <Magnitude>0.2</Magnitude>
      <ToleranceZone uidRef="tz-1"/>
      <DatumSystem uidRef="ds-ab"/>
    </PositionTolerance>
  </DataContainer>
</n0:Uos>"#
    );
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
        .expect("decode duplicate datum and zone uids");
    assert!(decoded
        .ir()
        .model
        .pmi
        .iter()
        .all(|a| !matches!(&a.definition, PmiDefinition::DatumSystem { .. })));
    let pos = decoded
        .ir()
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance { zones, .. } => Some(zones),
            _ => None,
        })
        .expect("position tolerance kept");
    assert!(
        pos.is_empty(),
        "duplicate zone uid must not bind either zone"
    );
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|l| {
        l.code == StepLossCode::PmiDatumSystemUnresolved.kind() && l.message.contains("dat-b")
    }));
    assert!(losses.iter().any(|l| {
        l.code == StepLossCode::PmiZoneUnresolved.kind() && l.message.contains("tz-1")
    }));
}

#[test]
fn ed5_pmi_diameter_partial_bounds_distinguished_from_untoleranced_and_round_trip() {
    let codec = StepCodec::default();
    let decode_diam = |tol_xml: &str| {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header><Name>diam_bounds.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1"><DefaultUnit uidRef="u-mm"/></ExchangeContext>
    <Unit uid="u-mm">
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <DiameterSize uid="d-bore">
      <NominalValue>10.0</NominalValue>
      {tol_xml}
    </DiameterSize>
  </DataContainer>
</n0:Uos>"#
        );
        let decoded = codec
            .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
            .expect("decode diameter bounds fixture");
        assert_eq!(
            validate_neutral(decoded.ir())
                .expect("validate")
                .error_count(),
            0
        );
        decoded
    };
    let find_dim = |ir: &cadmpeg_ir::CadIr| {
        ir.model
            .pmi
            .iter()
            .find_map(|a| match &a.definition {
                PmiDefinition::Dimension(d) => Some(d.clone()),
                _ => None,
            })
            .expect("diameter dimension")
    };
    let limits_of = |dim: &cadmpeg_ir::pmi::PmiDimension| {
        let nom = dim.literal_nominal().expect("nominal").value.get();
        let devs = dim
            .tolerance
            .as_ref()
            .expect("tolerance")
            .deviations()
            .expect("deviations");
        (nom + devs.lower.get(), nom + devs.upper.get())
    };
    let reopen_standalone = |ir: &cadmpeg_ir::CadIr| {
        let (bytes, _) = round_trip_domain_model_xml_for_hardening(ir, true);
        codec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("fresh decode standalone XML")
    };

    // 1. Lower -0.05, upper +0.02 on nominal 10 mm -> limits 9.95 and 10.02 mm.
    let d1 = decode_diam(
        "<PlusMinusTolerance><LowerDeviation>-0.05</LowerDeviation><UpperDeviation>0.02</UpperDeviation></PlusMinusTolerance>",
    );
    let (lo1, hi1) = limits_of(&find_dim(d1.ir()));
    assert!((lo1 - 9.95).abs() < 1e-12 && (hi1 - 10.02).abs() < 1e-12);
    let d1_rt = reopen_standalone(d1.ir());
    let (lo1_rt, hi1_rt) = limits_of(&find_dim(d1_rt.ir()));
    assert!((lo1_rt - 9.95).abs() < 1e-12 && (hi1_rt - 10.02).abs() < 1e-12);
    assert!(!d1
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()));

    // 2a. Missing upper deviation (absent element and empty element).
    for (case, tol_xml) in [
        (
            "dev_missing_upper",
            "<PlusMinusTolerance><LowerDeviation>-0.05</LowerDeviation></PlusMinusTolerance>",
        ),
        (
            "dev_empty_upper",
            "<PlusMinusTolerance><LowerDeviation>-0.05</LowerDeviation><UpperDeviation/></PlusMinusTolerance>",
        ),
    ] {
        let d = decode_diam(tol_xml);
        assert!(find_dim(d.ir()).tolerance.is_none(), "{case}");
        assert!(
            d.report().losses.iter().any(|l| {
                l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()
                    && l.message.contains("d-bore")
                    && l.message.contains("upper")
            }),
            "{case}: {:?}",
            d.report().losses
        );
        let rt = reopen_standalone(d.ir());
        assert!(find_dim(rt.ir()).tolerance.is_none(), "{case} round-trip");
    }

    // 2b. Missing lower deviation.
    let d_no_lo = decode_diam(
        "<PlusMinusTolerance><UpperDeviation>0.02</UpperDeviation></PlusMinusTolerance>",
    );
    assert!(find_dim(d_no_lo.ir()).tolerance.is_none());
    assert!(
        d_no_lo.report().losses.iter().any(|l| {
            l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()
                && l.message.contains("d-bore")
                && l.message.contains("lower")
        }),
        "{:?}",
        d_no_lo.report().losses
    );
    let d_no_lo_rt = reopen_standalone(d_no_lo.ir());
    assert!(find_dim(d_no_lo_rt.ir()).tolerance.is_none());

    // 3a. Complete Range [9.95, 10.02].
    let d_rng =
        decode_diam("<Range><LowerLimit>9.95</LowerLimit><UpperLimit>10.02</UpperLimit></Range>");
    let (lo_r, hi_r) = limits_of(&find_dim(d_rng.ir()));
    assert!((lo_r - 9.95).abs() < 1e-12 && (hi_r - 10.02).abs() < 1e-12);
    let d_rng_rt = reopen_standalone(d_rng.ir());
    let (lo_r_rt, hi_r_rt) = limits_of(&find_dim(d_rng_rt.ir()));
    assert!((lo_r_rt - 9.95).abs() < 1e-12 && (hi_r_rt - 10.02).abs() < 1e-12);

    // 3b. Partial Range: missing upper limit and missing lower limit.
    let d_rng_no_hi = decode_diam("<Range><LowerLimit>9.95</LowerLimit></Range>");
    assert!(find_dim(d_rng_no_hi.ir()).tolerance.is_none());
    assert!(
        d_rng_no_hi.report().losses.iter().any(|l| {
            l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()
                && l.message.contains("d-bore")
                && l.message.contains("upper")
        }),
        "{:?}",
        d_rng_no_hi.report().losses
    );
    let d_rng_no_lo = decode_diam("<Range><UpperLimit>10.02</UpperLimit></Range>");
    assert!(find_dim(d_rng_no_lo.ir()).tolerance.is_none());
    assert!(
        d_rng_no_lo.report().losses.iter().any(|l| {
            l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()
                && l.message.contains("d-bore")
                && l.message.contains("lower")
        }),
        "{:?}",
        d_rng_no_lo.report().losses
    );

    // 4. Explicit lower deviation 0, upper +0.02 preserves explicit zero across round-trip.
    let d_zero = decode_diam(
        "<PlusMinusTolerance><LowerDeviation>0</LowerDeviation><UpperDeviation>0.02</UpperDeviation></PlusMinusTolerance>",
    );
    let dim_zero = find_dim(d_zero.ir());
    let devs_zero = dim_zero
        .tolerance
        .as_ref()
        .expect("tolerance")
        .deviations()
        .expect("deviations");
    assert_eq!(devs_zero.lower.get(), 0.0);
    assert!((devs_zero.upper.get() - 0.02).abs() < 1e-12);
    let d_zero_rt = reopen_standalone(d_zero.ir());
    let dim_zero_rt = find_dim(d_zero_rt.ir());
    let devs_zero_rt = dim_zero_rt
        .tolerance
        .as_ref()
        .expect("tolerance")
        .deviations()
        .expect("deviations");
    assert_eq!(devs_zero_rt.lower.get(), 0.0);
    assert!((devs_zero_rt.upper.get() - 0.02).abs() < 1e-12);

    // 5. No tolerance fields -> no invented tolerance and no incomplete-pair finding.
    let d_none = decode_diam("");
    assert!(find_dim(d_none.ir()).tolerance.is_none());
    assert!(
        !d_none
            .report()
            .losses
            .iter()
            .any(|l| l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()),
        "untoleranced diameter must emit no incomplete-pair finding: {:?}",
        d_none.report().losses
    );
    let d_none_rt = reopen_standalone(d_none.ir());
    assert!(find_dim(d_none_rt.ir()).tolerance.is_none());
    assert!(!d_none_rt
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::PmiToleranceMagnitudeUnread.kind()));
}

#[test]
fn an_author_holding_a_character_without_an_xml_form_is_written_without_it() {
    let source_pkg = build_source_package();
    let decoded = StepCodec::default()
        .decode_root(
            &mut Cursor::new(&source_pkg),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode source");
    let writer = StepCodec {
        options: StepWriteOptions {
            author: "first\u{1}last".to_owned(),
            xml: StepXmlWriteOptions {
                standalone_xml: true,
                ..StepXmlWriteOptions::default()
            },
            ..StepWriteOptions::default()
        },
    };
    let plan = writer
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
        )
        .expect("plan standalone XML");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write standalone XML");
    let text = std::str::from_utf8(&bytes).expect("utf8");
    Document::parse(text).expect("the written document is well formed");
    assert!(text.contains("firstlast"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "metadata.text-characters-omitted"));
}

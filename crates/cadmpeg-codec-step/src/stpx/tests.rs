// SPDX-License-Identifier: Apache-2.0
//! Unit and boundary tests for AP242 BO-Model and Domain Model XML decoding.

use std::io::{Cursor, Write};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::DecodeFailure;
use cadmpeg_ir::ExternalDocument;

use crate::codec::StepCodec;
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::test_support::exchange::written_step;

const DM_ED3_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model";
pub(super) const DM_ED5_NS: &str =
    "https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model";
const BOM_ED2_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model";

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let len = u16::try_from(bytes.len()).expect("fixture fits in one stored DEFLATE block");
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    out.push(0x01);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(&crc32(bytes).to_le_bytes());
    out.extend_from_slice(&u32::from(len).to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

pub(super) fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut writer = zip::ZipWriter::new(Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in members {
            writer.start_file(*name, options).expect("start member");
            writer.write_all(content).expect("write member");
        }
        writer.finish().expect("finish zip");
    }
    bytes
}

fn sample_domain_model_assembly(unit_prefix: &str, unit_name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED5_NS}">
  <Header>
    <Name>gearbox.stpx</Name>
    <TimeStamp>2026-01-15T12:00:00Z</TimeStamp>
    <Author><Name>Alice</Name></Author>
    <Organization><Name>Example Corp</Name></Organization>
    <PreprocessorVersion>TestPre 1.0</PreprocessorVersion>
    <OriginatingSystem>TestCAD</OriginatingSystem>
    <Authorization>ok</Authorization>
    <Documentation>Assembly doc</Documentation>
    <Documentation>Second note</Documentation>
    <uuid5namespace>12345678-1234-5678-1234-567812345678</uuid5namespace>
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
    <Unit uid="u-ang">
      <Kind><ClassString>SI system</ClassString></Kind>
      <Name><ClassString>degree</ClassString></Name>
      <Quantity><ClassString>plane angle</ClassString></Quantity>
    </Unit>
    <File xsi:type="n0:DigitalFile" uid="df-bolt">
      <Id><Identifier uid="dfid-1" id="bolt.stp" idRoleRef="rl-1"/></Id>
      <VersionId id="A"/>
      <Locations>
        <ExternalItem uid="ei-bolt">
          <Id id="bolt.stp"/>
          <Source><Identifier uid="src-1" id="parts" idRoleRef="rl-1"/></Source>
        </ExternalItem>
      </Locations>
    </File>
    <File xsi:type="n0:DigitalFile" uid="df-nut">
      <Id id="nut-doc"/>
      <FileLocations>
        <FileLocationIdentification uid="fli-nut">
          <ExternalId>NUT-EXT</ExternalId>
          <SourceId>parts/nut.stp</SourceId>
          <SourceType>local</SourceType>
        </FileLocationIdentification>
      </FileLocations>
    </File>
    <RepresentationContext uid="rc-1" xsi:type="n0:GeometricCoordinateSpace">
      <Representations>
        <Representation uid="egm-bolt" xsi:type="n0:ExternalGeometricModel">
          <Id id="bolt.stp"/>
          <ExternalFile uidRef="df-bolt"/>
        </Representation>
        <Representation uid="rep-assy" xsi:type="n0:GeometricModel">
          <RepresentationRelationship uid="rr-nut" xsi:type="n0:GeometricRepresentationRelationshipWithCartesianTransformation">
            <Transformation uid="t-nut" xsi:type="n0:CartesianTransformation">
              <RotationMatrix>0 -1 0 1 0 0 0 0 1</RotationMatrix>
              <TranslationVector>1.0 2.0 3.0</TranslationVector>
            </Transformation>
          </RepresentationRelationship>
          <RepresentationRelationship uid="rr-pair" xsi:type="n0:GeometricRepresentationRelationshipWithPlacementTransformation">
            <Origin uidRef="ap-origin"/>
            <Target uidRef="ap-target"/>
          </RepresentationRelationship>
        </Representation>
      </Representations>
      <Items>
        <RepresentationItem uid="ap-origin" xsi:type="n0:AxisPlacement">
          <Position>0.0,0.0,0.0</Position>
          <Axis>0.0,0.0,1.0</Axis>
          <RefDirection>1.0,0.0,0.0</RefDirection>
        </RepresentationItem>
        <RepresentationItem uid="ap-target" xsi:type="n0:AxisPlacement">
          <Position>10.0,20.0,30.0</Position>
          <Axis>0.0,0.0,1.0</Axis>
          <RefDirection>0.0,1.0,0.0</RefDirection>
        </RepresentationItem>
      </Items>
      <DimensionCount>3</DimensionCount>
    </RepresentationContext>
    <Part uid="p-assy">
      <Id id="ASSY-1"/>
      <Name><CharacterString>Top Assembly</CharacterString></Name>
      <PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-assy">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-assy" xsi:type="n0:AssemblyDefinition">
              <Description><CharacterString>Main assy view</CharacterString></Description>
              <ViewOccurrenceRelationship uid="nauo-bolt" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="bolt.1"/>
                <Related uidRef="occ-bolt"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <CartesianTransformation uid="ct-bolt">
                    <RotationMatrix>1 0 0 0 0 -1 0 1 0</RotationMatrix>
                    <TranslationVector>4.0 5.0 6.0</TranslationVector>
                  </CartesianTransformation>
                </Placement>
              </ViewOccurrenceRelationship>
              <ViewOccurrenceRelationship uid="nauo-nut" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="nut.1"/>
                <Related uidRef="occ-nut"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <GeometricRepresentationRelationship uidRef="rr-nut"/>
                </Placement>
              </ViewOccurrenceRelationship>
              <ViewOccurrenceRelationship uid="nauo-bolt-pair" xsi:type="n0:NextAssemblyOccurrenceUsage">
                <Id id="bolt.2"/>
                <Related uidRef="occ-bolt"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <GeometricRepresentationRelationship uidRef="rr-pair"/>
                </Placement>
              </ViewOccurrenceRelationship>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <Part uid="p-bolt">
      <Id id="BOLT-1"/>
      <Name><CharacterString>Hex Bolt</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-bolt">
          <Id id="B"/>
          <Views>
            <PartView uid="pvv-bolt">
              <DefiningGeometry uidRef="egm-bolt"/>
              <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-bolt">
                <Id id="bolt.1"/>
              </Occurrence>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <Part uid="p-nut">
      <Id id="NUT-1"/>
      <Name><CharacterString>Hex Nut</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-nut">
          <Id id="C"/>
          <Views>
            <PartView uid="pvv-nut">
              <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-nut">
                <Id id="nut.1"/>
              </Occurrence>
              <DocumentAssignment uid="da-nut">
                <AssignedDocument uidRef="df-nut"/>
                <Role><ClassString>mandatory</ClassString></Role>
              </DocumentAssignment>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <SurfaceAppearance uid="sa-1"/>
  </DataContainer>
</n0:Uos>"#
    )
}

#[test]
fn domain_model_assembly_decodes_header_units_placements_and_external_links() {
    let xml = sample_domain_model_assembly("", "metre");
    let codec = StepCodec::default();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, xml.as_bytes()),
        Confidence::Medium
    );

    let decoded = codec
        .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
        .expect("decode domain model XML");
    let ir = decoded.ir();
    assert_eq!(
        validate_neutral(ir).expect("validate").error_count(),
        0,
        "{:?}",
        validate_neutral(ir)
    );

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:ap242-domain-model-xml"
    );
    assert_eq!(
        source.attributes.get("file_name.name").map(String::as_str),
        Some("gearbox.stpx")
    );
    assert_eq!(
        source
            .attributes
            .get("file_name.author")
            .map(String::as_str),
        Some("Alice")
    );
    assert_eq!(
        source
            .attributes
            .get("file_name.organization")
            .map(String::as_str),
        Some("Example Corp")
    );
    assert_eq!(
        source
            .attributes
            .get("header.documentation")
            .map(String::as_str),
        Some("Assembly doc")
    );
    assert_eq!(
        source
            .attributes
            .get("header.documentation.1")
            .map(String::as_str),
        Some("Second note")
    );
    assert_eq!(
        source
            .attributes
            .get("header.uuid5namespace")
            .map(String::as_str),
        Some("12345678-1234-5678-1234-567812345678")
    );

    let assy = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("ASSY-1"))
        .expect("assembly def");
    assert_eq!(assy.kind, Some(ProductDefinitionKind::Assembly));
    assert!(assy.is_root());
    assert_eq!(assy.description.as_deref(), Some("Main assy view"));
    assert_eq!(assy.occurrences.len(), 3);
    assert_eq!(assy.units.as_ref().map(|u| u.length), Some(UnitSymbol::M));
    assert_eq!(
        assy.units.as_ref().and_then(|u| u.angle),
        Some(UnitSymbol::Deg)
    );

    let bolt = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("BOLT-1"))
        .expect("bolt def");
    assert_eq!(bolt.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(
        bolt.storage,
        Storage::External(ExternalDocument {
            path: NonBlankString::new("parts/bolt.stp"),
            version: NonBlankString::new("A"),
            ..ExternalDocument::new()
        })
    );

    let nut = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("NUT-1"))
        .expect("nut def");
    assert_eq!(
        nut.storage,
        Storage::External(ExternalDocument {
            path: NonBlankString::new("parts/nut.stp"),
            document_id: NonBlankString::new("NUT-EXT"),
            ..ExternalDocument::new()
        })
    );

    // Check row-major CartesianTransformation + metre->mm scale (1000x).
    let occ_bolt = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.1"))
        .expect("bolt.1 occurrence");
    let rows = occ_bolt.transform.expect("transform").affine_rows();
    assert_eq!(rows[0], [1.0, 0.0, 0.0, 4000.0]);
    assert_eq!(rows[1], [0.0, 0.0, -1.0, 5000.0]);
    assert_eq!(rows[2], [0.0, 1.0, 0.0, 6000.0]);

    // Check RepresentationRelationshipWithCartesianTransformation.
    let occ_nut = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("nut.1"))
        .expect("nut.1 occurrence");
    let nut_rows = occ_nut.transform.expect("transform").affine_rows();
    assert_eq!(nut_rows[0], [0.0, -1.0, 0.0, 1000.0]);
    assert_eq!(nut_rows[1], [1.0, 0.0, 0.0, 2000.0]);
    assert_eq!(nut_rows[2], [0.0, 0.0, 1.0, 3000.0]);

    // Check GeometricRepresentationRelationshipWithPlacementTransformation.
    let occ_pair = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.2"))
        .expect("bolt.2 occurrence");
    let pair_rows = occ_pair.transform.expect("transform").affine_rows();
    assert_eq!(pair_rows[0], [0.0, -1.0, 0.0, 10_000.0]);
    assert_eq!(pair_rows[1], [1.0, 0.0, 0.0, 20_000.0]);
    assert_eq!(pair_rows[2], [0.0, 0.0, 1.0, 30_000.0]);

    // Unsupported SurfaceAppearance is reported as opaque.
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind()));
}

#[test]
fn single_external_part_root_is_wrapped_in_document_root() {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="{BOM_ED2_NS}">
  <Header><Name>single.stpx</Name></Header>
  <DataContainer xsi:type="AP242DataContainer">
    <File xsi:type="DigitalFile" uid="f-1">
      <Locations>
        <ExternalItem uid="ei-1"><Id id="widget.stp"/></ExternalItem>
      </Locations>
    </File>
    <Part uid="p-1">
      <Id id="W-1"/>
      <Name><CharacterString>Widget</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-1">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-1">
              <DocumentAssignment uid="da-1">
                <AssignedDocument uidRef="f-1"/>
                <Role><ClassString>mandatory</ClassString></Role>
              </DocumentAssignment>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
  </DataContainer>
</Uos>"#
    );
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
        .expect("decode single external part");
    let ir = decoded.ir();
    assert_eq!(
        validate_neutral(ir).expect("validate").error_count(),
        0,
        "{:?}",
        validate_neutral(ir)
    );
    assert_eq!(ir.model.product_definitions.len(), 2);
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("document root");
    assert_eq!(root.occurrences.len(), 1);
    let part = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("W-1"))
        .expect("widget");
    assert_eq!(
        part.storage,
        Storage::External(ExternalDocument::path("widget.stp"))
    );
}

#[test]
fn assembly_with_external_link_keeps_components_and_charges_loss() {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="{DM_ED5_NS}">
  <Header><Name>hybrid.stpx</Name></Header>
  <DataContainer xsi:type="AP242DataContainer">
    <File xsi:type="DigitalFile" uid="f-assy"><Id id="assy.stp"/></File>
    <Part uid="p-assy">
      <Id id="A-1"/>
      <Name><CharacterString>Hybrid</CharacterString></Name>
      <PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-assy">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-assy" xsi:type="AssemblyDefinition">
              <DocumentAssignment uid="da-1">
                <AssignedDocument uidRef="f-assy"/>
                <Role><ClassString>mandatory</ClassString></Role>
              </DocumentAssignment>
              <ViewOccurrenceRelationship uid="u-1" xsi:type="NextAssemblyOccurrenceUsage">
                <Related uidRef="occ-c"/>
                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
                <Placement>
                  <CartesianTransformation>
                    <RotationMatrix>1 0 0 0 1 0 0 0 1</RotationMatrix>
                    <TranslationVector>5 0 0</TranslationVector>
                  </CartesianTransformation>
                </Placement>
              </ViewOccurrenceRelationship>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
    <Part uid="p-c">
      <Id id="C-1"/>
      <Name><CharacterString>Child</CharacterString></Name>
      <PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions>
        <PartVersion uid="pv-c">
          <Id id="1"/>
          <Views>
            <PartView uid="pvv-c">
              <Occurrence xsi:type="SingleOccurrence" uid="occ-c"><Id id="c.1"/></Occurrence>
            </PartView>
          </Views>
        </PartVersion>
      </Versions>
    </Part>
  </DataContainer>
</Uos>"#
    );
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
        .expect("decode hybrid assembly");
    assert_eq!(
        validate_neutral(decoded.ir())
            .expect("validate")
            .error_count(),
        0
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::ExternalLinkBesideComponents.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::DocumentLengthUnitAssumed.kind()));
    assert_eq!(decoded.ir().model.attributes.len(), 1);
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
}

#[test]
fn gzip_and_zip_stpxz_packages_detect_inspect_and_decode() {
    let xml =
        sample_domain_model_assembly("<Prefix><ClassString>milli</ClassString></Prefix>", "metre");
    let codec = StepCodec::default();
    let gz = gzip(xml.as_bytes());
    let z_single = zip_of(&[("gearbox.stpx", xml.as_bytes())]);
    let z_index = zip_of(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"nested/gearbox.stpx\"\n",
        ),
        ("nested/gearbox.stpx", xml.as_bytes()),
    ]);

    for package in [&gz, &z_single, &z_index] {
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&codec, package),
            Confidence::Medium
        );
        let summary = codec
            .inspect(&mut Cursor::new(package), &InspectOptions::default())
            .expect("inspect packaged stpx");
        assert_eq!(
            summary
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "step:ap242-domain-model-xml"
        );
        let decoded = codec
            .decode(&mut Cursor::new(package), &DecodeOptions::default())
            .expect("decode packaged stpx");
        assert_eq!(
            validate_neutral(decoded.ir())
                .expect("validate")
                .error_count(),
            0
        );
        assert_eq!(decoded.ir().model.occurrences.len(), 3);
    }
}

#[test]
fn cyclic_assembly_and_malformed_xml_are_bounded() {
    let cyclic = format!(
        r#"<Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="{DM_ED5_NS}">
  <Header><Name>cycle.stpx</Name></Header>
  <DataContainer xsi:type="AP242DataContainer">
    <Part uid="p-r"><Id id="R"/><Name><CharacterString>R</CharacterString></Name><PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-r"><Id id="1"/><Views>
        <PartView uid="v-r" xsi:type="AssemblyDefinition">
          <ViewOccurrenceRelationship uid="u-ra" xsi:type="NextAssemblyOccurrenceUsage">
            <Related uidRef="v-a"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
          </ViewOccurrenceRelationship>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
    <Part uid="p-a"><Id id="A"/><Name><CharacterString>A</CharacterString></Name><PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-a"><Id id="1"/><Views>
        <PartView uid="v-a" xsi:type="AssemblyDefinition">
          <ViewOccurrenceRelationship uid="u-ab" xsi:type="NextAssemblyOccurrenceUsage">
            <Related uidRef="v-b"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
          </ViewOccurrenceRelationship>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
    <Part uid="p-b"><Id id="B"/><Name><CharacterString>B</CharacterString></Name><PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-b"><Id id="1"/><Views>
        <PartView uid="v-b" xsi:type="AssemblyDefinition">
          <ViewOccurrenceRelationship uid="u-ba" xsi:type="NextAssemblyOccurrenceUsage">
            <Related uidRef="v-a"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
          </ViewOccurrenceRelationship>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
  </DataContainer>
</Uos>"#
    );
    let codec = StepCodec::default();
    let decoded = codec
        .decode(
            &mut Cursor::new(cyclic.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("cycle does not loop forever");
    assert_eq!(
        validate_neutral(decoded.ir())
            .expect("validate")
            .error_count(),
        0
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::DecodeWarning.kind()));

    let malformed = format!("<Uos xmlns='{DM_ED5_NS}'><Header><Name>unclosed</Uos>");
    let err = codec
        .decode(
            &mut Cursor::new(malformed.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect_err("malformed XML rejected");
    assert!(
        matches!(err, DecodeFailure::Codec(CodecError::Malformed(_))),
        "{err:?}"
    );

    let dtd = format!("<!DOCTYPE Uos><Uos xmlns='{DM_ED5_NS}'/>");
    let err = codec
        .decode(&mut Cursor::new(dtd.as_bytes()), &DecodeOptions::default())
        .expect_err("DTD rejected");
    assert!(
        matches!(err, DecodeFailure::Codec(CodecError::Malformed(_))),
        "{err:?}"
    );
}

pub(super) fn plate_with_bore_p21() -> &'static str {
    r"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Plate with 10mm bore'),'2;1');
FILE_NAME('plate.stp','2026-01-15T12:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }'));
ENDSEC;
DATA;
#1 = APPLICATION_CONTEXT('managed model based 3d engineering');
#2 = APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2020,#1);
#3 = PRODUCT_CONTEXT('',#1,'mechanical');
#4 = PRODUCT('PLATE-1','Plate','',(#3));
#5 = PRODUCT_DEFINITION_FORMATION('B','',#4);
#6 = PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#7 = PRODUCT_DEFINITION('design','',#5,#6);
#8 = PRODUCT_DEFINITION_SHAPE('','',#7);
#9 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#10 = ( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );
#11 = ( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() );
#12 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#9,'distance_accuracy_value','maximum model space distance');
#13 = ( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#9,#10,#11)) REPRESENTATION_CONTEXT('Context3D','3D') );
#14 = CARTESIAN_POINT('',(0.,0.,0.));
#15 = CARTESIAN_POINT('',(40.,0.,0.));
#16 = CARTESIAN_POINT('',(40.,20.,0.));
#17 = CARTESIAN_POINT('',(0.,20.,0.));
#18 = CARTESIAN_POINT('',(0.,0.,10.));
#19 = CARTESIAN_POINT('',(40.,0.,10.));
#20 = CARTESIAN_POINT('',(40.,20.,10.));
#21 = CARTESIAN_POINT('',(0.,20.,10.));
#22 = CARTESIAN_POINT('',(25.,10.,0.));
#23 = CARTESIAN_POINT('',(15.,10.,0.));
#24 = CARTESIAN_POINT('',(25.,10.,10.));
#25 = CARTESIAN_POINT('',(15.,10.,10.));
#26 = VERTEX_POINT('',#14);
#27 = VERTEX_POINT('',#15);
#28 = VERTEX_POINT('',#16);
#29 = VERTEX_POINT('',#17);
#30 = VERTEX_POINT('',#18);
#31 = VERTEX_POINT('',#19);
#32 = VERTEX_POINT('',#20);
#33 = VERTEX_POINT('',#21);
#34 = VERTEX_POINT('',#22);
#35 = VERTEX_POINT('',#23);
#36 = VERTEX_POINT('',#24);
#37 = VERTEX_POINT('',#25);
#38 = DIRECTION('',(1.,0.,0.));
#39 = DIRECTION('',(0.,1.,0.));
#40 = DIRECTION('',(0.,0.,1.));
#41 = DIRECTION('',(-1.,0.,0.));
#42 = DIRECTION('',(0.,-1.,0.));
#43 = DIRECTION('',(0.,0.,-1.));
#44 = VECTOR('',#38,1.);
#45 = VECTOR('',#39,1.);
#46 = VECTOR('',#40,1.);
#47 = LINE('',#14,#44);
#48 = LINE('',#15,#45);
#49 = LINE('',#16,#44);
#50 = LINE('',#17,#45);
#51 = LINE('',#18,#44);
#52 = LINE('',#19,#45);
#53 = LINE('',#20,#44);
#54 = LINE('',#21,#45);
#55 = LINE('',#14,#46);
#56 = LINE('',#15,#46);
#57 = LINE('',#16,#46);
#58 = LINE('',#17,#46);
#59 = LINE('',#22,#46);
#60 = LINE('',#23,#46);
#61 = CARTESIAN_POINT('',(20.,10.,0.));
#62 = CARTESIAN_POINT('',(20.,10.,10.));
#63 = AXIS2_PLACEMENT_3D('',#61,#40,#38);
#64 = AXIS2_PLACEMENT_3D('',#62,#40,#38);
#65 = CIRCLE('',#63,5.);
#66 = CIRCLE('',#64,5.);
#67 = EDGE_CURVE('',#26,#27,#47,.T.);
#68 = EDGE_CURVE('',#27,#28,#48,.T.);
#69 = EDGE_CURVE('',#28,#29,#49,.T.);
#70 = EDGE_CURVE('',#29,#26,#50,.T.);
#71 = EDGE_CURVE('',#30,#31,#51,.T.);
#72 = EDGE_CURVE('',#31,#32,#52,.T.);
#73 = EDGE_CURVE('',#32,#33,#53,.T.);
#74 = EDGE_CURVE('',#33,#30,#54,.T.);
#75 = EDGE_CURVE('',#26,#30,#55,.T.);
#76 = EDGE_CURVE('',#27,#31,#56,.T.);
#77 = EDGE_CURVE('',#28,#32,#57,.T.);
#78 = EDGE_CURVE('',#29,#33,#58,.T.);
#79 = EDGE_CURVE('',#34,#35,#65,.T.);
#80 = EDGE_CURVE('',#35,#34,#65,.T.);
#81 = EDGE_CURVE('',#36,#37,#66,.T.);
#82 = EDGE_CURVE('',#37,#36,#66,.T.);
#83 = EDGE_CURVE('',#34,#36,#59,.T.);
#84 = EDGE_CURVE('',#35,#37,#60,.T.);
#85 = AXIS2_PLACEMENT_3D('',#14,#40,#38);
#86 = AXIS2_PLACEMENT_3D('',#18,#40,#38);
#87 = AXIS2_PLACEMENT_3D('',#14,#39,#38);
#88 = AXIS2_PLACEMENT_3D('',#15,#38,#39);
#89 = AXIS2_PLACEMENT_3D('',#17,#39,#38);
#90 = AXIS2_PLACEMENT_3D('',#14,#38,#39);
#91 = PLANE('',#85);
#92 = PLANE('',#86);
#93 = PLANE('',#87);
#94 = PLANE('',#88);
#95 = PLANE('',#89);
#96 = PLANE('',#90);
#97 = CYLINDRICAL_SURFACE('',#63,5.);
#98 = ORIENTED_EDGE('',*,*,#70,.F.);
#99 = ORIENTED_EDGE('',*,*,#69,.F.);
#100 = ORIENTED_EDGE('',*,*,#68,.F.);
#101 = ORIENTED_EDGE('',*,*,#67,.F.);
#102 = EDGE_LOOP('',(#98,#99,#100,#101));
#103 = FACE_OUTER_BOUND('',#102,.T.);
#104 = ORIENTED_EDGE('',*,*,#79,.T.);
#105 = ORIENTED_EDGE('',*,*,#80,.T.);
#106 = EDGE_LOOP('',(#104,#105));
#107 = FACE_BOUND('',#106,.T.);
#108 = ADVANCED_FACE('',(#103,#107),#91,.F.);
#109 = ORIENTED_EDGE('',*,*,#71,.T.);
#110 = ORIENTED_EDGE('',*,*,#72,.T.);
#111 = ORIENTED_EDGE('',*,*,#73,.T.);
#112 = ORIENTED_EDGE('',*,*,#74,.T.);
#113 = EDGE_LOOP('',(#109,#110,#111,#112));
#114 = FACE_OUTER_BOUND('',#113,.T.);
#115 = ORIENTED_EDGE('',*,*,#82,.F.);
#116 = ORIENTED_EDGE('',*,*,#81,.F.);
#117 = EDGE_LOOP('',(#115,#116));
#118 = FACE_BOUND('',#117,.T.);
#119 = ADVANCED_FACE('',(#114,#118),#92,.T.);
#120 = ORIENTED_EDGE('',*,*,#67,.T.);
#121 = ORIENTED_EDGE('',*,*,#76,.T.);
#122 = ORIENTED_EDGE('',*,*,#71,.F.);
#123 = ORIENTED_EDGE('',*,*,#75,.F.);
#124 = EDGE_LOOP('',(#120,#121,#122,#123));
#125 = FACE_OUTER_BOUND('',#124,.T.);
#126 = ADVANCED_FACE('',(#125),#93,.F.);
#127 = ORIENTED_EDGE('',*,*,#68,.T.);
#128 = ORIENTED_EDGE('',*,*,#77,.T.);
#129 = ORIENTED_EDGE('',*,*,#72,.F.);
#130 = ORIENTED_EDGE('',*,*,#76,.F.);
#131 = EDGE_LOOP('',(#127,#128,#129,#130));
#132 = FACE_OUTER_BOUND('',#131,.T.);
#133 = ADVANCED_FACE('',(#132),#94,.T.);
#134 = ORIENTED_EDGE('',*,*,#69,.T.);
#135 = ORIENTED_EDGE('',*,*,#78,.T.);
#136 = ORIENTED_EDGE('',*,*,#73,.F.);
#137 = ORIENTED_EDGE('',*,*,#77,.F.);
#138 = EDGE_LOOP('',(#134,#135,#136,#137));
#139 = FACE_OUTER_BOUND('',#138,.T.);
#140 = ADVANCED_FACE('',(#139),#95,.T.);
#141 = ORIENTED_EDGE('',*,*,#70,.T.);
#142 = ORIENTED_EDGE('',*,*,#75,.T.);
#143 = ORIENTED_EDGE('',*,*,#74,.F.);
#144 = ORIENTED_EDGE('',*,*,#78,.F.);
#145 = EDGE_LOOP('',(#141,#142,#143,#144));
#146 = FACE_OUTER_BOUND('',#145,.T.);
#147 = ADVANCED_FACE('',(#146),#96,.F.);
#148 = ORIENTED_EDGE('',*,*,#79,.F.);
#149 = ORIENTED_EDGE('',*,*,#83,.T.);
#150 = ORIENTED_EDGE('',*,*,#81,.T.);
#151 = ORIENTED_EDGE('',*,*,#84,.F.);
#152 = EDGE_LOOP('',(#148,#149,#150,#151));
#153 = FACE_OUTER_BOUND('',#152,.T.);
#154 = ADVANCED_FACE('',(#153),#97,.F.);
#155 = ORIENTED_EDGE('',*,*,#80,.F.);
#156 = ORIENTED_EDGE('',*,*,#84,.T.);
#157 = ORIENTED_EDGE('',*,*,#82,.T.);
#158 = ORIENTED_EDGE('',*,*,#83,.F.);
#159 = EDGE_LOOP('',(#155,#156,#157,#158));
#160 = FACE_OUTER_BOUND('',#159,.T.);
#161 = ADVANCED_FACE('',(#160),#97,.F.);
#162 = MANIFOLD_SOLID_BREP('Plate',#163);
#163 = CLOSED_SHELL('',(#108,#119,#126,#133,#140,#147,#154,#161));
#164 = ADVANCED_BREP_SHAPE_REPRESENTATION('',(#162),#13);
#165 = SHAPE_DEFINITION_REPRESENTATION(#8,#164);
ENDSEC;
END-ISO-10303-21;
"
}

fn dm_ed3_plate_assembly_xml(plate_path: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED3_NS}">
  <Header>
    <Name>assembly.stpx</Name>
    <TimeStamp>2026-01-15T12:00:00Z</TimeStamp>
  </Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1">
      <DefaultUnit uidRef="u-mm"/>
    </ExchangeContext>
    <Unit uid="u-mm">
      <Kind><ClassString>SI system</ClassString></Kind>
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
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
                    <TranslationVector>80.0 0.0 0.0</TranslationVector>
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
  </DataContainer>
</n0:Uos>"#
    )
}

fn has_bore_cylinder_radius_5(ir: &cadmpeg_ir::CadIr) -> bool {
    ir.geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Cylinder(cylinder))
                if (cylinder.radius().get() - 5.0).abs() < 1e-6
        )
    })
}

pub(super) fn sorted_occurrence_translations(
    ir: &cadmpeg_ir::CadIr,
    proto: &cadmpeg_ir::ids::ProductDefinitionId,
) -> Vec<[f64; 3]> {
    let mut positions: Vec<[f64; 3]> = ir
        .model
        .occurrences
        .iter()
        .filter(|occ| &occ.prototype == proto)
        .map(|occ| {
            let rows = occ.transform.expect("occurrence transform").affine_rows();
            [rows[0][3], rows[1][3], rows[2][3]]
        })
        .collect();
    positions.sort_by(|a, b| a[0].total_cmp(&b[0]));
    positions
}

#[test]
fn schema_version_is_recorded_independently_for_bo_and_domain_models() {
    let codec = StepCodec::default();
    let cases = [
        (
            "http://standards.iso.org/iso/ts/10303/-3001/-ed-1/tech/xml-schema/bo_model",
            "step:ap242-bo-model-xml",
            "bo_model",
            "10303-3001-ed-1",
        ),
        (
            BOM_ED2_NS,
            "step:ap242-bo-model-xml",
            "bo_model",
            "10303-3001-ed-2",
        ),
        (
            "http://standards.iso.org/iso/ts/10303/-4442/-ed-1/tech/xml-schema/domain_model",
            "step:ap242-domain-model-xml",
            "domain_model",
            "10303-4442-ed-1",
        ),
        (
            DM_ED3_NS,
            "step:ap242-domain-model-xml",
            "domain_model",
            "10303-4442-ed-3",
        ),
        (
            "https://standards.iso.org/iso/ts/10303/-4442/ed-4/tech/xml-schema/domain_model",
            "step:ap242-domain-model-xml",
            "domain_model",
            "10303-4442-ed-4",
        ),
        (
            DM_ED5_NS,
            "step:ap242-domain-model-xml",
            "domain_model",
            "10303-4442-ed-5",
        ),
    ];

    for (namespace, dialect, model, version) in cases {
        let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><Uos xmlns="{namespace}"/>"#);
        let decoded = codec
            .decode(&mut Cursor::new(xml.as_bytes()), &DecodeOptions::default())
            .expect("decode AP242 XML");
        let source = decoded.ir().source.as_ref().expect("source meta");
        assert_eq!(
            source
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            dialect
        );
        assert_eq!(
            source
                .attributes
                .get("xml_schema_model")
                .map(String::as_str),
            Some(model)
        );
        assert_eq!(
            source
                .attributes
                .get("xml_schema_version")
                .map(String::as_str),
            Some(version)
        );
        assert_eq!(
            source
                .attributes
                .get("xml_root_namespace")
                .map(String::as_str),
            Some(namespace)
        );
    }

    // Generic Part 28 XML remains a separate, unsupported dialect.
    let part28 = b"<?xml version='1.0'?><iso_10303_28 xmlns='urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:common'/>";
    let err = codec
        .decode(
            &mut Cursor::new(part28.as_slice()),
            &DecodeOptions::default(),
        )
        .expect_err("Part 28 XML stays refused");
    assert!(
        matches!(
            err,
            DecodeFailure::Codec(CodecError::UnsupportedDialect { .. })
        ),
        "{err:?}"
    );
}

#[test]
fn linked_part21_plate_with_bore_resolves_and_round_trips_through_part21() {
    let xml = dm_ed3_plate_assembly_xml("parts/plate.stp");
    let package = zip_of(&[
        ("assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate_with_bore_p21().as_bytes()),
    ]);

    let codec = StepCodec::default();
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&package),
            "assembly.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode packaged assembly with linked Part 21 part");
    let stpa_package = zip_of(&[
        ("stpa.ini", b"[root files]\nNames = \"assembly.stpx\"\n"),
        ("assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate_with_bore_p21().as_bytes()),
    ]);
    let stpa_decoded = codec
        .decode(&mut Cursor::new(&stpa_package), &DecodeOptions::default())
        .expect("decode stpa.ini packaged assembly with linked Part 21 part");
    assert_eq!(stpa_decoded.ir().geometry.bodies.len(), 1);
    let ir = decoded.ir();
    assert_eq!(
        validate_neutral(ir).expect("validate").error_count(),
        0,
        "{:?}",
        validate_neutral(ir)
    );

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("xml_schema_version")
            .map(String::as_str),
        Some("10303-4442-ed-3")
    );
    assert_eq!(ir.geometry.bodies.len(), 1, "bore body must not be doubled");
    assert!(has_bore_cylinder_radius_5(ir), "expected Ø10 bore cylinder");

    let assy = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("ASSY-1"))
        .expect("assembly def");
    assert_eq!(assy.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(assy.occurrences.len(), 2);

    let plate = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
        .expect("plate def");
    assert_eq!(plate.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(plate.bodies.len(), 1);
    assert_eq!(plate.units.as_ref().map(|u| u.length), Some(UnitSymbol::Mm));
    assert_eq!(
        plate
            .bom_properties
            .get(&cadmpeg_core::nonblank_literal!("part_version")),
        Some(&"B".to_owned())
    );
    assert_eq!(
        plate
            .bom_properties
            .get(&cadmpeg_core::nonblank_literal!("part_view")),
        Some(&"design".to_owned())
    );
    assert!(matches!(
        &plate.storage,
        Storage::File {
            document,
            source: Some(_),
        } if document.path.as_ref().map(NonBlankString::as_str) == Some("parts/plate.stp")
            && document.version.as_ref().map(NonBlankString::as_str) == Some("B")
    ));
    assert_eq!(
        sorted_occurrence_translations(ir, &plate.id),
        vec![[0.0, 0.0, 0.0], [80.0, 0.0, 0.0]]
    );

    // Export to STEP Part 21 (AP242 E2 and E3) and decode back.
    for schema in [StepSchema::Ap242Edition2, StepSchema::Ap242Edition3] {
        let (exported, _report) = written_step(ir, schema);
        let back = codec
            .decode(
                &mut Cursor::new(exported.as_bytes()),
                &DecodeOptions::default(),
            )
            .expect("re-read exported STEP Part 21");
        let ir2 = back.ir();
        assert_eq!(
            validate_neutral(ir2)
                .expect("validate round-trip")
                .error_count(),
            0,
            "{schema:?}: {:?}",
            validate_neutral(ir2)
        );
        assert_eq!(
            ir2.geometry.bodies.len(),
            1,
            "{schema:?}: round-trip must not double bodies"
        );
        assert!(
            has_bore_cylinder_radius_5(ir2),
            "{schema:?}: round-trip must keep Ø10 bore cylinder"
        );

        let plate2 = ir2
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
            .expect("round-trip plate def");
        assert_eq!(plate2.bodies.len(), 1);
        assert_eq!(
            plate2.units.as_ref().map(|u| u.length),
            Some(UnitSymbol::Mm),
            "{schema:?}"
        );
        assert_eq!(
            sorted_occurrence_translations(ir2, &plate2.id),
            vec![[0.0, 0.0, 0.0], [80.0, 0.0, 0.0]],
            "{schema:?}"
        );
        let assy2 = ir2
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("ASSY-1"))
            .expect("round-trip assembly def");
        assert_eq!(assy2.occurrences.len(), 2, "{schema:?}");
        assert!(
            ir2.model.attributes.iter().any(|attr| {
                attr.name == "part_version"
                    && matches!(
                        attr.values.first(),
                        Some(Some(cadmpeg_ir::attributes::AttributeValue::String(v))) if v == "B"
                    )
            }),
            "{schema:?}: expected part_version=B attribute on round-trip"
        );
    }
}

#[test]
fn nested_root_resolves_relative_part_and_deduplicates_duplicate_views() {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{DM_ED3_NS}">
  <Header><Name>assy/assembly.stpx</Name></Header>
  <DataContainer xsi:type="n0:AP242DataContainer">
    <ExchangeContext uid="ec-1"><DefaultUnit uidRef="u-mm"/></ExchangeContext>
    <Unit uid="u-mm">
      <Kind><ClassString>SI system</ClassString></Kind>
      <Name><ClassString>metre</ClassString></Name>
      <Prefix><ClassString>milli</ClassString></Prefix>
      <Quantity><ClassString>length</ClassString></Quantity>
    </Unit>
    <File xsi:type="n0:DigitalFile" uid="df-plate">
      <Id id="plate.stp"/>
      <FileLocations>
        <FileLocationIdentification uid="fli-plate">
          <SourceId>../parts/plate.stp</SourceId>
        </FileLocationIdentification>
      </FileLocations>
    </File>
    <RepresentationContext uid="rc-1" xsi:type="n0:GeometricCoordinateSpace">
      <Representations>
        <Representation uid="egm-plate" xsi:type="n0:ExternalGeometricModel">
          <ExternalFile uidRef="df-plate"/>
        </Representation>
      </Representations>
      <DimensionCount>3</DimensionCount>
    </RepresentationContext>
    <Part uid="p-assy"><Id id="ASSY-1"/><PartTypes><ClassString>assembly</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-assy"><Id id="1"/><Views>
        <PartView uid="pvv-assy" xsi:type="n0:AssemblyDefinition">
          <ViewOccurrenceRelationship uid="u-1" xsi:type="n0:NextAssemblyOccurrenceUsage">
            <Related uidRef="occ-1"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
          </ViewOccurrenceRelationship>
          <ViewOccurrenceRelationship uid="u-2" xsi:type="n0:NextAssemblyOccurrenceUsage">
            <Related uidRef="occ-2"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType>
          </ViewOccurrenceRelationship>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
    <Part uid="p-1"><Id id="PLATE-A"/><PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-1"><Id id="B"/><Views>
        <PartView uid="pvv-1"><DefiningGeometry uidRef="egm-plate"/>
          <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-1"><Id id="a.1"/></Occurrence>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
    <Part uid="p-2"><Id id="PLATE-B"/><PartTypes><ClassString>part</ClassString></PartTypes>
      <Versions><PartVersion uid="pv-2"><Id id="B"/><Views>
        <PartView uid="pvv-2"><DefiningGeometry uidRef="egm-plate"/>
          <Occurrence xsi:type="n0:SingleOccurrence" uid="occ-2"><Id id="b.1"/></Occurrence>
        </PartView>
      </Views></PartVersion></Versions>
    </Part>
  </DataContainer>
</n0:Uos>"#
    );
    let package = zip_of(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"assy/assembly.stpx\"\n",
        ),
        ("assy/assembly.stpx", xml.as_bytes()),
        ("parts/plate.stp", plate_with_bore_p21().as_bytes()),
    ]);
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(&package), &DecodeOptions::default())
        .expect("decode nested assembly with duplicate member refs");
    let ir = decoded.ir();
    let report = validate_neutral(ir).expect("validate");
    assert_eq!(
        report.error_count(),
        0,
        "{:?}",
        report.findings.iter().take(12).collect::<Vec<_>>()
    );
    assert_eq!(
        ir.geometry.bodies.len(),
        1,
        "shared member must not be decoded or attached twice"
    );
    let plate_a = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("PLATE-A"))
        .expect("PLATE-A");
    assert_eq!(plate_a.bodies.len(), 1);
    let plate_b = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.part_number.as_deref() == Some("PLATE-B"))
        .expect("PLATE-B");
    assert!(matches!(plate_b.storage, Storage::External(_)));
    assert!(plate_b.bodies.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::DecodeWarning.kind()
            && loss.message.contains("parts/plate.stp")
            && loss.message.contains("not duplicated")
    }));
}

#[test]
fn missing_and_standalone_external_references_keep_structure_and_name_resource() {
    let xml = dm_ed3_plate_assembly_xml("parts/plate.stp");
    let missing_pkg = zip_of(&[("assembly.stpx", xml.as_bytes())]);
    let codec = StepCodec::default();

    for (label, bytes) in [
        ("missing member in zip", missing_pkg.as_slice()),
        ("standalone stpx", xml.as_bytes()),
    ] {
        let decoded = codec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect(label);
        let ir = decoded.ir();
        assert_eq!(
            validate_neutral(ir).expect("validate").error_count(),
            0,
            "{label}"
        );
        assert!(ir.geometry.bodies.is_empty(), "{label}");
        let plate = ir
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
            .expect("plate def");
        assert!(
            matches!(
                &plate.storage,
                Storage::External(doc) if doc.path.as_ref().map(NonBlankString::as_str) == Some("parts/plate.stp")
            ),
            "{label}: {:?}",
            plate.storage
        );
        assert_eq!(
            sorted_occurrence_translations(ir, &plate.id),
            vec![[0.0, 0.0, 0.0], [80.0, 0.0, 0.0]],
            "{label}"
        );
        assert!(
            decoded.report().losses.iter().any(|loss| {
                loss.code == StepLossCode::ContainerReferenceUnresolved.kind()
                    && loss.message.contains("parts/plate.stp")
            }),
            "{label}: expected unresolved reference loss naming parts/plate.stp: {:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn unsafe_external_paths_stay_unresolved_and_rejected() {
    let codec = StepCodec::default();
    let plate_bytes = plate_with_bore_p21().as_bytes();
    for bad_path in [
        "../escape.stp",
        "..\\escape.stp",
        "/abs/plate.stp",
        "https://example.invalid/plate.stp",
        "file:///etc/passwd",
        "parts/%2e%2e/%2e%2e/escape.stp",
        "C:\\parts\\plate.stp",
        "assembly.stpx",
    ] {
        let xml = dm_ed3_plate_assembly_xml(bad_path);
        let package = zip_of(&[
            ("assembly.stpx", xml.as_bytes()),
            ("parts/plate.stp", plate_bytes),
        ]);
        let decoded = codec
            .decode_root(
                &mut Cursor::new(&package),
                "assembly.stpx",
                &DecodeOptions::default(),
            )
            .expect("unsafe external path does not panic");
        let ir = decoded.ir();
        assert!(ir.geometry.bodies.is_empty(), "{bad_path}");
        let plate = ir
            .model
            .product_definitions
            .iter()
            .find(|d| d.part_number.as_deref() == Some("PLATE-1"))
            .expect("plate def");
        assert!(matches!(plate.storage, Storage::External(_)), "{bad_path}");
        assert!(
            decoded.report().losses.iter().any(|loss| {
                loss.code == StepLossCode::ContainerReferenceUnresolved.kind()
                    && loss.message.contains(bad_path)
            }),
            "{bad_path}: {:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn axis_placement_damaged_ref_direction_rejected_without_silent_rotation() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let codec = StepCodec::default();
    let base_xml = sample_domain_model_assembly("", "metre");
    let target_ref = "<RefDirection>0.0,1.0,0.0</RefDirection>";
    assert!(
        base_xml.contains(target_ref),
        "fixture must contain target RefDirection"
    );

    let transform_point = |t: cadmpeg_ir::transform::Transform, p: [f64; 3]| -> [f64; 3] {
        let r = t.affine_rows();
        [
            r[0][0] * p[0] + r[0][1] * p[1] + r[0][2] * p[2] + r[0][3],
            r[1][0] * p[0] + r[1][1] * p[1] + r[1][2] * p[2] + r[1][3],
            r[2][0] * p[0] + r[2][1] * p[1] + r[2][2] * p[2] + r[2][3],
        ]
    };
    let assert_pt = |got: [f64; 3], want: [f64; 3], label: &str| {
        for i in 0..3 {
            assert!(
                (got[i] - want[i]).abs() < 1e-6,
                "{label}: got {got:?}, want {want:?}"
            );
        }
    };
    let occ_rows = |ir: &cadmpeg_ir::CadIr, name: &str| {
        ir.model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some(name))
            .expect("occurrence")
            .transform
            .map(cadmpeg_ir::transform::Transform::affine_rows)
    };
    let reopen = |ir: &cadmpeg_ir::CadIr| {
        let writer = StepCodec {
            options: crate::options::StepWriteOptions {
                xml: crate::options::StepXmlWriteOptions {
                    schema_version: Some(crate::options::Ap242XmlSchemaVersion::DomainModelEd5),
                    root_member_name: Some("assembly.stpx".to_owned()),
                    standalone_xml: true,
                    ..crate::options::StepXmlWriteOptions::default()
                },
                ..crate::options::StepWriteOptions::default()
            },
        };
        let plan = writer
            .plan(
                EncodeInput::new(ir, None)
                    .with_target(TargetRequest::Explicit("step:ap242-domain-model-xml")),
            )
            .expect("plan write");
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).expect("write standalone XML");
        codec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("reopen standalone XML")
    };

    // Valid control: (1, 0, 0) mm -> (10000, 20001, 30000) mm before and after round-trip.
    let valid = codec
        .decode(
            &mut Cursor::new(base_xml.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode valid placement pair");
    assert!(!valid
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::NauoPlacementUnresolved.kind()));
    let bolt1_ref = occ_rows(valid.ir(), "bolt.1").expect("bolt.1 transform");
    let nut1_ref = occ_rows(valid.ir(), "nut.1").expect("nut.1 transform");
    let valid_t = valid
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.2"))
        .and_then(|o| o.transform)
        .expect("bolt.2 valid transform");
    assert_pt(
        transform_point(valid_t, [1.0, 0.0, 0.0]),
        [10_000.0, 20_001.0, 30_000.0],
        "valid decode",
    );
    let valid_rt = reopen(valid.ir());
    let valid_rt_t = valid_rt
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.2"))
        .and_then(|o| o.transform)
        .expect("bolt.2 valid round-trip transform");
    assert_pt(
        transform_point(valid_rt_t, [1.0, 0.0, 0.0]),
        [10_000.0, 20_001.0, 30_000.0],
        "valid round-trip",
    );
    assert_eq!(occ_rows(valid_rt.ir(), "bolt.1"), Some(bolt1_ref));
    assert_eq!(occ_rows(valid_rt.ir(), "nut.1"), Some(nut1_ref));

    // Deliberately omitted RefDirection: distinct from damaged input; uses orthogonal basis.
    let omitted_xml = base_xml.replacen(target_ref, "", 1);
    let omitted = codec
        .decode(
            &mut Cursor::new(omitted_xml.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode omitted RefDirection");
    assert!(!omitted
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::NauoPlacementUnresolved.kind()));
    let omitted_t = omitted
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.2"))
        .and_then(|o| o.transform)
        .expect("bolt.2 omitted transform");
    assert_pt(
        transform_point(omitted_t, [1.0, 0.0, 0.0]),
        [10_001.0, 20_000.0, 30_000.0],
        "omitted decode",
    );
    assert_eq!(occ_rows(omitted.ir(), "bolt.1"), Some(bolt1_ref));
    assert_eq!(occ_rows(omitted.ir(), "nut.1"), Some(nut1_ref));
    let omitted_rt = reopen(omitted.ir());
    let omitted_rt_t = omitted_rt
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("bolt.2"))
        .and_then(|o| o.transform)
        .expect("bolt.2 omitted round-trip transform");
    assert_pt(
        transform_point(omitted_rt_t, [1.0, 0.0, 0.0]),
        [10_001.0, 20_000.0, 30_000.0],
        "omitted round-trip",
    );

    // Damaged RefDirection cases must reject the placement without rotating bolt.2
    // and must leave sibling occurrences unchanged.
    for (case, bad_el, expected_substr) in [
        (
            "zero_vector",
            "<RefDirection>0.0,0.0,0.0</RefDirection>",
            "zero",
        ),
        (
            "parallel_to_axis",
            "<RefDirection>0.0,0.0,1.0</RefDirection>",
            "parallel",
        ),
        (
            "malformed_text",
            "<RefDirection>not-a-vector</RefDirection>",
            "malformed",
        ),
        ("empty_element", "<RefDirection/>", "empty"),
    ] {
        let damaged_xml = base_xml.replacen(target_ref, bad_el, 1);
        let decoded = codec
            .decode(
                &mut Cursor::new(damaged_xml.as_bytes()),
                &DecodeOptions::default(),
            )
            .expect("decode damaged RefDirection");
        assert!(
            occ_rows(decoded.ir(), "bolt.2").is_none(),
            "{case}: damaged RefDirection must reject bolt.2 placement"
        );
        assert_eq!(
            occ_rows(decoded.ir(), "bolt.1"),
            Some(bolt1_ref),
            "{case}: sibling bolt.1 must be unchanged"
        );
        assert_eq!(
            occ_rows(decoded.ir(), "nut.1"),
            Some(nut1_ref),
            "{case}: sibling nut.1 must be unchanged"
        );
        assert!(
            decoded.report().losses.iter().any(|l| {
                l.code == StepLossCode::NauoPlacementUnresolved.kind()
                    && l.message.contains("nauo-bolt-pair")
                    && l.message.contains("ap-target")
                    && l.message.contains("RefDirection")
                    && l.message.contains(expected_substr)
            }),
            "{case}: expected NauoPlacementUnresolved naming occurrence, placement, and RefDirection: {:?}",
            decoded.report().losses
        );
    }
}

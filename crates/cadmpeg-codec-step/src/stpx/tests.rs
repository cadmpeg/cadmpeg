// SPDX-License-Identifier: Apache-2.0
//! Unit and boundary tests for AP242 BO-Model and Domain Model XML decoding.

use std::io::{Cursor, Write};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinitionKind, Storage};
use cadmpeg_ir::DecodeFailure;

use crate::codec::StepCodec;
use crate::loss::StepLossCode;

const DM_ED5_NS: &str =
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

fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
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
            document_id: None,
            version: NonBlankString::new("A"),
            stamp: None,
            object: None,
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
            version: None,
            stamp: None,
            object: None,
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

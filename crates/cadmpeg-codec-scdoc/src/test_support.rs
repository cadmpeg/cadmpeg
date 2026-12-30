// SPDX-License-Identifier: Apache-2.0
//! Synthetic `SpaceClaim` / Discovery OPC package builders for tests.

use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

pub(crate) const SAMPLE_ACIS_DOCUMENT: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Document version="1.610" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="urn:core">
  <nextId>10</nextId>
  <Design Id="0:1" xmlns="urn:nom">
    <PartDef Id="0:2">
      <NominalBodyDef Id="0:3">
        <NominalFaceDef Id="0:4" />
        <NominalFaceDef Id="0:5" />
        <NominalEdgeDef Id="0:6" />
      </NominalBodyDef>
      <ComponentDef Id="0:7" />
      <NamedSelectionDef Id="0:8" />
    </PartDef>
    <LayerDef Id="0:9" />
    <RootCaptionDef Id="0:10"><name>SyntheticDesign</name></RootCaptionDef>
    <DocumentUnitsDef Id="0:11">
      <units>
        <massFactor>1</massFactor>
        <timeFactor>1</timeFactor>
        <lengthProperties>
          <scale>Normal</scale>
          <type>MM</type>
          <factor>1000</factor>
        </lengthProperties>
      </units>
    </DocumentUnitsDef>
  </Design>
</Document>"#;

pub(crate) const SAMPLE_APP_XML: &[u8] = br#"<?xml version="1.0"?>
<Properties xmlns="http://www.spaceclaim.com/designDocument/appProperties">
  <Application>SpaceClaim</Application>
  <LengthScale>Normal</LengthScale>
  <LengthType>MM</LengthType>
  <AppVersion>1.0.0.0</AppVersion>
</Properties>"#;

pub(crate) const SAMPLE_DISCOVERY_APP_XML: &[u8] = br#"<?xml version="1.0"?>
<Properties xmlns="http://www.spaceclaim.com/designDocument/appProperties">
  <Application>Ansys Discovery</Application>
  <LengthScale>Small</LengthScale>
  <LengthType>uM</LengthType>
  <AppVersion>25.1.0.0</AppVersion>
</Properties>"#;

pub(crate) const SAMPLE_ACIS_CONTENT_TYPES: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="xml" ContentType="application/xml" />
  <Default Extension="sab" ContentType="application/binary ; modeler=Acis ; version=29.0.0" />
</Types>"#;

pub(crate) const SAMPLE_PARASOLID_CONTENT_TYPES: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="xml" ContentType="application/xml" />
  <Default Extension="x_b" ContentType="application/binary ; modeler=Parasolid ; version=36.1.212" />
</Types>"#;

pub(crate) const SAMPLE_PACKAGE_XSD: &[u8] = br#"<?xml version="1.0"?>
<xs:schema targetNamespace="http://schemas.spaceclaim.com/package/2023.2" xmlns:xs="http://www.w3.org/2001/XMLSchema" />"#;

pub(crate) const SAMPLE_VERSIONS_XML: &[u8] = br#"<?xml version="1.0"?>
<VersionHistory>
  <Versions>
    <guid>00000000-0000-0000-0000-000000000001</guid>
    <guid>00000000-0000-0000-0000-000000000002</guid>
  </Versions>
  <HighestSavedFromMajorReleases>
    <int>610</int>
    <int>610</int>
  </HighestSavedFromMajorReleases>
</VersionHistory>"#;

pub(crate) const SAMPLE_CORE_PROPS: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<coreProperties xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns="http://schemas.openxmlformats.org/package/2006/metadata/core-properties">
  <dc:title>Bracket</dc:title>
  <dc:creator>Engineer</dc:creator>
  <dcterms:created>2023-01-01T00:00:00Z</dcterms:created>
  <dcterms:modified>2023-01-02T00:00:00Z</dcterms:modified>
</coreProperties>"#;

pub(crate) const SAMPLE_DISCOVERY_CORE: &[u8] = br#"<?xml version="1.0"?>
<DiscoveryApplicationPersistenceData>
  <LastSaveTime>2025-01-01T12:00:00Z</LastSaveTime>
</DiscoveryApplicationPersistenceData>"#;

pub(crate) const SAMPLE_SAB_BYTES: &[u8] = b"ACIS BinaryFileT\x0b\x00\x00\x00\x00\x00\x00\x01\x00";
pub(crate) const SAMPLE_XB_BYTES: &[u8] =
    b"B3\x00\x00\x00: TRANSMIT FILE created by modeller version 3601212\x17\x00\x00\x00SCH_3601212_36001_13006\x00";
pub(crate) const SAMPLE_FACETS_BYTES: &[u8] = b"facets  \x0e\x00\x00\x00\x01\x00\x00\x00";
pub(crate) const SAMPLE_PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

fn stored(name: &str, bytes: &[u8]) -> RawEntry {
    RawEntry::stored(name, bytes)
}

fn deflated(name: &str, bytes: &[u8]) -> RawEntry {
    RawEntry {
        name: name.to_owned(),
        method: DEFLATE,
        payload: deflate_stored_block(bytes),
        uncompressed_size: u32::try_from(bytes.len()).expect("fixture fits u32"),
        crc32: cadmpeg_test_support::zip_fixture::crc32(bytes),
        flags: 0,
        extra: Vec::new(),
    }
}

pub(crate) fn build_acis_scdoc() -> Vec<u8> {
    archive(&[
        stored("[Content_Types].xml", SAMPLE_ACIS_CONTENT_TYPES),
        deflated("docProps/app.xml", SAMPLE_APP_XML),
        stored("docProps/thumbnail.png", SAMPLE_PNG_BYTES),
        stored(
            "package/services/metadata/core-properties/00000000000000000000000000000001.psmdcp",
            SAMPLE_CORE_PROPS,
        ),
        deflated("SpaceClaim/Schemas/package.xsd", SAMPLE_PACKAGE_XSD),
        deflated("SpaceClaim/versions.xml", SAMPLE_VERSIONS_XML),
        deflated("SpaceClaim/document.xml", SAMPLE_ACIS_DOCUMENT),
        stored("SpaceClaim/Geometry/part1bodies.sab", SAMPLE_SAB_BYTES),
        stored("SpaceClaim/Graphics/facets.bin", SAMPLE_FACETS_BYTES),
    ])
}

pub(crate) fn build_parasolid_scdocx() -> Vec<u8> {
    archive(&[
        stored("[Content_Types].xml", SAMPLE_PARASOLID_CONTENT_TYPES),
        deflated("docProps/app.xml", SAMPLE_APP_XML),
        deflated("SpaceClaim/document.xml", SAMPLE_ACIS_DOCUMENT),
        stored("SpaceClaim/Geometry/part1bodies.x_b", SAMPLE_XB_BYTES),
    ])
}

pub(crate) fn build_discovery_dsco() -> Vec<u8> {
    archive(&[
        stored("[Content_Types].xml", SAMPLE_PARASOLID_CONTENT_TYPES),
        deflated("docProps/app.xml", SAMPLE_DISCOVERY_APP_XML),
        deflated("SpaceClaim/document.xml", SAMPLE_ACIS_DOCUMENT),
        deflated(
            "SpaceClaim/Discovery/discoverycore.xml",
            SAMPLE_DISCOVERY_CORE,
        ),
        stored("SpaceClaim/Geometry/part1bodies.x_b", SAMPLE_XB_BYTES),
        stored("SpaceClaim/Graphics/facets.bin", SAMPLE_FACETS_BYTES),
    ])
}

pub(crate) fn build_generic_spaceclaim_zip() -> Vec<u8> {
    archive(&[stored("SpaceClaim/document.xml", SAMPLE_ACIS_DOCUMENT)])
}

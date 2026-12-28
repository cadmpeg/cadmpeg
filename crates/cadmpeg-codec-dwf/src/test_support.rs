// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.dwf` and `.dwfx` fixture builders for unit and integration tests.

use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

pub(crate) const LEGACY_DWF_STREAM: &[u8] = b"(DWF V00.55)\
(Title 'Legacy Floor Plan')\
(Author 'Ada Lovelace')\
(Subject 'Architecture')\
(Creator 'Synthetic DWF Writer')\
(Created '2026-01-10')\
(Units 'millimeters' ((1 0 0 0)(0 1 0 0)(0 0 1 0)(0 0 0 1)))\
(Polyline 2 0,0 100,100)\
(EndOfDWF)";

pub(crate) const V6_MANIFEST_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<dwf:Manifest version="6.0" objectId="manifest-001" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Interfaces>
    <dwf:Interface objectId="iface-eplot" name="com.autodesk.dwf.ePlot" href="http://schemas.autodesk.com/dwf/ePlot"/>
    <dwf:Interface objectId="iface-emodel" name="com.autodesk.dwf.eModel" href="http://schemas.autodesk.com/dwf/eModel"/>
  </dwf:Interfaces>
  <dwf:Properties>
    <dwf:Property name="author" value="Grace Hopper"/>
    <dwf:Property name="title" value="Bracket Assembly"/>
    <dwf:Property name="sourceProductName" value="Synthetic CAD"/>
    <dwf:Property name="sourceProductVersion" value="2026.1"/>
  </dwf:Properties>
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.eModel" name="com.autodesk.dwf.eModel_01" title="3D Model" version="1.0" plotOrder="1">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.eModel_01\descriptor.xml"/>
        <dwf:Resource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01\model.w3d"/>
        <dwf:Resource role="thumbnail" mime="image/png" href="com.autodesk.dwf.eModel_01\thumbnail.png"/>
        <dwf:Resource role="object definition" mime="text/xml" href="com.autodesk.dwf.eModel_01\objectDefinition.xml"/>
      </dwf:Toc>
    </dwf:Section>
    <dwf:Section type="com.autodesk.dwf.ePlot" name="com.autodesk.dwf.ePlot_01" title="Sheet 1" version="1.2" plotOrder="2">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.ePlot_01\descriptor.xml"/>
        <dwf:Resource role="2d graphics" mime="application/x-w2d" href="com.autodesk.dwf.ePlot_01\sheet.w2d"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>
"#;

pub(crate) const EMODEL_DESCRIPTOR_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<eModel:Section version="1.0" name="com.autodesk.dwf.eModel_01" title="3D Model" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <eModel:Properties>
    <dwf:Property name="creator" value="Synthetic Publisher"/>
    <dwf:Property name="created" value="2026-01-15T08:00:00Z"/>
  </eModel:Properties>
  <eModel:Units type="millimeters"/>
  <eModel:Resources>
    <eModel:GraphicResource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01\model.w3d"/>
  </eModel:Resources>
</eModel:Section>
"#;

pub(crate) const EPLOT_DESCRIPTOR_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<ePlot:Section version="1.2" name="com.autodesk.dwf.ePlot_01" title="Sheet 1" xmlns:ePlot="http://schemas.autodesk.com/dwf/ePlot">
  <ePlot:Paper units="inches" width="11.0" height="8.5"/>
  <ePlot:Resources>
    <ePlot:GraphicResource role="2d graphics" mime="application/x-w2d" href="com.autodesk.dwf.ePlot_01\sheet.w2d"/>
  </ePlot:Resources>
</ePlot:Section>
"#;

pub(crate) const W3D_HSF_STREAM: &[u8] = b";; HSF V10.00 \nZsynthetic-w3d-payload";
pub(crate) const W2D_STREAM: &[u8] = b"(W2D V06.00)(Viewport 'Sheet')(EndOfDWF)";
pub(crate) const OBJECT_DEF_XML: &[u8] = br#"<?xml version="1.0"?><ObjectDefinition/>"#;
pub(crate) const PNG_STUB: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(crate) const DWFX_CONTENT_TYPES_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="text/xml"/>
  <Default Extension="w3d" ContentType="application/x-w3d"/>
  <Default Extension="fdseq" ContentType="application/vnd.ms-package.xps-fixeddocumentsequence+xml"/>
  <Default Extension="fdoc" ContentType="application/vnd.ms-package.xps-fixeddocument+xml"/>
  <Default Extension="fpage" ContentType="application/vnd.ms-package.xps-fixedpage+xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Override PartName="/dwf/documents/doc1/manifest.xml" ContentType="application/vnd.autodesk.dwf.manifest+xml"/>
</Types>
"#;

pub(crate) const DWFX_RELS_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.microsoft.com/xps/2005/06/fixedrepresentation" Target="/FixedDocumentSequence.fdseq"/>
  <Relationship Id="rId2" Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/doc1/documentSequence.ds"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="/docProps/core.xml"/>
</Relationships>
"#;

pub(crate) const DWFX_CORE_PROPS_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">
  <dc:title>DWFx Valve Housing</dc:title>
  <dc:creator>Katherine Johnson</dc:creator>
  <dc:subject>Mechanical</dc:subject>
  <dcterms:created>2026-02-01T12:00:00Z</dcterms:created>
</cp:coreProperties>
"#;

pub(crate) const DWFX_MANIFEST_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<dwf:Manifest version="6.01" objectId="dwfx-manifest-1" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.eModel" name="sec_3d" title="Valve 3D" version="1.0">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="dwf/documents/doc1/sections/sec_3d/descriptor.xml"/>
        <dwf:Resource role="3d graphics" mime="application/x-w3d" href="dwf/documents/doc1/sections/sec_3d/model.w3d"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>
"#;

pub(crate) const DWFX_DESCRIPTOR_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<eModel:Section version="1.0" name="sec_3d" title="Valve 3D" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel">
  <eModel:Units type="millimeters"/>
</eModel:Section>
"#;

pub(crate) fn dwf_v6_unprefixed_archive() -> Vec<u8> {
    archive(&[
        RawEntry::compressed(
            "manifest.xml",
            DEFLATE,
            &deflate_stored_block(V6_MANIFEST_XML),
            V6_MANIFEST_XML,
        ),
        RawEntry::stored(
            "com.autodesk.dwf.eModel_01/descriptor.xml",
            EMODEL_DESCRIPTOR_XML,
        ),
        RawEntry::compressed(
            "com.autodesk.dwf.eModel_01/model.w3d",
            DEFLATE,
            &deflate_stored_block(W3D_HSF_STREAM),
            W3D_HSF_STREAM,
        ),
        RawEntry::stored("com.autodesk.dwf.eModel_01/thumbnail.png", PNG_STUB),
        RawEntry::stored(
            "com.autodesk.dwf.eModel_01/objectDefinition.xml",
            OBJECT_DEF_XML,
        ),
        RawEntry::stored(
            "com.autodesk.dwf.ePlot_01/descriptor.xml",
            EPLOT_DESCRIPTOR_XML,
        ),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/sheet.w2d", W2D_STREAM),
    ])
}

pub(crate) fn dwf_v6_prefixed_archive() -> Vec<u8> {
    let mut bytes = b"(DWF V06.00)".to_vec();
    bytes.extend_from_slice(&dwf_v6_unprefixed_archive());
    bytes
}

pub(crate) fn dwfx_opc_archive() -> Vec<u8> {
    archive(&[
        RawEntry::compressed(
            "[Content_Types].xml",
            DEFLATE,
            &deflate_stored_block(DWFX_CONTENT_TYPES_XML),
            DWFX_CONTENT_TYPES_XML,
        ),
        RawEntry::stored("_rels/.rels", DWFX_RELS_XML),
        RawEntry::stored("docProps/core.xml", DWFX_CORE_PROPS_XML),
        RawEntry::stored("FixedDocumentSequence.fdseq", b"<FixedDocumentSequence/>"),
        RawEntry::stored("Documents/1/FixedDocument.fdoc", b"<FixedDocument/>"),
        RawEntry::stored("Documents/1/Pages/1.fpage", b"<FixedPage/>"),
        RawEntry::stored(
            "dwf/documents/doc1/documentSequence.ds",
            b"<DocumentSequence/>",
        ),
        RawEntry::stored("dwf/documents/doc1/manifest.xml", DWFX_MANIFEST_XML),
        RawEntry::stored(
            "dwf/documents/doc1/sections/sec_3d/descriptor.xml",
            DWFX_DESCRIPTOR_XML,
        ),
        RawEntry::stored(
            "dwf/documents/doc1/sections/sec_3d/model.w3d",
            b";; HSF V16.10\nZpayload",
        ),
    ])
}

pub(crate) fn corrupt_central_directory_v6_archive(with_prefix: bool) -> Vec<u8> {
    let mut zip_bytes = archive(&[
        RawEntry::stored("manifest.xml", V6_MANIFEST_XML),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/sheet.w2d", W2D_STREAM),
    ]);
    let eocd_pos = zip_bytes
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .expect("EOCD present");
    zip_bytes.truncate(eocd_pos);
    if with_prefix {
        let mut out = b"(DWF V06.00)".to_vec();
        out.extend_from_slice(&zip_bytes);
        out
    } else {
        zip_bytes
    }
}

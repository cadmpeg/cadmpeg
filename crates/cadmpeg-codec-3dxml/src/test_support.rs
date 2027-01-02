// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.3dxml` fixture builders for unit and integration
//! tests.

use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

pub(crate) const MINIMAL_MANIFEST: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Manifest xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="Manifest.xsd">
	<Root>Assembly.3dxml</Root>
	<Date>2026-01-15</Date>
	<WithAuthoringData>false</WithAuthoringData>
</Manifest>
"#;

pub(crate) const MINIMAL_MODEL_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xlink="http://www.w3.org/1999/xlink">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Test Assembly</Title>
		<Author>fixture</Author>
		<Generator>Synthetic Exporter</Generator>
		<Created>2026-01-15</Created>
	</Header>
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="RootAssembly"/>
		<Reference3D xsi:type="Reference3DType" id="2" name="Block"/>
		<ReferenceRep xsi:type="ReferenceRepType" id="3" name="Block_Rep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Block.3DRep">
			<V_discipline>Design</V_discipline>
			<V_usage>3DShape</V_usage>
		</ReferenceRep>
		<InstanceRep xsi:type="InstanceRepType" id="4" name="Block_InstanceRep">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>3</IsInstanceOf>
		</InstanceRep>
		<Instance3D xsi:type="Instance3DType" id="5" name="Block.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>1 0 0 0 1 0 0 0 1 10 20 30</RelativeMatrix>
		</Instance3D>
	</ProductStructure>
	<DefaultView>
		<DefaultViewProperty/>
	</DefaultView>
</Model_3dxml>
"#;

pub(crate) const MINIMAL_REP_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType"/>
</XMLRepresentation>
"#;

pub(crate) const MINIMAL_MATERIAL_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Material Reference</Title>
		<Author>fixture</Author>
		<Generator>Synthetic Exporter</Generator>
	</Header>
	<CATMaterialRef>
		<CATMatReference id="12" xsi:type="CATMatReferenceType" name="Steel"/>
		<MaterialDomain version="1.0" id="14" associatedFile="urn:3DXML:Steel.3DRep" xsi:type="MaterialDomainType" format="TECHREP" name="Steel_Rendering"/>
	</CATMaterialRef>
</Model_3dxml>
"#;

pub(crate) const MINIMAL_IMAGE_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Image Reference</Title>
	</Header>
	<CATRepImage>
		<CATRepresentationImage id="13" associatedFile="urn:3DXML:texture.jpg" xsi:type="CATRepresentationImageType" name="texture" format="jpg"/>
	</CATRepImage>
</Model_3dxml>
"#;

pub(crate) const AUTHORED_MANIFEST: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Manifest xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="Manifest.xsd">
	<Root>AuthoredAssembly.3dxml</Root>
	<Date>2026-02-10</Date>
	<WithAuthoringData>true</WithAuthoringData>
</Manifest>
"#;

pub(crate) const AUTHORED_MODEL_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Authored Plate Assembly</Title>
	</Header>
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="PlateAsm">
			<PLM_ExternalID>PLT-001</PLM_ExternalID>
			<V_Name>Plate Assembly</V_Name>
			<V_description>Synthetic plate</V_description>
			<V_version>A.1</V_version>
		</Reference3D>
		<Reference3D xsi:type="Reference3DType" id="2" name="BasePlate"/>
		<Instance3D xsi:type="Instance3DType" id="3" name="BasePlate.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>0 1 0 -1 0 0 0 0 1 15 25 35</RelativeMatrix>
		</Instance3D>
		<ReferenceRep xsi:type="ReferenceRepType" id="4" name="BasePlate_Part" associatedFile="urn:3DXML:BasePlate.CATPart"/>
		<InstanceRep xsi:type="InstanceRepType" id="5" name="BasePlate_PartInst">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>4</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;

pub(crate) const CYCLIC_AND_MALFORMED_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Cyclic Graph</Title>
	</Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Root"/>
		<Reference3D id="2" name="SubA"/>
		<Reference3D id="3" name="SubB"/>
		<Instance3D id="10" name="RootToA">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>1 2 3</RelativeMatrix>
		</Instance3D>
		<Instance3D id="11" name="AToB">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>3</IsInstanceOf>
		</Instance3D>
		<Instance3D id="12" name="CycleBToA">
			<IsAggregatedBy>3</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</Instance3D>
		<Instance3D id="13" name="RootTarget">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>1</IsInstanceOf>
		</Instance3D>
		<Instance3D id="14" name="Dangling">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>999</IsInstanceOf>
		</Instance3D>
	</ProductStructure>
</Model_3dxml>
"#;

pub(crate) fn standard_archive() -> Vec<u8> {
    archive(&[
        RawEntry::compressed(
            "Manifest.xml",
            DEFLATE,
            &deflate_stored_block(MINIMAL_MANIFEST),
            MINIMAL_MANIFEST,
        ),
        RawEntry::stored("Assembly.3dxml", MINIMAL_MODEL_XML),
        RawEntry::stored("Block.3DRep", MINIMAL_REP_XML),
        RawEntry::stored("CATMaterialRef.3dxml", MINIMAL_MATERIAL_XML),
        RawEntry::stored("Preview2D.png", b"\x89PNG\r\n\x1a\n"),
        RawEntry::stored("texture.jpg", b"\xff\xd8\xff\xe0"),
        RawEntry::stored(".IntegrityCertificat", b"cert"),
        RawEntry::stored("Manifest.xsd", b"<schema/>"),
        RawEntry::stored("subdir/", b""),
        RawEntry::stored("notes.txt", b"extra"),
    ])
}

pub(crate) fn authored_3dxml_archive() -> Vec<u8> {
    archive(&[
        RawEntry::compressed(
            "Manifest.xml",
            DEFLATE,
            &deflate_stored_block(AUTHORED_MANIFEST),
            AUTHORED_MANIFEST,
        ),
        RawEntry::stored("AuthoredAssembly.3dxml", AUTHORED_MODEL_XML),
        RawEntry::stored("BasePlate.CATPart", b"V5_CFV2\x00\x01plate-brep"),
    ])
}

pub(crate) fn corrupt_central_directory_archive() -> Vec<u8> {
    let mut bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", MINIMAL_MODEL_XML),
        RawEntry::stored("Block.3DRep", MINIMAL_REP_XML),
    ]);
    // Truncate the ZIP central directory so ArchiveSnapshot recovers from local headers.
    let eocd_pos = bytes
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .expect("EOCD present");
    bytes.truncate(eocd_pos);
    bytes
}

// SPDX-License-Identifier: Apache-2.0
//! Synthetic QIF XML fixtures for unit and integration tests.

pub(crate) const MINIMAL_QIF_3_0: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="4">
  <QPId>a1b2c3d4-e5f6-4789-80ab-cdef01234567</QPId>
  <Header>
    <Application>
      <Name>SyntheticQifWriter</Name>
      <Organization>CleanRoomTest</Organization>
    </Application>
    <Author>
      <Name>TestAuthor</Name>
      <Organization>QA</Organization>
    </Author>
    <Description>Minimal QIF 3.0 document</Description>
    <TimeStamp>2026-06-01T12:00:00Z</TimeStamp>
  </Header>
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>mm</UnitName>
        <UnitConversion><Factor>0.001</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
</QIFDocument>
"#;

pub(crate) const ASSEMBLY_MESH_PMI_QIF_3_0: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="60">
  <QPId>10203040-5060-4780-90a0-b0c0d0e0f001</QPId>
  <Header>
    <Application><Name>MbdAuthor</Name><Organization>ExampleOrg</Organization></Application>
    <Author><Name>Jane Doe</Name></Author>
    <Description>Inch assembly with mesh, point cloud, exact B-rep inventory, and PMI</Description>
    <TimeStamp>2026-07-15T09:30:00Z</TimeStamp>
  </Header>
  <StandardsDefinitions n="1">
    <Standard id="1">
      <Organization><StandardsOrganizationEnum>ASME</StandardsOrganizationEnum></Organization>
      <Designator>Y14.5-2018</Designator>
    </Standard>
  </StandardsDefinitions>
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>inch</UnitName>
        <UnitConversion><Factor>0.0254</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
  <DatumDefinitions n="2">
    <DatumDefinition id="2"><DatumLabel>A</DatumLabel></DatumDefinition>
    <DatumDefinition id="3"><DatumLabel>B</DatumLabel></DatumDefinition>
  </DatumDefinitions>
  <DatumReferenceFrames n="1">
    <DatumReferenceFrame id="4"/>
  </DatumReferenceFrames>
  <Product>
    <RootAssembly><Id>10</Id></RootAssembly>
    <TransformSet n="1">
      <Transform id="11">
        <Matrix33>1 0 0 0 1 0 0 0 1</Matrix33>
        <Origin>2.0 3.0 4.0</Origin>
      </Transform>
    </TransformSet>
    <PartSet n="2">
      <Part id="12">
        <Name>BlockPart</Name>
        <QPId>00000000-0000-4000-8000-000000000012</QPId>
        <ModelNumber>PN-100</ModelNumber>
        <DefinitionInternal id="13">
          <BodyIds n="1"><Id>20</Id></BodyIds>
          <PointCloudIds n="1"><Id>25</Id></PointCloudIds>
        </DefinitionInternal>
      </Part>
      <Part id="14">
        <Name>PinPart</Name>
        <DefinitionInternal id="15"/>
      </Part>
    </PartSet>
    <AssemblySet n="1">
      <Assembly id="10">
        <Name>TopAssembly</Name>
        <ModelNumber>ASM-001</ModelNumber>
        <DefinitionInternal id="16">
          <ComponentIds n="2">
            <Id>17</Id>
            <Id>18</Id>
          </ComponentIds>
        </DefinitionInternal>
      </Assembly>
    </AssemblySet>
    <ComponentSet n="2">
      <Component id="17">
        <Name>BlockInstance</Name>
        <Part><Id>12</Id></Part>
        <Transform><Id>11</Id></Transform>
      </Component>
      <Component id="18">
        <Name>PinInstance</Name>
        <Part><Id>14</Id></Part>
        <Hidden>true</Hidden>
      </Component>
    </ComponentSet>
    <TopologySet>
      <VertexSet n="3">
        <Vertex id="30"/><Vertex id="31"/><Vertex id="32"/>
      </VertexSet>
      <EdgeSet n="3">
        <Edge id="33"/><Edge id="34"/><Edge id="35"/>
      </EdgeSet>
      <FaceSet n="2">
        <FaceMesh id="22">
          <Name>TopTriangle</Name>
          <Surface><Id>23</Id></Surface>
          <Triangles>0 1 2</Triangles>
        </FaceMesh>
        <Face id="24">
          <Surface><Id>26</Id></Surface>
        </Face>
      </FaceSet>
      <ShellSet n="1">
        <Shell id="21">
          <FaceIds n="2"><Id>22</Id><Id>24</Id></FaceIds>
        </Shell>
      </ShellSet>
      <BodySet n="1">
        <Body id="20">
          <ShellIds n="1"><Id>21</Id></ShellIds>
        </Body>
      </BodySet>
    </TopologySet>
    <GeometrySet>
      <PointSet n="3">
        <Point id="40"><XYZ>0 0 0</XYZ></Point>
        <Point id="41"><XYZ>1 0 0</XYZ></Point>
        <Point id="42"><XYZ>0 1 0</XYZ></Point>
      </PointSet>
      <SurfaceSet n="2">
        <SurfaceMesh id="23">
          <Name>BlockMesh</Name>
          <Vertices>0 0 0 1 0 0 0 1 0</Vertices>
          <Normals>0 0 1 0 0 1 0 0 1</Normals>
        </SurfaceMesh>
        <Plane id="26"/>
      </SurfaceSet>
      <PointCloudSet n="1">
        <PointCloud id="25">
          <Name>ScanPatch</Name>
          <Points>0 0 1 1 0 1</Points>
          <Normals>0 0 1 0 0 1</Normals>
        </PointCloud>
      </PointCloudSet>
    </GeometrySet>
  </Product>
  <Features>
    <FeatureDefinitions n="1">
      <PlaneFeatureDefinition id="50"/>
    </FeatureDefinitions>
    <FeatureNominals n="1">
      <PlaneFeatureNominal id="51"/>
    </FeatureNominals>
    <FeatureItems n="1">
      <PlaneFeatureItem id="52"/>
    </FeatureItems>
  </Features>
  <Characteristics>
    <FormalStandard><Standard><Id>1</Id></Standard></FormalStandard>
    <CharacteristicDefinitions n="1">
      <FlatnessCharacteristicDefinition id="53"><ToleranceValue>0.01</ToleranceValue></FlatnessCharacteristicDefinition>
    </CharacteristicDefinitions>
    <CharacteristicNominals n="1">
      <FlatnessCharacteristicNominal id="54"/>
    </CharacteristicNominals>
    <CharacteristicItems n="1">
      <FlatnessCharacteristicItem id="55"/>
    </CharacteristicItems>
  </Characteristics>
  <Plan/>
  <Results>
    <MeasurementResultsSet n="1">
      <MeasurementResults id="56">
        <MeasuredFeatures n="1"><PlaneFeatureMeasurement id="57"/></MeasuredFeatures>
        <MeasuredCharacteristics>
          <CharacteristicMeasurements n="1">
            <FlatnessCharacteristicMeasurement id="58"/>
          </CharacteristicMeasurements>
        </MeasuredCharacteristics>
      </MeasurementResults>
    </MeasurementResultsSet>
  </Results>
</QIFDocument>
"#;

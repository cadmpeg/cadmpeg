// SPDX-License-Identifier: Apache-2.0
//! Synthetic IDX XML fixtures and helpers for tests.

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::ContainerSummary;

use crate::IdxCodec;

pub(crate) fn detect_bytes(bytes: &[u8]) -> Result<Confidence, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())?;
    let confidence = IdxCodec.detect(&ctx, root)?;
    ctx.finish_session()?;
    Ok(confidence)
}

pub(crate) fn detect_whole_bytes(bytes: &[u8]) -> Result<Confidence, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())?;
    let mut cursor = Cursor::new(bytes);
    let whole = WholeInput::of_source(root, &mut cursor)?
        .ok_or_else(|| CodecError::malformed("prefix did not cover whole input"))?;
    let confidence = IdxCodec.detect_whole(&ctx, whole)?;
    ctx.finish_session()?;
    Ok(confidence)
}

pub(crate) fn inspect_bytes(bytes: &[u8]) -> Result<ContainerSummary, CodecError> {
    let mut cursor = Cursor::new(bytes);
    IdxCodec.inspect(&mut cursor, &InspectOptions::default())
}

pub(crate) fn decode_bytes(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    let mut cursor = Cursor::new(bytes);
    IdxCodec.decode(&mut cursor, &DecodeOptions::default())
}

pub(crate) fn decode_container_only(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    let mut cursor = Cursor::new(bytes);
    IdxCodec.decode(
        &mut cursor,
        &DecodeOptions {
            demand: DecodeDepth::Container.into(),
            ..DecodeOptions::default()
        },
    )
}

/// Builds a synthetic baseline `ProSTEP` iViP EDMD / IDX v4.5 assembly with a
/// rectangular board, circular mounting hole cutout, component placement, and
/// keepout region.
pub(crate) fn baseline_board_assembly_idx() -> String {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<foundation:EDMDDataSet
    xmlns:foundation="http://www.prostep.org/EDMD/Foundation"
    xmlns:pdm="http://www.prostep.org/EDMD/PDM"
    xmlns:d2="http://www.prostep.org/EDMD/D2"
    xmlns:property="http://www.prostep.org/EDMD/Property"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <foundation:Header>
    <foundation:Description>Synthetic PCB baseline</foundation:Description>
    <foundation:CreatorName>ECAD Engineer</foundation:CreatorName>
    <foundation:CreatorCompany>Example Electronics</foundation:CreatorCompany>
    <foundation:CreatorSystem>SyntheticECAD</foundation:CreatorSystem>
    <foundation:PostProcessor>IDXWriter</foundation:PostProcessor>
    <foundation:PostProcessorVersion>4.5.0</foundation:PostProcessorVersion>
    <foundation:GlobalUnitLength>UNIT_MM</foundation:GlobalUnitLength>
    <foundation:CreationDateTime>2026-01-15T10:30:00Z</foundation:CreationDateTime>
    <foundation:ModifiedDateTime>2026-01-15T10:35:00Z</foundation:ModifiedDateTime>
    <foundation:Version>4.5</foundation:Version>
  </foundation:Header>
  <foundation:Body>
    <!-- Board outline 100 x 60 mm -->
    <d2:CartesianPoint id="P1"><d2:X><property:PropertyValue>0.0</property:PropertyValue></d2:X><d2:Y><property:PropertyValue>0.0</property:PropertyValue></d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="P2"><d2:X><property:PropertyValue>100.0</property:PropertyValue></d2:X><d2:Y><property:PropertyValue>0.0</property:PropertyValue></d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="P3"><d2:X><property:PropertyValue>100.0</property:PropertyValue></d2:X><d2:Y><property:PropertyValue>60.0</property:PropertyValue></d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="P4"><d2:X><property:PropertyValue>0.0</property:PropertyValue></d2:X><d2:Y><property:PropertyValue>60.0</property:PropertyValue></d2:Y></d2:CartesianPoint>
    <d2:Curve id="C_BOARD" xsi:type="d2:EDMDPolyLine">
      <d2:Point>P1</d2:Point>
      <d2:Point>P2</d2:Point>
      <d2:Point>P3</d2:Point>
      <d2:Point>P4</d2:Point>
      <d2:Point>P1</d2:Point>
    </d2:Curve>
    <d2:CurveSet2d id="CS_BOARD" xsi:type="d2:EDMDCurveSet2d">
      <d2:ShapeDescriptionType>GeometricModel</d2:ShapeDescriptionType>
      <d2:LowerBound><property:PropertyValue>0.0</property:PropertyValue></d2:LowerBound>
      <d2:UpperBound><property:PropertyValue>1.6</property:PropertyValue></d2:UpperBound>
      <d2:DetailedGeometricModelElement>C_BOARD</d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_BOARD">
      <pdm:ShapeElementType>FeatureShapeElement</pdm:ShapeElementType>
      <pdm:Inverted>false</pdm:Inverted>
      <pdm:DefiningShape>CS_BOARD</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- Circular mounting hole at (10, 10), diameter 3.2 mm -->
    <d2:CartesianPoint id="P_HOLE"><d2:X><property:PropertyValue>10.0</property:PropertyValue></d2:X><d2:Y><property:PropertyValue>10.0</property:PropertyValue></d2:Y></d2:CartesianPoint>
    <d2:Curve id="C_HOLE" xsi:type="d2:EDMDCircleCenter">
      <d2:CenterPoint>P_HOLE</d2:CenterPoint>
      <d2:Diameter><property:PropertyValue>3.2</property:PropertyValue></d2:Diameter>
    </d2:Curve>
    <d2:CurveSet2d id="CS_HOLE" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound><property:PropertyValue>0.0</property:PropertyValue></d2:LowerBound>
      <d2:UpperBound><property:PropertyValue>1.6</property:PropertyValue></d2:UpperBound>
      <d2:DetailedGeometricModelElement>C_HOLE</d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_HOLE">
      <pdm:ShapeElementType>FeatureShapeElement</pdm:ShapeElementType>
      <pdm:Inverted>true</pdm:Inverted>
      <pdm:DefiningShape>CS_HOLE</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- IC package 12 x 8 x 2.4 mm -->
    <d2:CartesianPoint id="PC1"><d2:X>-6.0</d2:X><d2:Y>-4.0</d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="PC2"><d2:X>6.0</d2:X><d2:Y>-4.0</d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="PC3"><d2:X>6.0</d2:X><d2:Y>4.0</d2:Y></d2:CartesianPoint>
    <d2:CartesianPoint id="PC4"><d2:X>-6.0</d2:X><d2:Y>4.0</d2:Y></d2:CartesianPoint>
    <d2:Curve id="C_IC" xsi:type="d2:EDMDPolyLine" Closed="true">
      <d2:Point>PC1</d2:Point>
      <d2:Point>PC2</d2:Point>
      <d2:Point>PC3</d2:Point>
      <d2:Point>PC4</d2:Point>
    </d2:Curve>
    <d2:CurveSet2d id="CS_IC" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>2.4</d2:UpperBound>
      <d2:DetailedGeometricModelElement>C_IC</d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_IC">
      <pdm:ShapeElementType>PartFeature</pdm:ShapeElementType>
      <pdm:Inverted>false</pdm:Inverted>
      <pdm:DefiningShape>CS_IC</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- Keepout zone 20 x 10 mm on top -->
    <d2:CurveSet2d id="CS_KEEPOUT" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>1.6</d2:LowerBound>
      <d2:UpperBound>6.6</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDPolyLine" Closed="true">
        <d2:Point><d2:X>70.0</d2:X><d2:Y>40.0</d2:Y></d2:Point>
        <d2:Point><d2:X>90.0</d2:X><d2:Y>40.0</d2:Y></d2:Point>
        <d2:Point><d2:X>90.0</d2:X><d2:Y>50.0</d2:Y></d2:Point>
        <d2:Point><d2:X>70.0</d2:X><d2:Y>50.0</d2:Y></d2:Point>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_KEEPOUT">
      <pdm:ShapeElementType>KeepOut</pdm:ShapeElementType>
      <pdm:Inverted>false</pdm:Inverted>
      <pdm:DefiningShape>CS_KEEPOUT</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- Items -->
    <pdm:Item id="ITEM_BOARD" ItemType="single" geometryType="BOARD_AREA_RIGID">
      <foundation:Name>MainBoard</foundation:Name>
      <foundation:Description>4-layer FR4 rigid PCB</foundation:Description>
      <pdm:Identifier>
        <foundation:SystemScope>ECAD</foundation:SystemScope>
        <foundation:Number>PCB-1001</foundation:Number>
        <foundation:Version>1</foundation:Version>
        <foundation:Revision>A</foundation:Revision>
        <foundation:Sequence>0</foundation:Sequence>
      </pdm:Identifier>
      <pdm:Shape>SE_BOARD</pdm:Shape>
      <pdm:Shape>SE_HOLE</pdm:Shape>
      <pdm:Shape>SE_KEEPOUT</pdm:Shape>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>MATERIAL</foundation:ObjectName></property:Key>
        <property:Value>FR4</property:Value>
      </property:UserProperty>
    </pdm:Item>

    <pdm:Item id="ITEM_U1" ItemType="single" geometryType="COMPONENT">
      <foundation:Name>MCU_QFP</foundation:Name>
      <pdm:PackageName>QFP64</pdm:PackageName>
      <pdm:ReferenceName>U1</pdm:ReferenceName>
      <pdm:AssembleToName>TOP</pdm:AssembleToName>
      <pdm:Shape>SE_IC</pdm:Shape>
    </pdm:Item>

    <pdm:Item id="ITEM_ASM" ItemType="assembly">
      <foundation:Name>MainAssembly</foundation:Name>
      <pdm:ItemInstance id="INST_BOARD">
        <pdm:Item>ITEM_BOARD</pdm:Item>
        <pdm:InstanceName><foundation:Name>BOARD_1</foundation:Name></pdm:InstanceName>
        <pdm:Transformation TransformationType="d2">
          <d2:xx>1.0</d2:xx><d2:xy>0.0</d2:xy>
          <d2:yx>0.0</d2:yx><d2:yy>1.0</d2:yy>
          <d2:tx><property:PropertyValue>0.0</property:PropertyValue></d2:tx>
          <d2:ty><property:PropertyValue>0.0</property:PropertyValue></d2:ty>
        </pdm:Transformation>
      </pdm:ItemInstance>
      <pdm:ItemInstance id="INST_U1">
        <pdm:Item>ITEM_U1</pdm:Item>
        <pdm:InstanceName><foundation:Name>U1</foundation:Name></pdm:InstanceName>
        <pdm:Transformation TransformationType="d3">
          <d2:xx>0.0</d2:xx><d2:xy>-1.0</d2:xy><d2:xz>0.0</d2:xz>
          <d2:yx>1.0</d2:yx><d2:yy>0.0</d2:yy><d2:yz>0.0</d2:yz>
          <d2:zx>0.0</d2:zx><d2:zy>0.0</d2:zy><d2:zz>1.0</d2:zz>
          <d2:tx><property:PropertyValue>50.0</property:PropertyValue></d2:tx>
          <d2:ty><property:PropertyValue>30.0</property:PropertyValue></d2:ty>
          <d2:tz><property:PropertyValue>1.6</property:PropertyValue></d2:tz>
        </pdm:Transformation>
        <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
          <property:Key><foundation:ObjectName>REFDES</foundation:ObjectName></property:Key>
          <property:Value>U1</property:Value>
        </property:UserProperty>
      </pdm:ItemInstance>
    </pdm:Item>
  </foundation:Body>
  <foundation:ProcessInstruction xsi:type="foundation:SendInformation"/>
</foundation:EDMDDataSet>
"#
    .to_owned()
}

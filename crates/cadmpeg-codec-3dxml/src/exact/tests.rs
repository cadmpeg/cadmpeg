// SPDX-License-Identifier: Apache-2.0
//! Decode of a package that stores parts in a briefcase.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeBody, DecodeOptions, DecodeResult, Decoded};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::SourceFidelity;
use cadmpeg_test_support::zip_fixture::{deflate_stored_block, stored_archive};

use crate::loss::ThreeDxmlLossCode;
use crate::{ThreeDxmlCodec, ThreeDxmlPartsCodec};

/// A part reader that reads the text `cube` as a 10 mm cube at the origin.
fn cube_parts(ctx: &DecodeContext<'_>, part: View<'_>) -> Result<Decoded, CodecError> {
    if part.window() != b"cube" {
        return Err(CodecError::malformed("not a part"));
    }
    let ir = cadmpeg_ir::examples::unit_cube().map_err(CodecError::malformed)?;
    let body = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, true));
    let own = |id: &str| {
        id.strip_prefix("synthetic:cube:")
            .map(|rest| format!("catia:cube:{rest}"))
    };
    Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::new(Sha256Digest::digest(b"cube")),
    }
    .rescoped(ctx, &own, &|_| None)
}

/// A briefcase of `streams`: the stored bytes first, then the directory.
fn briefcase(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let word = |value: usize| u32::try_from(value).expect("fixture").to_be_bytes();
    let mut bytes = b"V5_CFV4\0".to_vec();
    bytes.resize(16, 0);
    let mut directory = b"CATIA_V5 CB0001\0".to_vec();
    for (name, stored) in streams {
        let offset = bytes.len();
        bytes.extend(stored);
        let units: Vec<u8> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect();
        directory.extend(u16::try_from(units.len()).expect("fixture").to_be_bytes());
        directory.extend(units);
        let mut record = [0_u8; 110];
        record[..4].copy_from_slice(&word(0x6a));
        record[8..10].copy_from_slice(&2_u16.to_be_bytes());
        record[14..18].copy_from_slice(&word(stored.len()));
        record[82..86].copy_from_slice(&word(1));
        record[86..90].copy_from_slice(&word(offset));
        record[90..94].copy_from_slice(&word(stored.len()));
        directory.extend(record);
    }
    let offset = bytes.len();
    bytes[8..12].copy_from_slice(&word(offset));
    bytes[12..16].copy_from_slice(&word(directory.len()));
    bytes.extend(directory);
    bytes
}

/// `plain` as a chunked stream of two compressed chunks.
fn chunked(plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (first, second) = plain.split_at(plain.len() / 2);
    for chunk in [first, second] {
        let (mut a, mut b) = (1_u32, 0_u32);
        for &byte in chunk {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        out.push(b'Z');
        out.extend(u32::try_from(chunk.len()).expect("fixture").to_be_bytes());
        out.push(b'Z');
        out.extend([0x78, 0x01]);
        out.extend(deflate_stored_block(chunk));
        out.extend(((b << 16) | a).to_be_bytes());
    }
    out
}

const MANIFEST: &[u8] =
    b"<Manifest><Root>P.3dxml</Root><WithAuthoringData>true</WithAuthoringData></Manifest>";

const MODEL: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <ProductStructure root="1">
    <Reference3D id="1" name="Root"/>
    <Reference3D id="2" name="Near"/>
    <ReferenceRep id="3" format="TESSELLATED" associatedFile="urn:3DXML:Near.3DRep"><PLM_ExternalID>3sh-near</PLM_ExternalID></ReferenceRep>
    <InstanceRep id="4"><IsAggregatedBy>2</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf></InstanceRep>
    <Reference3D id="5" name="Far"/>
    <ReferenceRep id="6" format="TESSELLATED" associatedFile="urn:3DXML:Far.3DRep"><PLM_ExternalID>3sh-far</PLM_ExternalID></ReferenceRep>
    <InstanceRep id="7"><IsAggregatedBy>5</IsAggregatedBy><IsInstanceOf>6</IsInstanceOf></InstanceRep>
    <Instance3D id="8"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></Instance3D>
    <Instance3D id="9"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>5</IsInstanceOf></Instance3D>
  </ProductStructure>
</Model_3dxml>"#;

fn mesh(low: u32) -> Vec<u8> {
    let high = low + 10;
    format!(
        r#"<XMLRepresentation xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<Root xsi:type="BagRepType"><Rep xsi:type="PolygonalRepType">
<VertexBuffer><Positions>{low} {low} {low} {high} {low} {low} {low} {high} {high}</Positions></VertexBuffer>
<Faces><Face triangles="0 1 2"/></Faces></Rep></Root></XMLRepresentation>"#
    )
    .into_bytes()
}

/// The two tables for parts in `File_1`, `File_2` and so on, each with the
/// external identifier it belongs to, and one visualization stream.
fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = String::new();
    let mut components = String::new();
    let mut streams = Vec::new();
    let names: Vec<String> = (1..=parts.len()).map(|n| format!("File_{n}")).collect();
    for (index, ((external, part), file)) in parts.iter().zip(&names).enumerate() {
        write!(
            entries,
            r#"<TOSIDENTRY PLMComponentId="{index}" FileName="{file}"><STREAMDESCRIPTOR TypeLate="CATPart"/></TOSIDENTRY>"#
        )
        .expect("write entry");
        write!(
            components,
            r#"<PLMCOMPONENT PLMID="{index}"><ATTRIBUTE Name="PLM_ExternalID" Value="{external}"/></PLMCOMPONENT>"#
        )
        .expect("write component");
        streams.push((file.as_str(), chunked(part)));
    }
    entries.push_str(
        r#"<TOSIDENTRY PLMComponentId="0" FileName="File_9"><STREAMDESCRIPTOR TypeLate="cgr"/></TOSIDENTRY>"#,
    );
    streams.push((
        "Section1",
        format!("<TOSIDENTRIES>{entries}</TOSIDENTRIES>").into_bytes(),
    ));
    streams.push((
        "Section1",
        chunked(format!("<PLMCOMPONENTS>{components}</PLMCOMPONENTS>").as_bytes()),
    ));
    stored_archive(&[
        ("Manifest.xml", MANIFEST),
        ("P.3dxml", MODEL),
        ("Near.3DRep", &mesh(0)),
        ("Far.3DRep", &mesh(100)),
        ("BriefcaseData.PLMBriefcase", &briefcase(&streams)),
    ])
}

fn decode(codec: &impl Codec, bytes: &[u8]) -> DecodeResult {
    codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn messages(result: &DecodeResult, code: ThreeDxmlLossCode) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|note| code.matches(note))
        .map(|note| note.message.clone())
        .collect()
}

/// The bodies of the definition named `name`.
fn bodies_of<'r>(result: &'r DecodeResult, name: &str) -> Vec<&'r str> {
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.source_name.as_deref() == Some(name))
        .flat_map(|definition| {
            definition
                .bodies
                .iter()
                .map(cadmpeg_ir::ids::BodyId::as_str)
        })
        .collect()
}

#[test]
fn a_stored_part_joins_the_definition_of_its_representation() {
    let bytes = package(&[("3sh-near", b"cube"), ("3sh-far", b"cube")]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);
    let ir = result.ir();

    assert_eq!(ir.geometry.bodies.len(), 2);
    let near = bodies_of(&result, "Near");
    let far = bodies_of(&result, "Far");
    assert_eq!((near.len(), far.len()), (1, 1));
    assert_ne!(near, far);
    let faces: BTreeSet<&str> = ir.geometry.faces.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(faces.len(), 12);

    // The mesh at the place of the part displays its body; the other mesh lies
    // elsewhere and stays a shape of its own.
    let displayed: Vec<&str> = ir
        .model
        .tessellations
        .iter()
        .filter_map(|mesh| match &mesh.of {
            Meshed::Body { body, .. } => Some(body.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(displayed, near);
    assert_eq!(ir.model.tessellations.len(), 2);
    assert_eq!(
        messages(&result, ThreeDxmlLossCode::ExactMeshDisagrees).len(),
        1
    );
    let unread = messages(&result, ThreeDxmlLossCode::BriefcaseStreamNotRead);
    assert_eq!(unread, ["briefcase documents that are not read: 1 cgr"]);
}

#[test]
fn a_part_that_fails_to_decode_costs_only_itself() {
    let bytes = package(&[("3sh-near", b"cube"), ("3sh-far", b"junk")]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(bodies_of(&result, "Near").len(), 1);
    let opaque = messages(&result, ThreeDxmlLossCode::AuthoredBrepOpaque);
    assert_eq!(opaque.len(), 1);
    assert!(opaque[0].starts_with("`3sh-far`"), "{}", opaque[0]);
}

#[test]
fn a_part_of_no_representation_is_named() {
    let bytes = package(&[("3sh-other", b"cube")]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);

    assert!(result.ir().geometry.bodies.is_empty());
    let opaque = messages(&result, ThreeDxmlLossCode::AuthoredBrepOpaque);
    assert!(opaque[0].starts_with("`3sh-other`"), "{}", opaque[0]);
}

#[test]
fn without_a_part_reader_the_stored_parts_are_counted() {
    let bytes = package(&[("3sh-near", b"cube"), ("3sh-far", b"cube")]);
    let result = decode(&ThreeDxmlCodec, &bytes);

    assert!(result.ir().geometry.bodies.is_empty());
    let opaque = messages(&result, ThreeDxmlLossCode::AuthoredBrepOpaque);
    assert_eq!(opaque.len(), 1);
    assert!(
        opaque[0].starts_with("2 stored CATPart document(s)"),
        "{}",
        opaque[0]
    );
}

fn cube_with_scope_parts(ctx: &DecodeContext<'_>, part: View<'_>) -> Result<Decoded, CodecError> {
    let mut decoded = cube_parts(ctx, part)?;
    let root_id = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .map(|def| def.id.clone())
        .expect("root definition");
    decoded.ir.design.scopes.push(DesignScope::new(root_id));
    Ok(decoded)
}

#[test]
fn a_stored_part_retains_its_design_scope_without_duplicate_definition() {
    let bytes = package(&[("3sh-near", b"cube")]);
    let result = decode(&ThreeDxmlPartsCodec(cube_with_scope_parts), &bytes);
    let ir = result.ir();
    let near_defs: Vec<&ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .filter(|def| def.source_name.as_deref() == Some("Near"))
        .map(|def| &def.id)
        .collect();
    assert_eq!(near_defs.len(), 1);
    assert_eq!(ir.design.scopes.len(), 1);
    assert_eq!(ir.design.scopes[0].definition, *near_defs[0]);
    let unique_ids: BTreeSet<&str> = ir
        .model
        .product_definitions
        .iter()
        .map(|def| def.id.as_str())
        .collect();
    assert_eq!(unique_ids.len(), ir.model.product_definitions.len());
}

fn bogus_zchunk(plain: &[u8], claimed_len: u32) -> Vec<u8> {
    let mut out = chunked(plain);
    out[1..5].copy_from_slice(&claimed_len.to_be_bytes());
    out
}

#[test]
fn a_corrupt_zchunk_length_drops_only_that_stream_or_part() {
    let entries = concat!(
        r#"<TOSIDENTRIES>"#,
        r#"<TOSIDENTRY PLMComponentId="0" FileName="File_1"><STREAMDESCRIPTOR TypeLate="CATPart"/></TOSIDENTRY>"#,
        r#"<TOSIDENTRY PLMComponentId="1" FileName="File_2"><STREAMDESCRIPTOR TypeLate="CATPart"/></TOSIDENTRY>"#,
        r#"</TOSIDENTRIES>"#,
    );
    let components = concat!(
        r#"<PLMCOMPONENTS>"#,
        r#"<PLMCOMPONENT PLMID="0"><ATTRIBUTE Name="PLM_ExternalID" Value="3sh-near"/></PLMCOMPONENT>"#,
        r#"<PLMCOMPONENT PLMID="1"><ATTRIBUTE Name="PLM_ExternalID" Value="3sh-far"/></PLMCOMPONENT>"#,
        r#"</PLMCOMPONENTS>"#,
    );
    let streams = [
        ("File_1", bogus_zchunk(b"cube", 0x7fff_ffff_u32)),
        ("File_2", chunked(b"cube")),
        ("Section1", entries.as_bytes().to_vec()),
        ("Section1", chunked(components.as_bytes())),
        (
            "Section1",
            bogus_zchunk(b"<PLMCOMPONENTS/>", 0x7fff_ffff_u32),
        ),
    ];
    let bytes = stored_archive(&[
        ("Manifest.xml", MANIFEST),
        ("P.3dxml", MODEL),
        ("Near.3DRep", &mesh(0)),
        ("Far.3DRep", &mesh(100)),
        ("BriefcaseData.PLMBriefcase", &briefcase(&streams)),
    ]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(bodies_of(&result, "Far").len(), 1);
    assert_eq!(
        messages(&result, ThreeDxmlLossCode::BriefcaseStreamNotRead).len(),
        1
    );
    assert!(messages(&result, ThreeDxmlLossCode::AuthoredBrepOpaque)
        .iter()
        .any(|m| m.starts_with("`3sh-near`")));
}

#[test]
fn briefcase_extent_overlapping_directory_or_header_is_unplaced() {
    let word = |value: usize| u32::try_from(value).expect("fixture").to_be_bytes();
    let mut bc = b"V5_CFV4\0".to_vec();
    bc.resize(16, 0);
    let mut dir = b"CATIA_V5 CB0001\0".to_vec();
    for bad_offset in [8_usize, 16_usize] {
        let units: Vec<u8> = "Section1"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect();
        dir.extend(u16::try_from(units.len()).expect("fixture").to_be_bytes());
        dir.extend(units);
        let mut record = [0_u8; 110];
        record[..4].copy_from_slice(&word(0x6a));
        record[8..10].copy_from_slice(&2_u16.to_be_bytes());
        record[14..18].copy_from_slice(&word(16));
        record[82..86].copy_from_slice(&word(1));
        record[86..90].copy_from_slice(&word(bad_offset));
        record[90..94].copy_from_slice(&word(16));
        dir.extend(record);
    }
    bc[8..12].copy_from_slice(&word(16));
    bc[12..16].copy_from_slice(&word(dir.len()));
    bc.extend(dir);
    let bytes = stored_archive(&[
        ("Manifest.xml", MANIFEST),
        ("P.3dxml", MODEL),
        ("BriefcaseData.PLMBriefcase", &bc),
    ]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);
    let unread = messages(&result, ThreeDxmlLossCode::BriefcaseStreamNotRead);
    assert_eq!(unread.len(), 1);
    assert!(
        unread[0].contains("0 table(s) unreadable, 2 stream(s) with an unsupported extent list"),
        "{}",
        unread[0]
    );
}

#[test]
fn display_rebinding_preserves_hidden_named_or_coloured_meshes() {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
    use cadmpeg_ir::topology::Color;

    let bytes = package(&[("3sh-near", b"cube")]);
    let result = decode(&ThreeDxmlPartsCodec(cube_parts), &bytes);
    let near_id = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.source_name.as_deref() == Some("Near"))
        .expect("Near")
        .id
        .clone();
    let near_idx = result
        .ir()
        .model
        .product_definitions
        .iter()
        .position(|def| def.id == near_id)
        .expect("near index");
    let body_id = result.ir().geometry.bodies[0].id.clone();

    let mut ir = result.ir().clone();
    let verts = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(0.0, 10.0, 10.0),
    ];
    let make = |id: &str, of: Meshed| {
        Tessellation::new(
            cadmpeg_ir::ids::TessellationId::mint(id).expect("id"),
            TessellationMesh::List {
                vertices: verts.clone(),
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("tess")
        .with_of(of)
    };
    let hidden = Meshed::Definition {
        definition: near_id.clone(),
        name: None,
        color: None,
        visible: Some(false),
    };
    let named = Meshed::Definition {
        definition: near_id.clone(),
        name: cadmpeg_core::text::NonBlankString::new("Keep"),
        color: Some(Color::new(1.0, 0.0, 0.0, 1.0).expect("color")),
        visible: None,
    };
    let plain = Meshed::Definition {
        definition: near_id,
        name: None,
        color: None,
        visible: None,
    };
    ir.model.tessellations = vec![
        make("3dxml:model:tessellation#hidden", hidden.clone()),
        make("3dxml:model:tessellation#named", named.clone()),
        make("3dxml:model:tessellation#plain", plain),
    ];
    let mut placed = std::collections::BTreeMap::new();
    placed.insert(
        near_idx,
        super::Placed {
            bodies: vec![body_id.clone()],
            vertices: Some(cadmpeg_ir::math::Aabb3::from_finite_points(
                verts.iter().copied(),
            )),
        },
    );
    assert_eq!(super::attach::bind_display_meshes(&mut ir, &placed), 0);
    assert_eq!(ir.model.tessellations[0].of, hidden);
    assert_eq!(ir.model.tessellations[1].of, named);
    assert_eq!(
        ir.model.tessellations[2].of,
        Meshed::Body {
            body: body_id,
            faces: Vec::new(),
        }
    );
}

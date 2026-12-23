// SPDX-License-Identifier: Apache-2.0
//! Element-map recovery unit tests.

use super::{
    node_text_bytes, parse_element_map, parse_legacy_string_ids, parse_string_table,
    validate_string_hasher_framing,
};
use crate::native::{EntryRecord, PropertyRecord};
use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, GEOMETRY,
};
use crate::FcstdCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::{Cursor, Read};

fn in_decode_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root is within the input limit");
    f(&ctx)
}

fn test_parse(
    document: &[u8],
    file_version: usize,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<
    (
        crate::native::StringTables,
        Vec<crate::native::element_map::ElementMapRecord>,
    ),
    CodecError,
> {
    in_decode_context(|ctx| {
        parse(
            ctx,
            document,
            Some(file_version),
            properties,
            entries,
            &mut Vec::new(),
        )
    })
}

fn test_parse_string_table(
    bytes: &[u8],
    count: usize,
    side_entry: bool,
) -> Result<Vec<crate::native::StringTableEntry>, CodecError> {
    parse_string_table(bytes, count, side_entry)
}

fn test_parse_element_map(bytes: &[u8], side_entry: bool) -> Result<super::ParsedMap, CodecError> {
    parse_element_map(bytes, side_entry)
}

#[test]
fn legacy_string_ids_keep_parse_errors_while_dropping_zero() {
    assert_eq!(
        parse_legacy_string_ids("0,12,-3").expect("valid ids"),
        vec![12, -3]
    );
    assert!(parse_legacy_string_ids("12,9999999999999999999999").is_err());
}

fn test_property(type_name: &str, raw_xml: &str) -> PropertyRecord {
    PropertyRecord {
        id: "fcstd:test:property#Shape".into(),
        owner: "fcstd:test:object#Shape".into(),
        name: "Shape".into(),
        type_name: type_name.into(),
        family: crate::native::PropertyFamily::Unknown,
        status: None,
        body: crate::native::PropertyBody::Persisted {
            values: Vec::new(),
            links: Vec::new(),
            side_entries: Vec::new(),
            dynamic: None,
        },
        order: 0,
        xml: crate::native::RetainedXml::from_text(raw_xml.into(), 0).unwrap(),
    }
}

#[test]
fn restores_absolute_and_relative_string_table_headers() {
    let records = test_parse_string_table(b"a.c.2 alpha\n-3.c.-1 beta\n", 2, false)
        .expect("parse relative string table");
    assert_eq!(records[0].string_id, 10);
    assert_eq!(records[0].components, [2]);
    assert_eq!(records[1].string_id, 13);
    assert_eq!(records[1].components, [1]);
    assert_eq!(records[1].payload, "beta");
}

#[test]
fn parses_map_nodes_and_mapped_name_chains() {
    let input = b"7 PostfixCount 1 :tag MapCount 1\n\
            ElementMap 1 7 1 Face ChildCount 0 NameCount 2\n\
            ;Generated.0.a 0 :1.a.0.b 0 EndMap";
    let parsed = test_parse_element_map(input, false).expect("parse element map");
    assert_eq!(parsed.map_id, 7);
    assert_eq!(parsed.postfixes, [":tag"]);
    assert_eq!(parsed.maps[0].groups[0].names.len(), 2);
    assert_eq!(parsed.maps[0].groups[0].names[1][0].string_ids, [11]);
    assert_eq!(
        parsed.maps[0].groups[0].names[1][0].resolved.as_deref(),
        Some(":tag10")
    );
}

#[test]
fn rejects_declared_string_table_count_mismatch() {
    assert!(test_parse_string_table(b"1.c name\n", 2, false).is_err());
}

#[test]
fn accepts_document_and_direct_shape_string_hasher_roots() {
    let xml = roxmltree::Document::parse(
        r#"<Document>
<StringHasher saveall="0" threshold="0" count="0" new="1"/>
<StringHasher2 count="0"></StringHasher2>
<Property name="Shape" type="Part::PropertyPartShape">
<Part/>
<StringHasher saveall="0" threshold="0" count="0" new="1"/>
<StringHasher2 count="0"></StringHasher2>
</Property>
</Document>"#,
    )
    .expect("framed string hashers");
    validate_string_hasher_framing(xml.root_element()).expect("valid roots");
}

#[test]
fn accepts_legacy_document_string_hasher_carrier() {
    let (tables, maps) = test_parse(
        br#"<Document><StringHasher count="1">a.c legacy</StringHasher></Document>"#,
        0,
        &[],
        &[],
    )
    .expect("legacy string table carrier");
    assert_eq!(tables.as_slice().len(), 1);
    assert_eq!(tables.as_slice()[0].entries().unwrap()[0].payload, "legacy");
    assert!(maps.is_empty());
}

#[test]
fn rejects_nested_string_hasher_carrier() {
    let xml = roxmltree::Document::parse(
        r#"<Document><Property name="Shape" type="Part::PropertyPartShape">
<Part/><Wrapper><StringHasher count="0"></StringHasher></Wrapper>
</Property></Document>"#,
    )
    .expect("nested string hasher");
    assert!(validate_string_hasher_framing(xml.root_element()).is_err());
}

#[test]
fn rejects_duplicate_direct_string_hasher_carriers() {
    let xml = roxmltree::Document::parse(
        r#"<Document><Property name="Shape" type="Part::PropertyPartShape">
<Part/><StringHasher count="0"></StringHasher><StringHasher count="0"></StringHasher>
</Property></Document>"#,
    )
    .expect("duplicate string hashers");
    assert!(validate_string_hasher_framing(xml.root_element()).is_err());
}

#[test]
fn rejects_orphan_string_hasher2_carrier() {
    let xml = roxmltree::Document::parse("<Document><StringHasher2/></Document>")
        .expect("orphan string hasher successor");
    assert!(validate_string_hasher_framing(xml.root_element()).is_err());
}

#[test]
fn rejects_non_successor_string_hasher2_carrier() {
    let xml = roxmltree::Document::parse(
        r#"<Document><StringHasher new="1"/><Wrapper/><StringHasher2/></Document>"#,
    )
    .expect("non-successor string hasher");
    assert!(validate_string_hasher_framing(xml.root_element()).is_err());
}

#[test]
fn restores_multiline_length_prefixed_string() {
    let records = test_parse_string_table(b"1.0 1:first\nsecond\n", 1, false)
        .expect("parse multiline string table");
    assert_eq!(records[0].payload, "first\nsecond");
}

#[test]
fn parses_side_entry_headers() {
    let table = test_parse_string_table(b"StringTableStart v1 1\n1.c value\n", 1, true)
        .expect("parse absolute string table");
    assert_eq!(table[0].payload, "value");
    let map = test_parse_element_map(
        b"BeginElementMap v1 1 PostfixCount 0 MapCount 1 ElementMap 1 1 0 EndMap",
        true,
    )
    .expect("parse absolute element map");
    assert_eq!(map.map_id, 1);
}

fn legacy_entry(name: &str, data: &[u8]) -> EntryRecord<'static> {
    crate::test_support::entry_record(
        crate::native::native_id("entry", name),
        name.into(),
        cadmpeg_core::container::ContainerRole::Auxiliary,
        Vec::new(),
        data.to_vec(),
    )
}

#[test]
fn admits_legacy_direct_element_carrier() {
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap count="3">
<Element key="FaceStable" value="Face1"/>
<Element key="EdgeStable" value="Edge1"/>
<Element key="VertexStable" value="Vertex1"/>
</ElementMap></Property>"#,
    );
    let (_, maps) = test_parse(br#"<Document FileVersion="1"/>"#, 1, &[property], &[])
        .expect("legacy direct element map");
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].declared_count, Some(3));
    assert_eq!(maps[0].source_entry, None);
    assert_eq!(maps[0].maps[0].groups[0].indexed_name, "Edge");
    assert_eq!(
        maps[0].maps[0].groups[0].names[1][0].resolved.as_deref(),
        Some("EdgeStable")
    );
    assert_eq!(
        maps[0].maps[0].groups[1].names[1][0].resolved.as_deref(),
        Some("FaceStable")
    );
}

#[test]
fn unverified_file_version_withholds_only_nonempty_inline_legacy_maps() {
    let inline = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap count="1"><Element key="FaceStable" value="Face1"/></ElementMap></Property>"#,
    );
    let side = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap file="Shape.Map.txt"/></Property>"#,
    );
    let empty = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap count="0"/></Property>"#,
    );
    for (property, entries, count, loss_count) in [
        (inline, Vec::new(), 0, 1),
        (
            side,
            vec![legacy_entry("Shape.Map.txt", b"1\nFace1 FaceStable 0\n")],
            1,
            0,
        ),
        (empty, Vec::new(), 0, 0),
    ] {
        in_decode_context(|ctx| {
            let mut losses = Vec::new();
            let (_, maps) = parse(
                ctx,
                b"<Document/>",
                None,
                &[property],
                &entries,
                &mut losses,
            )
            .unwrap();
            assert_eq!(maps.len(), count);
            assert_eq!(losses.len(), loss_count);
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code,
                    crate::loss::FreecadLossCode::ElementMapVersionUnresolved
                        .note("")
                        .code
                );
            }
            Ok::<(), CodecError>(())
        })
        .unwrap();
    }
}

#[test]
fn admits_legacy_inline_stream_carrier() {
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap count="2">
Face1 FaceStable 0
Edge1 EdgeStable 1 7
</ElementMap></Property>"#,
    );
    let (_, maps) = test_parse(br#"<Document FileVersion="2"/>"#, 2, &[property], &[])
        .expect("legacy inline element map");
    assert_eq!(maps[0].declared_count, Some(2));
    let edge = &maps[0].maps[0].groups[0].names[1][0];
    assert_eq!(edge.resolved.as_deref(), Some("EdgeStable"));
    assert_eq!(edge.string_ids, [7]);
}

#[test]
fn admits_legacy_side_entry_record_stream() {
    let data = b"2\nFace1 FaceStable 0\nEdge1 EdgeStable 1 7\n";
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap file="Shape.Map.txt"/></Property>"#,
    );
    let (_, maps) = test_parse(
        br#"<Document FileVersion="1"/>"#,
        1,
        &[property],
        &[legacy_entry("Shape.Map.txt", data)],
    )
    .expect("legacy side-entry record stream");
    assert_eq!(maps[0].declared_count, Some(2));
    assert_eq!(maps[0].source_entry.as_deref(), Some("Shape.Map.txt"));
    assert_eq!(maps[0].maps[0].groups[0].indexed_name, "Edge");
    assert_eq!(maps[0].maps[0].groups[0].names[1][0].string_ids, [7]);
}

#[test]
fn admits_legacy_side_entry_v1_map_stream() {
    let data = b"BeginElementMap v1\n\
1 PostfixCount 0\n\
MapCount 1\n\
ElementMap 1 1 1\n\
Face\n\
ChildCount 1\n\
1 0 3 0 0 0 0\n\
NameCount 0\n\
EndMap\n";
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap file="Shape.Map.txt"/></Property>"#,
    );
    let (_, maps) = test_parse(
        br#"<Document FileVersion="1"/>"#,
        1,
        &[property],
        &[legacy_entry("Shape.Map.txt", data)],
    )
    .expect("legacy v1 side-entry map");
    assert_eq!(maps[0].declared_count, Some(3));
    assert_eq!(maps[0].maps[0].groups[0].children.len(), 1);
}

/// A side entry of another `BeginElementMap` version is a form without a
/// reading, which the decode gives up as undecoded.
#[test]
fn a_side_entry_map_of_another_version_is_not_implemented() {
    let data = b"BeginElementMap v2\n1 PostfixCount 0\nMapCount 1\nEndMap\n";
    let Err(error) = test_parse_element_map(data, true) else {
        panic!("a v2 side entry has no reading")
    };
    assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
}

/// A `HasherIndex` that names no document string table is a dangling
/// reference into the tables, which the decode reads in full: its note pins
/// Warning.
#[test]
fn a_hasher_index_past_the_string_tables_is_a_dangling_reference() {
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property name="Shape" type="Part::PropertyPartShape"><Part HasherIndex="3" ElementMap="1.0"/>
<ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap>
<ElementMap2 count="2">
41 PostfixCount 0 MapCount 1
ElementMap 1 41 1
Face ChildCount 0 NameCount 2
0
;FaceStable.0.a 0
EndMap
</ElementMap2></Property>"#,
    );
    let (maps, losses) = in_decode_context(|ctx| {
        let mut losses = Vec::new();
        let (_, maps) = parse(
            ctx,
            br#"<Document FileVersion="1"/>"#,
            Some(1),
            &[property],
            &[],
            &mut losses,
        )
        .expect("the map reads");
        (maps, losses)
    });
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].hasher_index, None);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code.local_code(),
        "element-map.string-reference-dangling"
    );
    assert_eq!(
        losses[0].code.strict_floor(),
        Some(cadmpeg_ir::report::Severity::Warning)
    );
}

#[test]
fn rejects_child_map_index_that_is_not_a_prior_node() {
    let data = b"BeginElementMap v1\n\
1 PostfixCount 0\n\
MapCount 1\n\
ElementMap 1 1 1\n\
Face\n\
ChildCount 1\n\
1 0 3 0 1 0 0\n\
NameCount 0\n\
EndMap\n";
    let Err(error) = test_parse_element_map(data, true) else {
        panic!("forward child map index")
    };
    assert!(error.to_string().contains("mapIndex"), "{error}");
}

#[test]
fn treats_legacy_empty_marker_as_no_map() {
    let property = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap/></Property>"#,
    );
    let (_, maps) = test_parse(br#"<Document FileVersion="1"/>"#, 1, &[property], &[])
        .expect("legacy empty element map");
    assert!(maps.is_empty());
}

#[test]
fn rejects_legacy_element_count_and_side_entry_errors() {
    let direct = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part/><ElementMap count="2"><Element key="Face" value="Face1"/></ElementMap></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(direct.xml.text()).unwrap();
            let marker = xml
                .root_element()
                .children()
                .find(|node| node.has_tag_name("ElementMap"))
                .unwrap();
            in_decode_context(|ctx| {
                super::parse_legacy_element_map(
                    ctx,
                    marker,
                    Some(1),
                    &std::collections::HashMap::new(),
                    &direct.id,
                    &mut Vec::new(),
                )
                .map(|_| ())
            })
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));

    let missing = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part/><ElementMap file="Missing.Map.txt"/></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(missing.xml.text()).unwrap();
            let marker = xml
                .root_element()
                .children()
                .find(|node| node.has_tag_name("ElementMap"))
                .unwrap();
            in_decode_context(|ctx| {
                super::parse_legacy_element_map(
                    ctx,
                    marker,
                    Some(1),
                    &std::collections::HashMap::new(),
                    &missing.id,
                    &mut Vec::new(),
                )
                .map(|_| ())
            })
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));

    let trailing = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part/><ElementMap count="1">Face1 FaceStable 0 trailing</ElementMap></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(trailing.xml.text()).unwrap();
            let marker = xml
                .root_element()
                .children()
                .find(|node| node.has_tag_name("ElementMap"))
                .unwrap();
            in_decode_context(|ctx| {
                super::parse_legacy_element_map(
                    ctx,
                    marker,
                    Some(2),
                    &std::collections::HashMap::new(),
                    &trailing.id,
                    &mut Vec::new(),
                )
                .map(|_| ())
            })
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn a_legacy_index_gap_past_the_retained_budget_gives_up_its_map_alone() {
    let property = |record: &str| {
        test_property(
            "Part::PropertyPartShape",
            &format!(r#"<Property><Part/><ElementMap count="1">{record}</ElementMap></Property>"#),
        )
    };
    let gap = property("Face900000 stable 0");
    let mut near = property("Face3 stable 0");
    near.id.push_str("-near");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1 << 16;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let xml = ctx
        .parse_xml(r#"<Document FileVersion="2"/>"#, "document")
        .unwrap();
    let mut given_up = Vec::new();
    let (_, maps) = super::parse(
        &ctx,
        &xml,
        Some(2),
        &[gap, near.clone()],
        &[],
        &mut Vec::new(),
        &mut given_up,
    )
    .unwrap();
    assert_eq!(given_up.len(), 1);
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].property, near.id);
    ctx.retain_bytes(1, "later part of the document").unwrap();
}

#[test]
fn joins_inline_text_and_cdata_sections() {
    let xml = roxmltree::Document::parse("<Table>\n<![CDATA[1.c value\n]]>\n</Table>")
        .expect("inline table XML");
    let bytes = node_text_bytes(xml.root_element());
    let table = test_parse_string_table(&bytes, 1, false).expect("inline string table");
    assert_eq!(table[0].payload, "value");
}

#[test]
fn connects_persistent_element_names_to_neutral_topology() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1" StringHasher="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="2">
<Property name="AuxShape" type="Part::PropertyPartShape">
<Part HasherIndex="0" SaveHasher="1" ElementMap="1.0" file="AuxShape.brp"/>
<ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap>
<ElementMap2 count="5">
41 PostfixCount 0 MapCount 1
ElementMap 1 41 3
Face ChildCount 0 NameCount 2
0
;FaceStable.0.a 0
Edge ChildCount 0 NameCount 3
0
;EdgeStable1.0.a 0
;EdgeStable2.0.a 0
Vertex ChildCount 0 NameCount 3
0
;VertexStable1.0.a 0
;VertexStable2.0.a 0
EndMap
</ElementMap2>
</Property>
<Property name="Shape" type="Part::PropertyPartShape">
<Part HasherIndex="0" SaveHasher="1" ElementMap="1.0" file="Shape.brp"/>
<StringHasher saveall="0" threshold="16" count="0" new="1"/>
<StringHasher2 count="1">
a.c PersistentSource
</StringHasher2>
<ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap>
<ElementMap2 count="5">
41 PostfixCount 0 MapCount 1
ElementMap 1 41 3
Face ChildCount 0 NameCount 2
0
;FaceStable.0.a 0
Edge ChildCount 0 NameCount 3
0
;EdgeStable1.0.a 0
;EdgeStable2.0.a 0
Vertex ChildCount 0 NameCount 3
0
;VertexStable1.0.a 0
;VertexStable2.0.a 0
EndMap
</ElementMap2>
</Property></Properties></Object></ObjectData>
</Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Shape"><Properties Count="4">
<Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="3435973632"/></Property>
<Property name="DiffuseColor" type="App::PropertyColorList"><ColorList file="DiffuseColor"/></Property>
<Property name="LineColorArray" type="App::PropertyColorList"><ColorList file="LineColorArray"/></Property>
<Property name="PointColorArray" type="App::PropertyColorList"><ColorList file="PointColorArray"/></Property>
</Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +9 0 -8 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +8 0 -9 0 *
Wi 1001000 +7 0 +6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let face_colors = [1_u8, 0, 0, 0, 0, 0, 0, 255];
    let edge_colors = [2_u8, 0, 0, 0, 255, 0, 0, 255, 0, 255, 0, 255];
    let point_colors = [2_u8, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 255];
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("GuiDocument.xml", gui),
        ("DiffuseColor", &face_colors),
        ("LineColorArray", &edge_colors),
        ("PointColorArray", &point_colors),
        ("AuxShape.brp", brep),
        ("Shape.brp", brep),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("persistent element map");
    let namespace = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("required invariant");
    let tables = namespace
        .arena_as::<crate::native::StringTableRecord>("string_tables")
        .expect("required invariant");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].entries().unwrap()[0].string_id, 10);
    let maps = namespace
        .arena_as::<crate::native::element_map::ElementMapRecord>("element_maps")
        .expect("required invariant");
    assert_eq!(maps.len(), 2);
    let shape_map = maps
        .iter()
        .find(|map| map.property.ends_with("#Shape:Shape"))
        .expect("displayed Shape element map");
    assert_eq!(shape_map.hasher_index, Some(0));
    let groups = &shape_map.maps[0].groups;
    assert_eq!(groups[0].names[1][0].topology_ids.len(), 1);
    assert_eq!(groups[1].names[1][0].topology_ids.len(), 1);
    assert_eq!(groups[1].names[2][0].topology_ids.len(), 1);
    assert_eq!(groups[2].names[1][0].topology_ids.len(), 1);
    assert_eq!(groups[2].names[2][0].topology_ids.len(), 1);
    let shape_face_ids = groups[0]
        .names
        .iter()
        .flatten()
        .flat_map(|name| &name.topology_ids)
        .map(String::as_str)
        .collect::<std::collections::HashSet<_>>();
    assert!(result.ir().model.appearance_bindings.iter().any(|binding| {
        matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Face(face) if shape_face_ids.contains(face.as_str())
        )
    }));
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| {
                matches!(
                    &binding.target.entity,
                    cadmpeg_ir::appearance::AppearanceTarget::Edge(_)
                )
            })
            .count(),
        2
    );
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| {
                matches!(
                    &binding.target.entity,
                    cadmpeg_ir::appearance::AppearanceTarget::Vertex(_)
                )
            })
            .count(),
        2
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn retains_interleaved_new_string_hasher_payload_source_only() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file=""/>
<StringHasher new="1" count="0"/><Interleaved/><StringHasher2 count="0"/>
</Property></Properties></Object></ObjectData></Document>"#;
    let recovered = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("independent shape carrier survives");

    assert!(recovered
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "element-map.metadata-unresolved"));
    assert!(crate::test_support::validate_native(recovered.ir()).is_empty());
}

#[test]
fn retains_interleaved_new_string_hasher_payload_source_only_when_parsed_directly() {
    let document = br#"<Document><StringHasher new="1" count="0"/><Interleaved/><StringHasher2 count="0"/></Document>"#;
    let (tables, maps) =
        test_parse(document, 0, &[], &[]).expect("naming carrier remains source-only");
    assert_eq!(tables.as_slice()[0].entries(), None);
    assert!(maps.is_empty());
}

#[test]
fn rejects_ambiguous_shape_carriers() {
    let duplicate_part = test_property(
        "Part::PropertyPartShape",
        "<Property><Part/><Part/></Property>",
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(duplicate_part.xml.text()).unwrap();
            super::direct_element_map(xml.root_element()).map(|_| ())
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));

    let duplicate_map = test_property(
        "Part::PropertyPartShape",
        "<Property><Part/><ElementMap2/><ElementMap2/></Property>",
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(duplicate_map.xml.text()).unwrap();
            super::direct_element_map(xml.root_element()).map(|_| ())
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn rejects_nested_element_map_successor() {
    let nested_map = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap><Wrapper><ElementMap2/></Wrapper></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(nested_map.xml.text()).unwrap();
            super::direct_element_map(xml.root_element()).map(|_| ())
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn rejects_non_adjacent_element_map_successor() {
    let non_adjacent_map = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap><Wrapper/><ElementMap2/></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(non_adjacent_map.xml.text()).unwrap();
            super::direct_element_map(xml.root_element()).map(|_| ())
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn rejects_element_map_without_compatibility_marker() {
    let unmarked_map = test_property(
        "Part::PropertyPartShape",
        r#"<Property><Part ElementMap="1.0"/><ElementMap2/></Property>"#,
    );
    assert!(matches!(
        {
            let xml = roxmltree::Document::parse(unmarked_map.xml.text()).unwrap();
            super::direct_element_map(xml.root_element()).map(|_| ())
        },
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn ignores_non_shape_runtime_names() {
    let custom = test_property(
        "Custom::PropertyPartShape",
        "<Property><Part/><ElementMap2/></Property>",
    );
    let (tables, maps) = test_parse(b"<Document/>", 0, &[custom], &[]).expect("unknown type");

    assert!(tables.as_slice().is_empty());
    assert!(maps.is_empty());
}

#[test]
fn string_table_ownership_follows_source_ranges_in_any_property_order() {
    let text = r#"<Document>
<Property name="First" type="Part::PropertyPartShape"><Part/><StringHasher count="0"/></Property>
<Property name="Second" type="Part::PropertyPartShape"><Part/><StringHasher count="0"/></Property>
<StringHasher count="0"/>
</Document>"#;
    let xml = roxmltree::Document::parse(text).unwrap();
    let mut properties = xml
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Property"))
        .map(|node| {
            let mut property = test_property("Part::PropertyPartShape", &text[node.range()]);
            property.id = format!("fcstd:test:property#{}", node.attribute("name").unwrap());
            property.xml = crate::native::RetainedXml::from_text(
                text[node.range()].to_owned(),
                u64::try_from(node.range().start).unwrap(),
            )
            .unwrap();
            property
        })
        .collect::<Vec<_>>();
    properties.reverse();
    let (tables, _) = test_parse(text.as_bytes(), 0, &properties, &[]).unwrap();
    assert_eq!(
        tables
            .as_slice()
            .iter()
            .map(|table| table.owner_property.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("fcstd:test:property#First"),
            Some("fcstd:test:property#Second"),
            None
        ]
    );
}

#[test]
fn ownership_distinguishes_enclosing_ended_and_future_property_ranges() {
    let text = b"<Document><StringHasher count=\"0\"/></Document>";
    let mut enclosing = test_property("App::PropertyString", "<Property/>");
    enclosing.xml = crate::native::RetainedXml::from_text(" ".repeat(1000), 0).unwrap();
    let mut ended = test_property("App::PropertyString", "<Property/>");
    ended.id = "fcstd:test:property#Ended".into();
    ended.xml = crate::native::RetainedXml::from_text(" ".repeat(5), 5).unwrap();
    let mut future = test_property("App::PropertyString", "<Property/>");
    future.id = "fcstd:test:property#Future".into();
    future.xml = crate::native::RetainedXml::from_text(" ".repeat(20), 200).unwrap();
    let (tables, _) = test_parse(text, 0, &[future, ended, enclosing], &[]).unwrap();
    assert_eq!(
        tables.as_slice()[0].owner_property.as_deref(),
        Some("fcstd:test:property#Shape")
    );
}

#[test]
fn rejects_ambiguous_string_table_property_ownership() {
    let xml = b"<Document><StringHasher count=\"0\"/></Document>";
    let mut first = test_property("App::PropertyString", "<Property/>");
    first.xml = crate::native::RetainedXml::from_text(" ".repeat(1000), 0).unwrap();
    let mut second = test_property("App::PropertyString", "<Property/>");
    second.id = "fcstd:test:property#Other".into();
    second.xml = crate::native::RetainedXml::from_text(" ".repeat(1000), 0).unwrap();

    assert!(matches!(
        in_decode_context(|ctx| parse(ctx, xml, Some(0), &[first, second], &[], &mut Vec::new())),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

/// The geometry fixture with one child-map descriptor whose map index names
/// no map, so that its element map cannot be read.
fn unreadable_child_map_archive() -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(GEOMETRY)).expect("geometry archive");
    let mut entries = Vec::new();
    let mut changed = false;
    let original = b"1 0 3 1 0 ;:H,E;:H:5,E 0";
    let replacement = b"1 0 3 1 9 ;:H,E;:H:5,E 0";
    for index in 0..source.len() {
        let mut entry = source.by_index(index).expect("geometry member");
        let name = entry.name().expect("entry name").into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read geometry member");
        if !changed {
            if let Some(offset) = data
                .windows(original.len())
                .position(|window| window == original)
            {
                data[offset..offset + replacement.len()].copy_from_slice(replacement);
                changed = true;
            }
        }
        entries.push((name, data));
    }
    assert!(
        changed,
        "geometry fixture must contain a child-map descriptor with a mapped child"
    );
    let references = entries
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect::<Vec<_>>();
    archive_entries(&references)
}

/// Whether `losses` state the element map the decode gave up, at its
/// property's position in `Document.xml`, with one `record.unreadable` that
/// carries the cause and no codec note beside it.
fn element_map_given_up(losses: &[cadmpeg_ir::report::loss::LossNote]) -> bool {
    let given_up = losses
        .iter()
        .filter(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.severity == cadmpeg_ir::report::Severity::Error
                && loss
                    .message
                    .starts_with("part property-element stream=\"Document.xml\" offset=")
                && loss.message.contains("mapIndex")
                && loss
                    .message
                    .contains("; dropped=[fcstd:native:element-map#")
        })
        .count();
    let noted = losses.iter().any(|loss| {
        loss.code.local_code() == "element-map.metadata-unresolved"
            && loss.message.contains("mapIndex")
    });
    given_up == 1 && !noted
}

#[test]
fn unreadable_child_map_reference_keeps_independent_geometry() {
    let result = FcstdCodec.decode(
        &mut Cursor::new(unreadable_child_map_archive()),
        &DecodeOptions::default(),
    );
    let recovered = result.expect("independent BRep geometry survives invalid naming map");
    assert_eq!(recovered.ir().geometry.faces.len(), 48);
    assert!(element_map_given_up(&recovered.report().losses));
    assert!(crate::test_support::validate_native(recovered.ir()).is_empty());
}

#[test]
fn a_given_up_element_map_names_a_stored_property() {
    let decoded = crate::test_support::decode_without_native(&unreadable_child_map_archive());
    let ir = decoded.ir();
    assert_valid_document(ir);
    let stored = crate::test_support::stored_properties(ir);
    let named = ir
        .native_unknowns("fcstd")
        .expect("stubs")
        .into_iter()
        .flat_map(|stub| stub.links)
        .filter(|link| link.as_str().starts_with("fcstd:native:property#"))
        .collect::<Vec<_>>();
    let [property] = named.as_slice() else {
        panic!("one containing property: {named:?}");
    };
    assert!(stored.contains(property.as_str()));
}

/// An element map the decoder gives up charges `record.unreadable` naming the
/// map, so a pinned decode refuses.
#[test]
fn strict_decode_refuses_an_unreadable_element_map() {
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let error = FcstdCodec
        .decode(&mut Cursor::new(unreadable_child_map_archive()), &options)
        .expect_err("a pinned decode refuses a given-up element map");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &error else {
        panic!("a strict refusal is a policy class: {error:?}");
    };
    assert_eq!(
        rejection.loss().code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(element_map_given_up(&rejection.report().losses));
}

#[test]
fn topology_binds_each_map_to_its_own_property_occurrences_in_order() {
    use crate::native::element_map::{
        ElementMapGroup, ElementMapNode, ElementMapNodes, ElementMapRecord, ElementMappedName,
    };
    use crate::topology_transfer::TopologyOccurrence;
    let map = |property: &str| ElementMapRecord {
        id: format!("map-{property}"),
        property: property.into(),
        version: "4".into(),
        hasher_index: None,
        source_entry: None,
        map_id: 0,
        declared_count: None,
        postfixes: Vec::new(),
        maps: ElementMapNodes::try_from(vec![ElementMapNode {
            map_id: 0,
            groups: vec![ElementMapGroup {
                indexed_name: "Edge".into(),
                children: Vec::new(),
                names: vec![
                    Vec::new(),
                    vec![ElementMappedName {
                        encoded: ";stable.0".into(),
                        resolved: Some("stable".into()),
                        string_ids: Vec::new(),
                        topology_ids: Vec::new(),
                    }],
                ],
            }],
        }])
        .expect("valid name group"),
    };
    let occurrence = |property: &str, id: &str| TopologyOccurrence {
        property: property.into(),
        indexed_name: "Edge",
        source_index: 1,
        topology_id: id.into(),
    };
    let mut maps = vec![map("a"), map("b"), map("a"), map("unplaced")];
    super::bind_topology(
        &mut maps,
        &[
            occurrence("a", "a-first"),
            occurrence("b", "b-only"),
            occurrence("other", "other-only"),
            occurrence("a", "a-second"),
        ],
    );
    let ids = |map: &ElementMapRecord| map.maps.root().groups[0].names[1][0].topology_ids.clone();

    assert_eq!(ids(&maps[0]), ["a-first", "a-second"]);
    assert_eq!(ids(&maps[1]), ["b-only"]);
    assert_eq!(ids(&maps[2]), ["a-first", "a-second"]);
    assert!(ids(&maps[3]).is_empty());
}

mod metadata_recovery;

fn parse(
    ctx: &DecodeContext<'_>,
    document: &[u8],
    file_version: Option<usize>,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    (
        crate::native::StringTables,
        Vec<crate::native::element_map::ElementMapRecord>,
    ),
    CodecError,
> {
    let text = std::str::from_utf8(document)
        .map_err(|_| CodecError::Malformed("Document.xml is not UTF-8".into()))?;
    let admitted_xml = ctx.parse_xml(text, "FreeCAD XML tree").map_err(|error| {
        let CodecError::Malformed(error) = error else {
            return error;
        };
        CodecError::malformed(format_args!("invalid Document.xml: {error}"))
    })?;
    super::parse(
        ctx,
        &admitted_xml,
        file_version,
        properties,
        entries,
        losses,
        &mut Vec::new(),
    )
}

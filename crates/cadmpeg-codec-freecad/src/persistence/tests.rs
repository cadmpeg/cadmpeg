// SPDX-License-Identifier: Apache-2.0
//! Document.xml persistence-graph unit tests.
mod metadata_recovery;

use cadmpeg_test_support::wire;

use crate::test_support::test_archive::{archive, archive_entries};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

/// Admit `bytes` as Document.xml and recover its persistence graph.
fn parse(
    bytes: &[u8],
    schema_version: &str,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<super::Graph, cadmpeg_core::CodecError> {
    let xml = crate::container::admit_document(ctx, bytes)?;
    super::parse_document(&xml, super::Vocabulary::from_declaration(schema_version)?)
}

#[test]
fn persistence_extension_identity_joins_order_and_name() {
    let owner = "fcstd:native:object#Body";
    assert_eq!(
        super::extension_id(owner, "Proxy", 2),
        crate::native::native_child_id("extension", owner, "2:Proxy")
    );
}

#[test]
fn persistence_link_diagnostics_become_unreadable_payloads() {
    let cases = [
        ("<Property name=\"L\" type=\"App::PropertyLink\"/>",
            "App::PropertyLink requires one Link value"),
        ("<Property name=\"L\" type=\"App::PropertyLinkList\"><LinkList count=\"bad\"/></Property>",
            "App::PropertyLinkList count is invalid"),
        ("<Property name=\"L\" type=\"App::PropertyLinkSub\"><LinkSub value=\"A\" count=\"1\"><Sub/></LinkSub></Property>",
            "Sub element has no value attribute"),
        ("<Property name=\"L\" type=\"App::PropertyXLink\"><XLink file=\"\" name=\"A\" Object=\"A\"/></Property>",
            "unsupported link carrier Object"),
    ];
    for (property, expected) in cases {
        let document = format!(
            "<Document SchemaVersion=\"4\"><Objects Count=\"1\"><Object name=\"A\" type=\"T\"/></Objects><ObjectData Count=\"1\"><Object name=\"A\"><Properties Count=\"1\">{property}</Properties></Object></ObjectData></Document>"
        );
        let graph = crate::test_support::with_service_context(document.as_bytes(), |ctx| {
            parse(document.as_bytes(), "4", ctx)
        })
        .expect("bounded invalid link");
        assert!(matches!(
            graph.properties[0].body,
            crate::native::PropertyBody::Unreadable(_)
        ));
        assert!(graph
            .losses
            .iter()
            .any(|loss| loss.message.contains(expected)));
    }
}

#[test]
fn x63_decode_counts_object_copies_in_retained_budget() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object name="A" type="Part::Feature"/></Objects><ObjectData Count="1"><Object name="A"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let bytes = archive(document);
    FcstdCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode the persistence document");

    let limit = cadmpeg_test_support::decode::resource_refusal_at(
        &FcstdCodec,
        &bytes,
        &mut DecodeOptions::default(),
        cadmpeg_core::decode::ResourceDimension::RetainedBytes,
        "retain FCStd entry",
        0,
    );
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::RetainedBytes
    );
    assert_eq!(limit.operation, "retain FCStd entry");
}

fn parse_document_graph(document: &str) -> Result<super::Graph, cadmpeg_core::CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(document.as_bytes(), &arena, &policy)?;
    let xml = crate::container::admit_document(&ctx, document.as_bytes())?;
    let (_facts, schema_version) = crate::container::parse_document(xml.tree(), &mut Vec::new())
        .map_err(|error| match error {
            cadmpeg_core::CodecError::WrongFormat(message) => {
                cadmpeg_core::CodecError::Malformed(message)
            }
            error => error,
        })?;
    parse(document.as_bytes(), &schema_version, &ctx)
}

#[test]
pub(crate) fn schema_three_uses_the_object_envelope_and_defaults_file_version() {
    let document = r#"<Document SchemaVersion="3">
<Properties Count="1"><Property name="Label" type="App::PropertyString"><String value="Legacy"/></Property></Properties>
<Objects Count="1"><Object type="App::FeaturePython" name="Thing"/></Objects>
<ObjectData Count="1"><Object name="Thing"><Properties Count="1"><Property name="Source" type="App::PropertyLink"><Link value="Thing"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let bytes = archive(document);
    let summary = FcstdCodec
        .inspect(
            &mut Cursor::new(&bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("legacy inspection");
    assert!(summary.notes.iter().any(|note| note == "SchemaVersion=3"));
    assert!(summary.notes.iter().any(|note| note == "FileVersion=0"));
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("schema-three decode");
    let namespace = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace");
    let objects = namespace
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
    let properties = namespace
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties");
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].type_name, "App::FeaturePython");
    assert_eq!(properties.len(), 2);
    assert_eq!(
        properties[1].links()[0].as_ref().expect("link").object(),
        Some(objects[0].id().as_str())
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
pub(crate) fn schema_two_uses_the_feature_envelope_and_common_property_grammar() {
    let document = r#"<Document SchemaVersion="2" ProgramVersion="0.13">
<Properties Count="1"><Property name="Label" type="App::PropertyString"><String value="Document"/></Property></Properties>
<Features Count="2"><Feature type="App::Feature" name="First"/><Feature type="App::FeaturePython" name="Second"/></Features>
<FeatureData Count="2"><Feature name="First"><Properties Count="0"/></Feature><Feature name="Second"><Properties Count="1"><Property name="Source" type="App::PropertyLink"><Link value="First"/></Property></Properties></Feature></FeatureData>
</Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("schema-two decode");
    let namespace = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace");
    let objects = namespace
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
    let properties = namespace
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties");
    assert_eq!(
        objects
            .iter()
            .map(|object| object.name().as_str())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    assert_eq!(properties.len(), 2);
    assert_eq!(
        properties[1].links()[0].as_ref().expect("link").object(),
        Some(objects[0].id().as_str())
    );
    assert!(objects.iter().all(|object| object.persistent_id.is_none()));
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
fn rejects_duplicate_root_property_containers() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Properties Count="1"><Property name="First" type="App::PropertyString"><String value="one"/></Property></Properties>
<Properties Count="1"><Property name="Second" type="App::PropertyString"><String value="two"/></Property></Properties>
<Objects Count="0"/><ObjectData Count="0"/></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("duplicate root Properties containers");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn keeps_the_property_element_freecad_restores_last_for_a_repeated_name() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Part" name="Part"/></Objects>
<ObjectData Count="1"><Object name="Part"><Properties Count="3" TransientCount="1">
 <_Property name="Label2" type="App::PropertyString" status="1"/>
 <Property name="Label" type="App::PropertyString"><String value="one"/></Property>
 <Property name="Label" type="App::PropertyString"><String value="two"/></Property>
 <Property name="Label2" type="App::PropertyString"><String value="kept"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("repeated property names");
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace")
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties");
    let stored = properties
        .iter()
        .map(|property| {
            (
                property.name.as_str(),
                matches!(property.body, crate::native::PropertyBody::Transient),
                property
                    .values()
                    .first()
                    .and_then(|value| value.attributes.get("value"))
                    .map(String::as_str),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stored,
        [
            ("Label", false, Some("two")),
            ("Label2", false, Some("kept"))
        ]
    );
    let repeated = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code
                == crate::loss::FreecadLossCode::PersistencePropertyRepeated
                    .note(String::new())
                    .code
        })
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        repeated,
        [
            "fcstd:native:object#Part stores property Label in more than one element; \
             the element FreeCAD restores last is kept",
            "fcstd:native:object#Part stores property Label2 in more than one element; \
             the element FreeCAD restores last is kept",
        ]
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
fn retains_nested_xlink_value_children_as_unreadable_source() {
    let documents = [
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::FeaturePython" name="Thing"/></Objects>
<ObjectData Count="1"><Object name="Thing"><Properties Count="1">
<Property name="Source" type="App::PropertyXLink"><XLink file="" name="Target"><XLink file="" name="Nested"/></XLink></Property>
</Properties></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::FeaturePython" name="Thing"/></Objects>
<ObjectData Count="1"><Object name="Thing"><Properties Count="1">
<Property name="Source" type="App::PropertyXLink"><XLink file="" name="Target" sub="Face1"><Sub value="Face2"/></XLink></Property>
</Properties></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::FeaturePython" name="Thing"/></Objects>
<ObjectData Count="1"><Object name="Thing"><Properties Count="1">
<Property name="Source" type="App::PropertyXLink"><XLink file="" name="Target" count="1"><Sub value="Face1"><Sub value="Face2"/></Sub></XLink></Property>
</Properties></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::FeaturePython" name="Thing"/></Objects>
<ObjectData Count="1"><Object name="Thing"><Properties Count="1">
<Property name="Source" type="App::PropertyXLink"><XLink file="" name="Target" count="0"/></Property>
</Properties></Object></ObjectData></Document>"#,
    ];
    for document in documents {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("bounded bad link retained");
        let properties = decoded
            .ir()
            .native
            .namespace_any("fcstd")
            .expect("namespace")
            .arena_as::<crate::native::PropertyRecord>("properties")
            .expect("properties");
        assert!(matches!(
            properties[0].body,
            crate::native::PropertyBody::Unreadable(_)
        ));
        assert!(decoded.report().losses.iter().any(|loss| loss.code
            == crate::loss::FreecadLossCode::PersistencePayloadUnresolved
                .note(String::new())
                .code));
        assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
    }
}

#[test]
pub(crate) fn legacy_schema_dispatch_rejects_wrong_envelopes_and_unmatched_objectdata() {
    let cases = [
        r#"<Document SchemaVersion="2"><Objects Count="0"/><ObjectData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="3"><Features Count="0"/><FeatureData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="2"><Features Count="1"><Feature type="App::Feature" name="A"/></Features><FeatureData Count="1"><Feature name="B"/></FeatureData></Document>"#,
    ];
    for document in cases {
        assert!(matches!(
            FcstdCodec.decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default()
            ),
            Err(cadmpeg_ir::DecodeFailure::Codec(
                cadmpeg_core::CodecError::Malformed(_)
            ))
        ));
    }
}

#[test]
fn recovers_objects_dynamic_properties_links_and_side_entries() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Properties Count="1"><Property name="Label" type="App::PropertyString"><String value="Demo"/></Property></Properties>
<Objects Count="2" Dependencies="1">
<ObjectDeps Name="Body" Count="1" AllowPartial="2"><Dep Name="Sketch"/></ObjectDeps>
<ObjectDeps Name="Sketch" Count="0"/>
<Object type="PartDesign::Body" name="Body" id="1" Touched="1"/>
<Object type="PartDesign::Feature" name="Sketch" id="2"/>
</Objects>
<ObjectData Count="2">
<Object name="Body" Extensions="True"><Extensions Count="1"><Extension type="Demo::Extension" name="Demo"><Properties Count="1"><Property name="ExtensionValue" type="App::PropertyString"><String value="kept"/></Property></Properties></Extension></Extensions><Properties Count="4" TransientCount="1">
<_Property name="TransientState" type="App::PropertyInteger" status="8"/>
<Property name="Support" type="App::PropertyLinkSub" status="4" group="Attachment" doc="Support object" attr="2" ro="1" hide="0"><LinkSub value="Sketch" count="1"><Sub value="Face1"/></LinkSub></Property>
<Property name="Members" type="App::PropertyLinkList"><LinkList count="2"><Link value="Sketch"/><Link value=""/></LinkList></Property>
<Property name="Payload" type="App::PropertyFileIncluded"><File file="Payload.bin"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part ElementMap="" file="Shape.brp"/></Property>
</Properties></Object>
<Object name="Sketch"><Properties Count="0"></Properties></Object>
</ObjectData></Document>"#;
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Payload.bin", b"payload"),
        (
            "Shape.brp",
            b"\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 4\n1 10 20 30 1 0 0\n7 0 0 2 3 2 0 0 0 5 0 0 10 0 0 0 3 1 3\n8 0 5 1 0 0 0 1 0 0\n9 2 0 0 1 1 0 0 0 1 0 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 5\n1 0 0 0 0 0 1 1 0 0 0 1 0\n9 0 0 0 0 1 1 2 2 2 2 0 0 0 0 1 0 1 0 0 1 1 0 0 2 1 2 0 2 1 2\n6 0 0 2 1 0 0 0 1 0 0\n7 0 0 0 0 0 1 1 0 0 0 1 0 0\n10 0 1 2 3 11 4 1 0 0 0 0 0 1 1 0 0 0 1 0\nTriangulations 1\n3 1 0 0.01 0 0 0 1 0 0 0 1 0 1 2 3\nTShapes 0\n*",
        ),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode graph");
    let namespace = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace");
    let objects = namespace
        .arena_as::<crate::native::ObjectRecord>("objects")
        .expect("objects");
    let properties = namespace
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties");
    let extensions = namespace
        .arena_as::<crate::native::ExtensionRecord>("extensions")
        .expect("extensions");
    assert_eq!(objects.len(), 2);
    assert_eq!(
        objects[0]
            .dependency_allow_partial
            .map(std::num::NonZeroU64::get),
        Some(2)
    );
    assert_eq!(objects[1].dependency_allow_partial, None);
    assert_eq!(extensions.len(), 1);
    assert_eq!(extensions[0].owner, "fcstd:native:object#Body");
    let extension_value = properties
        .iter()
        .find(|property| property.name == "ExtensionValue")
        .expect("extension property");
    assert_eq!(extension_value.owner, extensions[0].id);
    assert_eq!(objects[0].dependencies, vec!["fcstd:native:object#Sketch"]);
    let support = properties
        .iter()
        .find(|property| property.name == "Support")
        .expect("support");
    assert_eq!(support.owner, "fcstd:native:object#Body");
    assert_eq!(
        support.links()[0].as_ref().expect("link").object(),
        Some("fcstd:native:object#Sketch")
    );
    assert_eq!(support.family, crate::native::PropertyFamily::Link);
    assert_eq!(
        support.links()[0].as_ref().expect("link").subelements(),
        vec!["Face1"]
    );
    let crate::native::PropertyBody::Persisted { dynamic, .. } = &support.body else {
        panic!("support property is not persisted");
    };
    assert_eq!(dynamic.as_ref().and_then(|meta| meta.read_only), Some(true));
    let members = properties
        .iter()
        .find(|property| property.name == "Members")
        .expect("members");
    assert_eq!(members.links().len(), 2);
    assert_eq!(
        members.links()[0].as_ref().expect("link").object(),
        Some("fcstd:native:object#Sketch")
    );
    assert!(members.links()[1].is_none());
    let transient = properties
        .iter()
        .find(|property| property.name == "TransientState")
        .expect("transient");
    assert!(transient.is_transient());
    assert_eq!(transient.status, Some(8));
    let payload = properties
        .iter()
        .find(|property| property.name == "Payload")
        .expect("payload");
    assert_eq!(payload.side_entries(), vec!["Payload.bin"]);
    let shape = properties
        .iter()
        .find(|property| property.name == "Shape")
        .expect("shape");
    assert_eq!(shape.family, crate::native::PropertyFamily::Geometry);
    assert_eq!(shape.side_entries(), vec!["Shape.brp"]);
    let shape_payloads = crate::test_support::shape_payloads(result.ir());
    assert_eq!(shape_payloads.len(), 1);
    assert_eq!(shape_payloads[0].payload.topology_version(), Some(1));
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.curves.len(), 8);
    match &result.ir().geometry.curves[0].geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            assert_eq!([origin.x, origin.y, origin.z], [10.0, 20.0, 30.0]);
            assert_eq!([direction.x, direction.y, direction.z], [1.0, 0.0, 0.0]);
        }
        other => panic!("unexpected curve {other:?}"),
    }
    match &result.ir().geometry.curves[1].geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            assert_eq!(nurbs.degree(), 2);
            assert_eq!(nurbs.control_points().len(), 3);
            assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            assert!(nurbs.weights().is_none());
        }
        other => panic!("unexpected curve {other:?}"),
    }
    assert_eq!(result.ir().geometry.procedural_curves.len(), 2);
    match result.ir().geometry.procedural_curves[0].definition() {
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(
            definition_payload,
        ) => {
            let parameter_range = definition_payload.parameter_range();
            assert_eq!(parameter_range.endpoints(), [0.0, 5.0]);
        }
        other => panic!("unexpected trimmed construction {other:?}"),
    }
    match result.ir().geometry.procedural_curves[1].definition() {
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Offset(payload) => {
            let distance = wire::field::<f64>(&payload, "distance");
            let cadmpeg_ir::geometry::curve_offsets::OffsetSide::Direction {
                direction,
                support: None,
            } = payload.side()
            else {
                panic!("unexpected offset construction {payload:?}");
            };
            assert_eq!(distance, 2.0);
            assert_eq!([direction.x, direction.y, direction.z], [0.0, 0.0, 1.0]);
        }
        other => panic!("unexpected offset construction {other:?}"),
    }
    assert_eq!(result.ir().geometry.surfaces.len(), 7);
    match &result.ir().geometry.surfaces[0].geometry {
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            plane_surface,
        )) => {
            let origin = plane_surface.origin();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            assert_eq!([origin.x, origin.y, origin.z], [0.0, 0.0, 0.0]);
            assert_eq!([normal.x, normal.y, normal.z], [0.0, 0.0, 1.0]);
            assert_eq!([u_axis.x, u_axis.y, u_axis.z], [1.0, 0.0, 0.0]);
        }
        other => panic!("unexpected surface {other:?}"),
    }
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 4);
    assert!(matches!(
        result.ir().geometry.procedural_surfaces[0].definition(),
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(_)
    ));
    assert!(
        match result.ir().geometry.procedural_surfaces[1].definition() {
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
                matched_payload,
            ) => matches!((&matched_payload.parameter_interval(),), (None,)),
            _ => false,
        }
    );
    assert!(
        match result.ir().geometry.procedural_surfaces[2].definition() {
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Offset(
                matched_payload,
            ) => matched_payload.asm().is_none(),
            _ => false,
        }
    );
    assert!(matches!(
        result.ir().geometry.procedural_surfaces[3].definition(),
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(_)
    ));
    match &result.ir().geometry.surfaces[1].geometry {
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            assert_eq!((nurbs.u_degree(), nurbs.v_degree()), (1, 1));
            assert_eq!((nurbs.u_count(), nurbs.v_count()), (2, 2));
            assert_eq!(nurbs.poles().len(), 4);
            assert_eq!(nurbs.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(nurbs.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
            assert!(nurbs.weights().is_none());
        }
        other => panic!("unexpected surface {other:?}"),
    }
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.tessellations[0].vertices().len(), 3);
    assert_eq!(result.ir().model.tessellations[0].triangles(), [[0, 1, 2]]);
    assert!(result.ir().model.tessellations[0].of.body().is_none());
    assert!(result.ir().model.tessellations[0].of.faces().is_empty());
    assert_eq!(
        result.ir().model.tessellations[0]
            .chordal_deflection()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.01)
    );
    let entries = namespace
        .arena_as::<crate::native::EntryRecord>("entries")
        .expect("entries");
    let payload_entry = entries
        .iter()
        .find(|entry| entry.name() == "Payload.bin")
        .expect("payload entry");
    assert_eq!(payload_entry.referenced_by(), vec![payload.id.clone()]);
    assert_eq!(payload_entry.data(), b"payload");
    let ledger = namespace
        .arena_as::<crate::native::LogicalSpan>("logical_ledger")
        .expect("logical ledger");
    for entry in &entries {
        let mut spans = ledger
            .iter()
            .filter(|span| span.entry == entry.name())
            .collect::<Vec<_>>();
        spans.sort_by_key(|span| span.span.start());
        assert_eq!(spans.first().map(|span| span.span.start()), Some(0));
        assert_eq!(
            spans.last().map(|span| span.span.end()),
            Some(entry.byte_len())
        );
        assert!(spans
            .windows(2)
            .all(|pair| pair[0].span.end() == pair[1].span.start()));
    }
    assert!(ledger
        .iter()
        .filter(|span| span.entry == "Shape.brp")
        .all(|span| span.classification.as_str() == "typed"));
    assert!(ledger
        .iter()
        .filter(|span| span.entry == "Payload.bin")
        .all(|span| span.classification.as_str() == "named_opaque"));
    assert!(ledger
        .iter()
        .any(|span| span.entry == "Document.xml" && span.classification.as_str() == "typed"));
    assert!(ledger.iter().any(|span| {
        span.entry == "Document.xml" && span.classification.as_str() == "structural"
    }));
    let coverage = namespace
        .arena_as::<crate::native::ByteCoverageRecord>("byte_coverage")
        .expect("byte coverage");
    assert_eq!(coverage.len(), 1);
    assert!(coverage[0].exact);
    assert_eq!(coverage[0].logical_entry_count, entries.len());
    assert_eq!(
        coverage[0].logical_byte_len,
        entries
            .iter()
            .map(super::super::native::EntryRecord::byte_len)
            .sum::<u64>()
    );
    assert_eq!(
        coverage[0].classification_bytes.values().sum::<u64>(),
        coverage[0].logical_byte_len
    );
    assert!(coverage[0]
        .named_opaque_entries
        .contains(&"Payload.bin".to_owned()));
    let findings = crate::test_support::validate_native(result.ir());
    assert!(findings.is_empty(), "{findings:#?}");

    let mut corrupted = result.ir().clone();
    let missing_payload = ledger
        .iter()
        .filter(|span| span.entry != "Payload.bin")
        .cloned()
        .collect::<Vec<_>>();
    corrupted
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
        .set_arena(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "logical_ledger",
            &missing_payload,
        )
        .expect("replace logical ledger");
    assert!(crate::test_support::validate_native(&corrupted)
        .iter()
        .any(|finding| {
            finding
                .message
                .contains("logical ledger omits nonempty entry Payload.bin")
        }));
}

#[test]
fn rejects_inconsistent_object_dependency_envelopes() {
    let cases = [
        r#"<Document SchemaVersion="4"><Objects Count="1"><ObjectDeps Name="A" Count="0"/><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A"/></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="2" Dependencies="1"><ObjectDeps Name="A" Count="0"/><Object type="App::Feature" name="A"/><Object type="App::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"/><Object name="B"/></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1" Dependencies="1"><ObjectDeps Name="A" Count="1"><Dep Name="Missing"/></ObjectDeps><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A"/></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="2" Dependencies="1"><ObjectDeps Name="A" Count="0"/><ObjectDeps Name="A" Count="0"/><Object type="App::Feature" name="A"/><Object type="App::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"/><Object name="B"/></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="2" Dependencies="1"><ObjectDeps Name="B" Count="0"/><ObjectDeps Name="A" Count="0"/><Object type="App::Feature" name="A"/><Object type="App::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"/><Object name="B"/></ObjectData></Document>"#,
    ];

    for document in cases {
        assert!(matches!(
            parse_document_graph(document),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}

#[test]
fn rejects_ambiguous_persistence_carriers() {
    let cases = [
        r#"<Document schemaVersion="4"><Objects Count="0"/><ObjectData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="4" schemaVersion="4"><Objects Count="0"/><ObjectData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="0"/><Objects Count="0"/><ObjectData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="0"/><ObjectData Count="0"/><ObjectData Count="0"/></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="2" Dependencies="1"><ObjectDeps Name="A" Count="0"/><Object type="App::Feature" name="A"/><ObjectDeps Name="B" Count="0"/><Object type="App::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"/><Object name="B"/></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A"><Properties Count="0"/><Properties Count="0"/></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A" Extensions="True"><Extensions Count="0"/><Extensions Count="0"/><Properties Count="0"/></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A" Extensions="True"><Extensions Count="2"><Extension type="Vendor::First" name="Same"/><Extension type="Vendor::Second" name="Same"/></Extensions><Properties Count="0"/></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A" Extensions="True"><Extensions Count="2"><Extension type="Vendor::Same" name="First"/><Extension type="Vendor::Same" name="Second"/></Extensions><Properties Count="0"/></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A" Extensions="True"><Properties Count="0"/><Extensions Count="0"/></Object></ObjectData></Document>"#,
    ];

    for document in cases {
        assert!(matches!(
            FcstdCodec.decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default()
            ),
            Err(cadmpeg_ir::DecodeFailure::Codec(
                cadmpeg_core::CodecError::Malformed(_)
            ))
        ));
    }
}

#[test]
fn binds_nested_extension_properties_to_their_enclosing_record() {
    let document = r#"<Document SchemaVersion="4">
<Objects Count="1"><Object type="App::Feature" name="A"/></Objects>
<ObjectData Count="1"><Object name="A" Extensions="True"><Extensions Count="2">
<Extension type="Vendor::First" name="First"><Properties Count="1"><Property name="FirstValue" type="App::PropertyString"><String value="first"/></Property></Properties></Extension>
<Extension type="Vendor::Second" name="Second"><Properties Count="1"><Property name="SecondValue" type="App::PropertyString"><String value="second"/></Property></Properties></Extension>
</Extensions><Properties Count="0"/></Object></ObjectData></Document>"#;
    let graph = parse_document_graph(document).expect("extension graph");
    let first = graph
        .extensions
        .iter()
        .find(|extension| extension.name == "First")
        .expect("first extension");
    let second = graph
        .extensions
        .iter()
        .find(|extension| extension.name == "Second")
        .expect("second extension");
    assert_eq!(
        graph
            .properties
            .iter()
            .find(|property| property.name == "FirstValue")
            .expect("first property")
            .owner,
        first.id
    );
    assert_eq!(
        graph
            .properties
            .iter()
            .find(|property| property.name == "SecondValue")
            .expect("second property")
            .owner,
        second.id
    );
}

#[test]
fn native_validation_rejects_duplicate_extension_identity() {
    let document = r#"<Document SchemaVersion="4">
<Objects Count="1"><Object type="App::Feature" name="A"/></Objects>
<ObjectData Count="1"><Object name="A" Extensions="True"><Extensions Count="1"><Extension type="Vendor::Extension" name="Extension"/></Extensions><Properties Count="0"/></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("extension graph");
    let mut corrupted = result.ir().clone();
    let mut extensions = corrupted
        .native
        .namespace_any("fcstd")
        .expect("namespace")
        .arena_as::<crate::native::ExtensionRecord>("extensions")
        .expect("extensions")
        .clone();
    extensions.push(extensions[0].clone());
    corrupted
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
        .set_arena(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "extensions",
            &extensions,
        )
        .expect("replace extensions");
    let findings = crate::test_support::validate_native(&corrupted);
    assert!(findings.iter().any(|finding| {
        finding.message.contains("duplicate FCStd native identity")
            || finding.message.contains("duplicates extension name")
    }));
}

#[test]
fn unknown_property_runtime_names_do_not_select_a_family_by_substring() {
    let document = r#"<Document SchemaVersion="4"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A"><Properties Count="1"><Property name="Custom" type="Vendor::PropertyLinkAndPropertyString"><Link value="A"/></Property></Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("unknown property runtime type is retained");
    let property = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace")
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("properties")
        .into_iter()
        .find(|property| property.name == "Custom")
        .expect("custom property");
    assert_eq!(property.family, crate::native::PropertyFamily::Unknown);
    assert!(property.links().is_empty());
}

#[test]
fn empty_and_absent_xlink_file_attributes_decode_to_one_typed_value() {
    let link = |markup: &str| {
        let parsed = roxmltree::Document::parse(markup).expect("parse XLink markup");
        super::xlink(parsed.root_element()).expect("decode XLink")
    };
    let empty = link(r#"<XLink file="" name="Body"/>"#);
    let absent = link(r#"<XLink name="Body"/>"#);
    assert_eq!(empty, absent);
    let empty = empty.as_ref().expect("link");
    assert_eq!(empty.document(), None);
    assert_eq!(empty.document_attribute(), None);
}

#[test]
fn both_xlink_list_property_types_use_xlink_sub_list_carriers() {
    for type_name in ["App::PropertyXLinkList", "App::PropertyXLinkSubList"] {
        let markup = format!(
            r#"<Property name="References" type="{type_name}"><XLinkSubList count="2"><XLink name="Local"/><XLink file="parts.FCStd" name="Remote" sub="Face1"/></XLinkSubList></Property>"#
        );
        let xml = roxmltree::Document::parse(&markup).unwrap();
        let links = { super::parse_link_targets(xml.root_element(), type_name).unwrap() };
        assert_eq!(links.len(), 2);
        let first = links[0].as_ref().expect("first link");
        let second = links[1].as_ref().expect("second link");
        assert_eq!(first.object(), Some("Local"));
        assert_eq!(first.document_name(), None);
        assert_eq!(second.object(), Some("Remote"));
        assert_eq!(second.document_name(), Some("parts.FCStd"));
        assert_eq!(second.subelements(), ["Face1"]);
        let invalid = markup.replace("XLinkSubList", "XLinkList");
        let xml = roxmltree::Document::parse(&invalid).unwrap();
        assert!(super::parse_link_targets(xml.root_element(), type_name).is_err());
    }
}

#[test]
fn link_child_framing_is_checked_before_reading_children() {
    for xml in [
        r#"<Links count="0"><Link/><Link/><Link/></Links>"#,
        r#"<Links count="1000000"/>"#,
        r#"<Links count="1"><Sub/></Links>"#,
    ] {
        let tree = roxmltree::Document::parse(xml).expect("framed XML");
        let result = super::counted_children(tree.root_element(), "Link", "App::PropertyLinkList");
        assert!(matches!(
            result,
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}

#[test]
fn property_value_xml_above_the_copy_bound_is_unreadable_with_a_loss() {
    let payload = "a".repeat(6 * 1024 * 1024);
    let document = format!(
        r#"<Properties Count="1"><Property name="P" type="App::PropertyString"><Outer><Middle><Leaf>{payload}</Leaf></Middle></Outer></Property></Properties>"#
    );
    let xml = cadmpeg_core::decode::tree::XmlDocument::original(
        roxmltree::Document::parse(&document).expect("XML"),
    );
    let mut properties = Vec::new();
    let mut losses = Vec::new();
    super::parse_properties(
        &xml,
        xml.root_element(),
        "owner",
        &mut properties,
        &mut losses,
    )
    .expect("a value copy above the bound skips the values");
    assert!(matches!(
        &properties[0].body,
        crate::native::PropertyBody::Unreadable(detail)
            if detail.contains("value copy bound")
    ));
    assert_eq!(
        properties[0].xml.text(),
        &document[xml
            .root_element()
            .first_element_child()
            .expect("property")
            .range()]
    );
    assert!(losses.iter().any(
        |loss| loss.message.contains("property owner/P is unreadable")
            && loss.message.contains("value copy bound")
    ));
}

#[test]
fn external_file_links_do_not_become_archive_side_entry_requirements() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="App::Feature" name="A"/></Objects><ObjectData Count="1"><Object name="A"><Properties Count="1"><Property name="Source" type="App::PropertyXLink"><XLink file="external.FCStd" name="Remote"/></Property></Properties></Object></ObjectData></Document>"#;
    let bytes = crate::test_support::test_archive::archive(document);
    let recovered = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap();
    assert!(crate::test_support::validate_native(recovered.ir()).is_empty());
}

#[test]
fn an_unreadable_entry_outside_the_direct_part_carrier_drops_no_exact_shape() {
    let property = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="Box.Shape.brp"/><X file="Note.bin"/></Property>"#;
    let document = format!(
        "<Document SchemaVersion=\"4\"><Objects Count=\"1\"><Object name=\"A\" type=\"T\"/></Objects><ObjectData Count=\"1\"><Object name=\"A\"><Properties Count=\"1\">{property}</Properties></Object></ObjectData></Document>"
    );
    for (unreadable, dropped) in [("Note.bin", false), ("Box.Shape.brp", true)] {
        let (drops, remaining) =
            crate::test_support::with_service_context(document.as_bytes(), |ctx| {
                let mut graph = parse(document.as_bytes(), "4", ctx).expect("exact-shape document");
                let drops = super::drop_unreadable(
                    ctx,
                    &mut graph,
                    &std::collections::BTreeSet::from([unreadable.to_owned()]),
                )
                .expect("bounded exact-shape carrier");
                (drops, graph.properties.len())
            });
        assert_eq!(drops.contains_key(unreadable), dropped, "{unreadable}");
        assert_eq!(remaining, usize::from(!dropped), "{unreadable}");
    }
}

#[test]
fn only_the_direct_part_entry_of_an_exact_shape_is_named_as_a_missing_shape() {
    let property = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="Box.Shape.brp"/><X file="Note.bin"/></Property>"#;
    let document = format!(
        "<Document SchemaVersion=\"4\"><Objects Count=\"1\"><Object name=\"A\" type=\"T\"/></Objects><ObjectData Count=\"1\"><Object name=\"A\"><Properties Count=\"1\">{property}</Properties></Object></ObjectData></Document>"
    );
    let payload = b"brep".to_vec();
    for (present, missing) in [("Box.Shape.brp", "Note.bin"), ("Note.bin", "Box.Shape.brp")] {
        let losses = crate::test_support::with_service_context(document.as_bytes(), |ctx| {
            let mut graph = parse(document.as_bytes(), "4", ctx).expect("exact-shape document");
            let entries = std::collections::BTreeMap::from([(
                present.to_owned(),
                cadmpeg_core::decode::View::over_retained(&payload),
            )]);
            let mut losses = Vec::new();
            super::resolve_side_entries(
                ctx,
                &mut graph.properties,
                &|name: &str| entries.contains_key(name),
                &std::collections::BTreeSet::new(),
                &mut losses,
            )
            .expect("a missing entry is a loss");
            losses
        });
        let [loss] = losses.as_slice() else {
            panic!("{present}: one loss: {losses:?}");
        };
        assert_eq!(
            loss.code,
            crate::loss::FreecadLossCode::PersistenceSideEntryUnresolved
                .note("")
                .code
        );
        assert!(
            loss.message.contains(missing),
            "{present}: {}",
            loss.message
        );
    }
}

/// An optional side entry the archive directory does not list breaks a
/// reference into a table read in full: its note pins Warning. An entry the
/// decode gave up adds no note beside its give-up.
#[test]
fn a_missing_optional_side_entry_is_noted_once_with_a_floor() {
    let property = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="Box.Shape.brp"/><X file="Note.bin"/></Property>"#;
    let document = format!(
        "<Document SchemaVersion=\"4\"><Objects Count=\"1\"><Object name=\"A\" type=\"T\"/></Objects><ObjectData Count=\"1\"><Object name=\"A\"><Properties Count=\"1\">{property}</Properties></Object></ObjectData></Document>"
    );
    let payload = b"brep".to_vec();
    for given_up in [false, true] {
        let losses = crate::test_support::with_service_context(document.as_bytes(), |ctx| {
            let mut graph = parse(document.as_bytes(), "4", ctx).expect("exact-shape document");
            let entries = std::collections::BTreeMap::from([(
                "Box.Shape.brp".to_owned(),
                cadmpeg_core::decode::View::over_retained(&payload),
            )]);
            let unreadable = if given_up {
                std::collections::BTreeSet::from(["Note.bin".to_owned()])
            } else {
                std::collections::BTreeSet::new()
            };
            let mut losses = Vec::new();
            super::resolve_side_entries(
                ctx,
                &mut graph.properties,
                &|name: &str| entries.contains_key(name),
                &unreadable,
                &mut losses,
            )
            .expect("an optional entry");
            losses
        });
        if given_up {
            assert!(losses.is_empty(), "{losses:?}");
        } else {
            assert_eq!(losses.len(), 1, "{losses:?}");
            assert_eq!(
                losses[0].code.local_code(),
                "metadata.persistence-side-entry-unresolved"
            );
            assert_eq!(
                losses[0].code.strict_floor(),
                Some(cadmpeg_ir::report::Severity::Warning)
            );
        }
    }
}

#[test]
fn only_a_payload_entry_drops_or_requires_its_geometry_property() {
    let cases = [
        (
            r#"<Property name="Shape" type="Part::PropertyPartShape"><Wrap><Part file="Box.Shape.brp"/></Wrap></Property>"#,
            "Box.Shape.brp",
            false,
        ),
        (
            r#"<Property name="Shape" type="Part::PropertyPartShape"><Part File="Box.Shape.brp"/></Property>"#,
            "Box.Shape.brp",
            false,
        ),
        (
            r#"<Property name="Mesh" type="Mesh::PropertyMeshKernel"><Mesh file="MeshKernel.bms"/><X file="Note.bin"/></Property>"#,
            "Note.bin",
            false,
        ),
        (
            r#"<Property name="Mesh" type="Mesh::PropertyMeshKernel"><Mesh file="MeshKernel.bms"/></Property>"#,
            "MeshKernel.bms",
            true,
        ),
        (
            r#"<Property name="Points" type="Points::PropertyPointKernel"><Points file="PointKernel.bin"/></Property>"#,
            "PointKernel.bin",
            true,
        ),
        (
            r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/><X file="Note.bin"/></Property>"#,
            "Note.bin",
            false,
        ),
    ];
    for (property, entry, needed) in cases {
        let document = format!(
            "<Document SchemaVersion=\"4\"><Objects Count=\"1\"><Object name=\"A\" type=\"T\"/></Objects><ObjectData Count=\"1\"><Object name=\"A\"><Properties Count=\"1\">{property}</Properties></Object></ObjectData></Document>"
        );
        let (dropped, resolves) =
            crate::test_support::with_service_context(document.as_bytes(), |ctx| {
                let mut graph = parse(document.as_bytes(), "4", ctx).expect("geometry document");
                let mut absent = parse(document.as_bytes(), "4", ctx).expect("geometry document");
                let drops = super::drop_unreadable(
                    ctx,
                    &mut graph,
                    &std::collections::BTreeSet::from([entry.to_owned()]),
                )
                .expect("bounded geometry property");
                let payload = b"payload".to_vec();
                let present: std::collections::BTreeMap<String, _> = [
                    "Box.Shape.brp",
                    "MeshKernel.bms",
                    "PointKernel.bin",
                    "Note.bin",
                ]
                .into_iter()
                .filter(|name| *name != entry)
                .map(|name| {
                    (
                        name.to_owned(),
                        cadmpeg_core::decode::View::over_retained(&payload),
                    )
                })
                .collect();
                let resolves = super::resolve_side_entries(
                    ctx,
                    &mut absent.properties,
                    &|name: &str| present.contains_key(name),
                    &std::collections::BTreeSet::new(),
                    &mut Vec::new(),
                )
                .is_ok();
                (drops.contains_key(entry), resolves)
            });
        assert_eq!(dropped, needed, "{property}");
        assert_eq!(resolves, !needed, "{property}");
    }
}

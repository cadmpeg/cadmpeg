// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::repro::*;
use cadmpeg_ir::CadIr;

fn failing_cube() -> (CadIr, cadmpeg_ir::report::check::Finding) {
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    let finding = crate::validate::validate_neutral(&document)
        .unwrap()
        .findings
        .into_iter()
        .find(|finding| finding.check == Check::GeometricConsistency)
        .unwrap();
    (document, finding)
}

#[test]
fn repro_closes_edge_and_shell_context_and_round_trips_document() {
    let (document, finding) = failing_cube();
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_eq!(bundle.document.geometry.shells.len(), 1);
    assert_eq!(bundle.document.geometry.faces.len(), 6);
    assert_eq!(bundle.document.geometry.coedges.len(), 24);
    assert_eq!(bundle.document.geometry.edges.len(), 12);
    assert_eq!(bundle.document.geometry.vertices.len(), 8);
    assert_eq!(bundle.document.geometry.points.len(), 8);
    let report = crate::validate::validate_neutral(&bundle.document).unwrap();
    assert!(report
        .findings
        .iter()
        .any(|finding| bundle.signature.reproduces(finding)));
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.check == Check::FragmentSkipped));
    let parsed: CadIr = json::from_slice(&json::to_vec(&bundle.document).unwrap()).unwrap();
    assert_eq!(parsed, bundle.document);
    assert!(parsed.fragment);
}

#[test]
fn repro_strips_names_paths_ids_and_metadata_and_preserves_context() {
    let (mut document, finding) = failing_cube();
    document.geometry.bodies[0].name = Some("PLANTED_NAME".into());
    let mut value = json::to_value(&document).unwrap();
    value["source"] = cadmpeg_core::json!({"identity": {"kind":"unclassified","format":"f3d"},
        "attributes": {"PLANTED_METADATA_KEY":"PLANTED_METADATA_VALUE", "file_path":"/PLANTED_FILE/secret-source.f3d", "private-member.f3z":"member-source.f3d"}});
    value["geometry"]["points"][0]["source_object"] = cadmpeg_core::json!({"format":"f3d", "object_id":"PLANTED_SOURCE_NAME",
        "instance_path":["PLANTED_MEMBER_PATH/member.cad"]});

    let old = value["geometry"]["points"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let text = json::to_string(&value)
        .unwrap()
        .replace(&old, "synthetic:PLANTED_PATH/file.cad:point#1");
    value = serde_json::from_str(&text).unwrap();
    document = json::from_value(value).unwrap();
    let mut options = CutOptions::default();
    options.context = json::from_value(cadmpeg_core::json!({"operation": ["opaque", 42]})).unwrap();
    let bundle = cut(&document, &finding, &options).unwrap();
    let json = json::to_string(&bundle).unwrap();
    for secret in [
        "PLANTED_NAME",
        "PLANTED_PATH",
        "file.cad",
        "PLANTED_METADATA_KEY",
        "PLANTED_METADATA_VALUE",
        "PLANTED_FILE",
        "secret-source.f3d",
        "private-member.f3z",
        "member-source.f3d",
        "PLANTED_SOURCE_NAME",
        "PLANTED_MEMBER_PATH",
        "member.cad",
    ] {
        assert!(!json.contains(secret), "{secret}");
    }
    let parsed: Bundle = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.context, options.context);
}

#[test]
fn repro_cut_caps_rows_and_serialized_bytes() {
    let (document, finding) = failing_cube();
    let mut rows = CutOptions::default();
    rows.max_rows = 1;
    assert!(cut(&document, &finding, &rows)
        .unwrap()
        .incomplete_reason
        .is_some());
    let mut bytes = CutOptions::default();
    bytes.max_serialized_bytes = 1;
    assert!(cut(&document, &finding, &bytes)
        .unwrap()
        .incomplete_reason
        .is_some());
}

#[test]
fn repro_edge_closure_keeps_pcurves_and_use_curve_carriers() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_ir::topology::{CoedgeUseCurve, PcurveUse};
    let (mut document, finding) = failing_cube();
    let mut carrier = document.geometry.curves[0].clone();
    carrier.id = cadmpeg_ir::ids::CurveId::mint("synthetic:use:curve#1").unwrap();
    let curve = carrier.id.clone();
    document.geometry.curves.push(carrier);
    let pcurve = cadmpeg_ir::ids::PcurveId::mint("synthetic:use:pcurve#1").unwrap();
    document.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    let coedge = document
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| Some(coedge.edge.as_str()) == finding.entity.as_deref())
        .unwrap();
    coedge.use_curve = Some(CoedgeUseCurve {
        curve,
        parameter_range: ParameterInterval::new([0.0, 10.0]).unwrap(),
    });
    coedge.pcurves.push(PcurveUse::new(pcurve));
    document.finalize();
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_eq!(bundle.document.geometry.pcurves.len(), 1);
    assert!(bundle.document.geometry.coedges.iter().any(|coedge| coedge
        .use_curve
        .as_ref()
        .is_some_and(|use_curve| {
            bundle
                .document
                .geometry
                .curves
                .iter()
                .any(|curve| curve.id == use_curve.curve)
        })));
    assert!(bundle
        .document
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .all(|use_| bundle
            .document
            .geometry
            .pcurves
            .iter()
            .any(|curve| curve.id == use_.pcurve)));
}

#[test]
fn repro_display_name_equal_to_a_geometry_tag_is_redacted() {
    let (mut document, finding) = failing_cube();
    document.geometry.bodies[0].name = Some("line".into());
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_ne!(
        bundle.document.geometry.bodies[0].name.as_deref(),
        Some("line")
    );
    assert!(crate::validate::validate_neutral(&bundle.document)
        .unwrap()
        .findings
        .iter()
        .any(|finding| bundle.signature.reproduces(finding)));
}

#[test]
fn repro_classified_source_keeps_codec_and_strips_declarations() {
    use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
    let (mut document, finding) = failing_cube();
    let matched = DialectMatch::admitted(cadmpeg_core::dialect_id!("f3d:manifest-3-2-0-0"))
        .with_declared_entry(
            cadmpeg_core::nonblank_literal!("carrier"),
            "PLANTED_MEMBER/source.cad",
        );
    document.source = Some(cadmpeg_ir::SourceMeta::classified(
        DialectLayers::of(matched),
        std::collections::BTreeMap::default(),
    ));
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_eq!(bundle.document.source.as_ref().unwrap().format(), "f3d");
    assert_eq!(bundle.signature.codec.as_str(), "f3d");
    assert!(!json::to_string(&bundle).unwrap().contains("PLANTED_MEMBER"));
}

fn assembly_boundary_document() -> (CadIr, cadmpeg_ir::report::check::Finding) {
    let (document, finding) = failing_cube();
    let mut value = json::to_value(&document).unwrap();
    let sibling: serde_json::Value = serde_json::from_str(
        &json::to_string(&document)
            .unwrap()
            .replace("synthetic:cube:", "synthetic:sibling:"),
    )
    .unwrap();
    let first_body = value["geometry"]["bodies"][0]["id"].clone();
    let second_body = sibling["geometry"]["bodies"][0]["id"].clone();
    let surface = value["geometry"]["faces"][0]["surface"].clone();
    for home in ["geometry", "model"] {
        let arenas = value[home].as_object_mut().unwrap();
        for (arena, rows) in sibling[home].as_object().unwrap() {
            if let (Some(target), Some(source)) = (
                arenas
                    .get_mut(arena)
                    .and_then(serde_json::Value::as_array_mut),
                rows.as_array(),
            ) {
                target.extend(source.iter().cloned());
            }
        }
    }
    value["geometry"]["faces"][6]["surface"] = surface;
    value["model"]["product_definitions"] = cadmpeg_core::json!([
        {"id":"synthetic:assembly:definition#1", "kind":"part", "bom_properties":{}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[], "bodies":[first_body]},
        {"id":"synthetic:assembly:definition#2", "kind":"part", "bom_properties":{}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[], "bodies":[second_body]}
    ]);
    value["geometry"]["points"][0]["source_object"] = cadmpeg_core::json!({
        "format":"f3d", "object_id":"synthetic:assembly:definition#1",
        "instance_path":["synthetic:assembly:definition#2"]
    });
    (json::from_value(value).unwrap(), finding)
}

#[test]
fn repro_closure_stops_before_a_sibling_body_with_a_shared_surface() {
    let (document, finding) = assembly_boundary_document();
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert_eq!(bundle.document.geometry.bodies.len(), 1);
    assert_eq!(bundle.document.geometry.faces.len(), 6);
    assert_eq!(bundle.document.geometry.shells.len(), 1);
    assert!(crate::validate::validate_neutral(&bundle.document)
        .unwrap()
        .findings
        .iter()
        .all(|finding| finding.check != Check::ReferentialIntegrity));
}

#[test]
fn repro_closure_stops_before_sibling_definitions_in_source_instance_paths() {
    let (document, finding) = assembly_boundary_document();
    let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
    assert!(bundle.document.model.product_definitions.is_empty());
    assert!(bundle.document.model.occurrences.is_empty());
    assert_eq!(bundle.document.geometry.bodies.len(), 1);
}

#[test]
fn repro_document_size_does_not_consume_the_closure_limit() {
    let (mut document, finding) = failing_cube();
    let limit = json::to_vec(&document).unwrap().len() + 4096;
    let rows = document.entity_count() + 10;
    let point = document.geometry.points[0].clone();
    for ordinal in 0..200 {
        let mut unrelated = point.clone();
        unrelated.id =
            cadmpeg_ir::ids::PointId::mint(format!("synthetic:unrelated:point#{ordinal}")).unwrap();
        document.geometry.points.push(unrelated);
    }
    document.finalize();
    assert!(json::to_vec(&document).unwrap().len() > limit);
    let mut options = CutOptions::default();
    options.max_rows = rows;
    options.max_serialized_bytes = limit;
    let bundle = cut(&document, &finding, &options).unwrap();
    assert!(bundle.incomplete_reason.is_none());
    assert_eq!(bundle.document.geometry.points.len(), 8);
}

#[test]
fn repro_strips_storage_external_and_file_paths_and_reloads() {
    for storage in [
        cadmpeg_core::json!({
            "kind": "external",
            "path": "/PLANTED_EXT/secret-external.f3d",
            "document_id": "PLANTED_EXT_DOC"
        }),
        cadmpeg_core::json!({
            "kind": "file",
            "document": {
                "path": "/PLANTED_FILE_PATH/secret-child.f3d",
                "document_id": "PLANTED_FILE_DOC"
            },
            "source": {
                "identity": {"kind": "unclassified", "format": "f3d"},
                "attributes": {"origin": "PLANTED_SRC_ATTR"}
            }
        }),
    ] {
        let (document, finding) = failing_cube();
        let mut value = json::to_value(&document).unwrap();
        let body = value["geometry"]["bodies"][0]["id"].clone();
        value["model"]["product_definitions"] = cadmpeg_core::json!([{
            "id": "synthetic:cube:definition#1",
            "kind": "part",
            "bom_properties": {},
            "storage": storage,
            "occurrences": [],
            "instance_bodies": [],
            "bodies": [body]
        }]);
        let document: CadIr = json::from_value(value).unwrap();
        let bundle = cut(&document, &finding, &CutOptions::default()).unwrap();
        let dumped = json::to_string(&bundle).unwrap();
        for secret in [
            "PLANTED_EXT",
            "secret-external.f3d",
            "PLANTED_EXT_DOC",
            "PLANTED_FILE_PATH",
            "secret-child.f3d",
            "PLANTED_FILE_DOC",
            "PLANTED_SRC_ATTR",
        ] {
            assert!(!dumped.contains(secret), "{secret}");
        }
        let parsed: Bundle = serde_json::from_str(&dumped).unwrap();
        assert!(parsed.document.fragment);
    }
}

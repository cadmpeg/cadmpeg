// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::dressup::unread;
use super::{part_with_history, timeline_feature};
use crate::test_support::hops::EdgeLane;

pub(super) fn hole_case_setup(
    keywords: &str,
    classes: &[(&str, &str, u32)],
) -> (cadmpeg_ir::document::CadIr, crate::native::SldprtNative) {
    let ir = part_with_history(keywords.as_bytes(), classes);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    (ir, native)
}

pub(super) fn hole_name_record(
    lane_id: &str,
    ordinal: u32,
    offset: u64,
    value: &str,
    object_id: u32,
) -> crate::records::FeatureInputName {
    crate::records::FeatureInputName {
        id: format!("name-{ordinal}"),
        parent: lane_id.to_owned(),
        ordinal,
        offset,
        object_id: Some(crate::records::ObjectId::Id(
            crate::brep::feature_source::FeatureSourceId::try_from(object_id).unwrap(),
        )),
        value: value.to_owned(),
    }
}

pub(super) fn project_hole_with_witnessed<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    project_hole_on_planes(
        ir,
        histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
    )
}

/// [`project_hole_with_witnessed`] where the lane's plane table is
/// `plane_frames`.
fn project_hole_on_planes<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
    plane_frames: std::collections::HashMap<
        u32,
        crate::resolved_features::curves::SketchPlaneFrame,
    >,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    let lanes = [lane];
    let persistent = crate::design_v11::Persistent {
        faces: persistent_faces,
        wrapped: &[],
        bodies: &[],
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut stated = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(histories, &datums, &lanes).unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, histories).unwrap(),
        ..Default::default()
    };
    if let Some(node) = stated
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
    {
        let sketch_id = SketchId::mint("sldprt:model:sketch#test:Sketch1").unwrap();
        node.role = crate::design_read::nodes::Role::Sketch(Some(sketch_id.clone()));
        stated.sketches.push(crate::design_read::sketches::Sketch {
            id: sketch_id,
            name: Some("Sketch1".into()),
            configuration: Some("0".into()),
            placement: crate::design_read::sketches::SketchPlacement::Unresolved {},
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        });
    }
    let mut timeline = super::super::tree::timeline(histories).unwrap();
    let mut entries =
        super::super::parameters::Entries::new(histories, histories, &timeline).unwrap();
    entries.hold(&super::super::parameters::Readings::new(
        super::super::parameters::Decoded::new(
            &stated.parameters,
            &lanes,
            &crate::resolved_features::assembly::ConfigurationMaps::new(),
        ),
        ir.model
            .product_definitions
            .first()
            .and_then(|definition| definition.units.as_ref().map(|units| units.length)),
        None,
        std::collections::HashMap::new(),
    ));
    let mut objects = super::super::read::objects::Objects::read(
        &ctx,
        &[],
        histories,
        &lanes,
        None,
        witnessed,
        None,
    )
    .unwrap();
    if let (Some(hole_rec), Some(pos_rec)) = (
        histories[0].features.iter().find(|f| f.name == "Hole1"),
        histories[0].features.iter().find(|f| f.name == "Sketch1"),
    ) {
        objects.hole_positions.insert(hole_rec.id.clone(), pos_rec);
    }
    objects
        .plane_frames
        .insert(lanes[0].id.clone(), plane_frames);
    let hops = super::super::read::selections::Hops::read(
        &lanes,
        histories,
        witnessed.exact_profiles,
        None,
        persistent,
        Some(0),
        &mut Vec::new(),
    );
    let datums = crate::resolved_features::datums::Datums::default();
    let read = super::super::read::Read::new(
        histories,
        &lanes,
        &datums,
        &datums,
        hops,
        objects,
        ir.tolerances.angular.get(),
    );
    let scope = super::super::typed::Scope {
        ctx: &ctx,
        definition: &ir.design.scopes[0].definition,
        outside_profile: &std::collections::HashSet::new(),
        geometry: &ir.geometry,
        linear: ir.tolerances.linear.get(),
        configured: &[],
        active: None,
        built: None,
        sheet: crate::design_v11::sheet_metal::Inputs::default(),
    };
    let typed = super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read,
        &mut timeline,
        &entries,
        &scope,
        persistent,
    )
    .expect("project hole fixture");
    (timeline, typed)
}

#[test]
fn hole_start_resolves_walked_plane_face_without_datum_fallback() {
    use crate::brep::attrib::NativeIdentity;
    use crate::carchive::reader::{
        PlaneObject, SketchPlanePointer, WalkedFaceHop, WalkedFaceReference,
    };
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" id="2"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(2),
            }),
        }],
    );
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 180,
            end: 245,
            marker: 202,
            hops: vec![WalkedFaceHop {
                class: "moFromSktEntSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: vec![3, 0, 0, 0],
            }],
        }],
        std::collections::HashMap::from([(150, vec![0])]),
        std::collections::HashMap::new(),
    );
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 5, 1_500_000_000, 0, 3],
    }];
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

/// [`hole_case_setup`] whose body holds one cylindrical face.
pub(super) fn hole_case_setup_on_cylinder(
    keywords: &str,
    classes: &[(&str, &str, u32)],
) -> (cadmpeg_ir::document::CadIr, crate::native::SldprtNative) {
    let ir = super::decode(&super::with_history(
        crate::test_support::container::sldprt_with_body(
            &crate::test_support::parasolid::closed_cylinder_body(),
        ),
        keywords.as_bytes(),
        classes,
    ));
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    (ir, native)
}

/// A walked face of the placement sketch's plane supplies the start only when
/// it is a plane of that sketch: a face of a cylinder supplies none.
#[test]
fn hole_start_keeps_no_walked_plane_face_of_another_surface() {
    use crate::brep::attrib::NativeIdentity;
    use crate::carchive::reader::{
        PlaneObject, SketchPlanePointer, WalkedFaceHop, WalkedFaceReference,
    };

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" id="2"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup_on_cylinder(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(2),
            }),
        }],
    );
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 180,
            end: 245,
            marker: 202,
            hops: vec![WalkedFaceHop {
                class: "moFromSktEntSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: vec![3, 0, 0, 0],
            }],
        }],
        std::collections::HashMap::from([(150, vec![0])]),
        std::collections::HashMap::new(),
    );
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 5, 1_500_000_000, 0, 3],
    }];
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

#[test]
fn hole_start_resolves_explicit_datum_plane_without_face_reference() {
    use crate::carchive::reader::{PlaneObject, SketchPlanePointer};

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Plane1" Type="RefPlane" id="30"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Plane1", 30),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(30),
            }),
        }],
    );
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
}

/// A padded declared `moCompRefPlane_c` record of the principal plane that
/// `selector` names, after the class name and the feature number `before`.
fn padded_plane_record(before: u32, selector: u16) -> Vec<u8> {
    let mut bytes = b"moCompRefPlane_c".to_vec();
    bytes.extend([0; 8]);
    bytes.extend(before.to_le_bytes());
    bytes.extend(0x4f96_6817_u32.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(selector.to_le_bytes());
    bytes.extend([0; 27]);
    bytes.extend(1.0f64.to_le_bytes());
    bytes.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x68,
    ]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn hole_start_resolves_a_padded_principal_plane_record_through_the_plane_table() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::curves::SketchPlaneFrame;

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" Type="RefPlane" id="2"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    let mut payload = vec![0; 120];
    payload.extend(padded_plane_record(2, 3));
    payload.resize(512, 0);
    lane.native_payload = payload.into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let hole_start = |plane_frames| {
        let (timeline, _) = project_hole_on_planes(
            &ir,
            &native.feature_histories,
            lane.clone(),
            &[],
            witnessed,
            plane_frames,
        );
        let feature = timeline_feature(&timeline, "Hole1");
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole");
        };
        hole.start.clone()
    };
    let table = std::collections::HashMap::from([
        (2, SketchPlaneFrame::principal(PrincipalPlane::Front)),
        (3, SketchPlaneFrame::principal(PrincipalPlane::Top)),
        (4, SketchPlaneFrame::principal(PrincipalPlane::Right)),
    ]);
    let Some(start) = hole_start(table) else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
    assert!(hole_start(std::collections::HashMap::new()).is_none());
}

#[test]
fn hole_start_stays_unread_when_no_face_or_datum_is_stated() {
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

#[test]
fn hole_start_resolves_post_stop_comp_ref_plane_face_marker() {
    use crate::brep::attrib::NativeIdentity;
    use crate::records::FeatureInputClass;
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);

    let mut payload = vec![0u8; 100];
    // Synthetic moFaceRefPlnData_c trailer + moCompFace_c body + moFaceRef_c inline + MARKER + inline hop.
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
    payload.extend_from_slice(&[0u8; 24]);
    let face_ref_decl = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x0b, 0x00]);
    payload.extend_from_slice(b"moFaceRef_c");
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
    payload.extend_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    let hop_class = b"moSimpleSurfIdRep_c";
    let hop_off = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(hop_class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(hop_class);
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x06, 0x00]);
    payload.extend_from_slice(b"moFR_c");
    payload.extend_from_slice(&290_u16.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&1_500_000_000_u32.to_le_bytes());
    payload.extend_from_slice(&9_u32.to_le_bytes());
    let hole_offset = payload.len();
    payload.resize(hole_offset + 64, 0);

    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.classes = vec![
        FeatureInputClass {
            id: "cls-faceref".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(face_ref_decl).unwrap(),
            name: "moFaceRef_c".into(),
        },
        FeatureInputClass {
            id: "cls-hop".into(),
            parent: lane.id.clone(),
            ordinal: 1,
            offset: u64::try_from(hop_off).unwrap(),
            name: "moSimpleSurfIdRep_c".into(),
        },
    ];
    lane.names = vec![
        hole_name_record(&lane.id, 0, 50, "Sketch1", 10),
        hole_name_record(
            &lane.id,
            1,
            u64::try_from(hole_offset).unwrap(),
            "Hole1",
            11,
        ),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![77, 5, 1_500_000_000, 0, 9],
    }];
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected post-stop start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

#[test]
fn hole_start_keeps_the_plane_face_marker_when_the_walk_stops_inside_the_sketch() {
    use crate::brep::attrib::NativeIdentity;
    use crate::carchive::reader::{WalkedFaceHop, WalkedFaceReference};
    use crate::carchive::WalkStop;
    use crate::records::FeatureInputClass;
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);

    let mut payload = vec![0u8; 100];
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
    payload.extend_from_slice(&[0u8; 24]);
    let face_ref_decl = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x0b, 0x00]);
    payload.extend_from_slice(b"moFaceRef_c");
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
    payload.extend_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    let hop_class = b"moSimpleSurfIdRep_c";
    let hop_off = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(hop_class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(hop_class);
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x06, 0x00]);
    payload.extend_from_slice(b"moFR_c");
    payload.extend_from_slice(&290_u16.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&1_500_000_000_u32.to_le_bytes());
    payload.extend_from_slice(&9_u32.to_le_bytes());
    let hole_offset = payload.len();
    payload.resize(hole_offset + 64, 0);

    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.classes = vec![
        FeatureInputClass {
            id: "cls-faceref".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(face_ref_decl).unwrap(),
            name: "moFaceRef_c".into(),
        },
        FeatureInputClass {
            id: "cls-hop".into(),
            parent: lane.id.clone(),
            ordinal: 1,
            offset: u64::try_from(hop_off).unwrap(),
            name: "moSimpleSurfIdRep_c".into(),
        },
    ];
    lane.names = vec![
        hole_name_record(&lane.id, 0, 50, "Sketch1", 10),
        hole_name_record(
            &lane.id,
            1,
            u64::try_from(hole_offset).unwrap(),
            "Hole1",
            11,
        ),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 60,
            end: 70,
            marker: 64,
            hops: vec![WalkedFaceHop {
                class: "moSimpleSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: 3_u32.to_le_bytes().to_vec(),
            }],
        }],
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    );
    exact.insert_walk_stop(&lane.id, Some(WalkStop { at: 90, counter: 1 }));
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![77, 5, 1_500_000_000, 0, 9],
    }];
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected the plane-face marker");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
    let Some(native_name) = &picks.as_slice()[0].native else {
        panic!("native hop");
    };
    let cadmpeg_ir::design::names::NativeNameValue::Integers(values) = &native_name.value else {
        panic!("integer hop");
    };
    assert_eq!(values.as_slice(), &[77_i64, 5, 1_500_000_000, 0, 9]);
}

#[test]
fn hole_start_keeps_a_named_face_when_the_walk_stops_inside_the_sketch() {
    use crate::brep::attrib::NativeIdentity;
    use crate::carchive::reader::{WalkedFaceHop, WalkedFaceReference};
    use crate::carchive::WalkStop;
    use crate::records::FeatureInputClass;
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);

    let mut payload = vec![0u8; 100];
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
    payload.extend_from_slice(&[0u8; 24]);
    let face_ref_decl = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x0b, 0x00]);
    payload.extend_from_slice(b"moFaceRef_c");
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
    payload.extend_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    let hop_class = b"moSimpleSurfIdRep_c";
    let hop_off = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(hop_class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(hop_class);
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x06, 0x00]);
    payload.extend_from_slice(b"moFR_c");
    payload.extend_from_slice(&290_u16.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&1_500_000_000_u32.to_le_bytes());
    payload.extend_from_slice(&3_u32.to_le_bytes());
    let hole_offset = payload.len();
    payload.resize(hole_offset + 64, 0);

    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.classes = vec![
        FeatureInputClass {
            id: "cls-faceref".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(face_ref_decl).unwrap(),
            name: "moFaceRef_c".into(),
        },
        FeatureInputClass {
            id: "cls-hop".into(),
            parent: lane.id.clone(),
            ordinal: 1,
            offset: u64::try_from(hop_off).unwrap(),
            name: "moSimpleSurfIdRep_c".into(),
        },
    ];
    lane.names = vec![
        hole_name_record(&lane.id, 0, 50, "Sketch1", 10),
        hole_name_record(
            &lane.id,
            1,
            u64::try_from(hole_offset).unwrap(),
            "Hole1",
            11,
        ),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 60,
            end: 70,
            marker: 64,
            hops: vec![WalkedFaceHop {
                class: "moSimpleSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: 9_u32.to_le_bytes().to_vec(),
            }],
        }],
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    );
    exact.insert_walk_stop(&lane.id, Some(WalkStop { at: 90, counter: 1 }));
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![77, 5, 1_500_000_000, 0, 9],
    }];
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected the walked face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
    let Some(native_name) = &picks.as_slice()[0].native else {
        panic!("native hop");
    };
    let cadmpeg_ir::design::names::NativeNameValue::Integers(values) = &native_name.value else {
        panic!("integer hop");
    };
    assert_eq!(values.as_slice(), &[77_i64, 5, 1_500_000_000, 0, 9]);
}

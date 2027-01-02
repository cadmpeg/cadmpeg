// SPDX-License-Identifier: Apache-2.0
//! Decode tests of the v11 design of a part.

use crate::test_support::design;
use crate::test_support::history::with_history;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;
use std::io::Cursor;
use std::sync::LazyLock;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{
    CodecName, NameEntry, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::loss::LossNote;

use super::read::selections::Hops;
use crate::loss::SldprtLossCode;
use crate::resolved_features::walked_patterns::WalkedPatterns;
use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

const ROOT: &str = "sldprt:model:product-definition#root";

fn decoded(source: &[u8]) -> DecodeResult {
    SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(source)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn decode(source: &[u8]) -> CadIr {
    decoded(source).ir().clone()
}

fn decoded_history(keywords: &[u8], classes: &[(&str, &str, u32)]) -> DecodeResult {
    decoded(&with_history(
        sldprt_with_body(&triangle_body()),
        keywords,
        classes,
    ))
}

fn feature_named<'a>(ir: &'a CadIr, name: &str) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

pub(crate) fn part_with_history(keywords: &[u8], classes: &[(&str, &str, u32)]) -> CadIr {
    decoded_history(keywords, classes).ir().clone()
}

#[test]
fn scene_light_classes_keep_lights_out_of_the_design_timeline() {
    let keywords = br#"<Keywords Name="Part">
        <Feature Name="Light A" Type="Localized light" id="34"/>
        <Feature Name="Light B" Type="Localized light" id="36"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="38"/>
        <Feature Name="Unknown" Type="Other operation" id="40"/>
    </Keywords>"#;
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        keywords,
        &[("moExtrusion_c", "Boss", 38)],
    );
    let name = b"moDirectionLight_c";
    let mut scene = vec![0xff, 0xff, 0x01, 0x00];
    scene.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    scene.extend_from_slice(name);
    for id in [34_u32, 36] {
        scene.extend_from_slice(&crate::layout::display_lists_scene_source_binding::MARKER_VALUE);
        scene.extend_from_slice(&id.to_le_bytes());
    }
    source.extend(make_block(0x42, "Contents/Scene", &scene));
    let ir = decode(&source);
    let names: Vec<_> = ir
        .design
        .features
        .iter()
        .filter_map(|f| f.name.as_deref())
        .collect();
    assert!(!names.contains(&"Light A"));
    assert!(!names.contains(&"Light B"));
    assert!(names.contains(&"Unknown"));
    let FeatureOperation::Extrude(extrude) = &design::feature(&ir, "Boss").definition.operation
    else {
        panic!("expected an extrude")
    };
    assert_eq!(
        extrude.output.boolean,
        Some(cadmpeg_ir::design::options::Boolean::NewBody)
    );
}

fn witnessed() -> super::Witnessed<'static> {
    static NONE: LazyLock<(
        WalkedPatterns,
        crate::resolved_features::profiles::ExactProfiles,
    )> = LazyLock::new(Default::default);
    let (patterns, exact_profiles) = &*NONE;
    super::Witnessed {
        patterns,
        exact_profiles,
    }
}

fn objects<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &'a [crate::records::FeatureInputLane],
) -> super::read::objects::Objects<'a> {
    let ctx = service_decode_context();
    super::read::objects::Objects::read(
        &ctx,
        &[],
        histories,
        lanes,
        (None, None, None),
        witnessed(),
        &mut crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap()
}

pub(super) fn no_ids() -> super::Persistent<'static> {
    super::Persistent {
        faces: &[],
        wrapped: &[],
        bodies: &[],
    }
}

fn noted(notes: &[LossNote], code: SldprtLossCode) -> Option<&LossNote> {
    notes.iter().find(|note| note.code == code.kind())
}

fn body_ids(ir: &CadIr) -> Vec<String> {
    ir.geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect()
}

pub(crate) fn assert_no_design_findings(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    let design = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Design)
        .collect::<Vec<_>>();
    assert!(design.is_empty(), "{design:#?}");
}

const BRACKET: &[u8] = br#"<Keywords Name="Bracket">
            <Feature Name="Annotations" Type="Annotations" id="101"/>
            <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
            <Feature Name="Group" Type="FtrFolder" id="110">
                <Extrusion Name="Boss" Type="BossExtrude" id="7">
                    <Dimension Name="D1">12.5mm</Dimension>
                    <Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>
                </Extrusion>
            </Feature>
            <Fillet Name="Fillet1" id="9" Suppressed="1"/>
            <Feature Name="Odd" Type="CustomOperation" id="11"/>
        </Keywords>"#;

const BRACKET_CLASSES: &[(&str, &str, u32)] = &[
    ("moDetailCabinet_c", "Annotations", 101),
    ("moOriginProfileFeature_c", "Origin", 106),
    ("moFtrFolder_c", "Group", 110),
];

#[test]
fn feature_tree_is_one_timeline_of_the_root_definition() {
    let ir = part_with_history(BRACKET, BRACKET_CLASSES);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope: {:#?}", ir.design.scopes);
    };
    assert_eq!(scope.definition.as_str(), ROOT);
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert_eq!(definition.id.as_str(), ROOT);
    let bodies = body_ids(&ir);
    assert!(!bodies.is_empty());
    assert_eq!(
        definition
            .bodies
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<Vec<_>>(),
        bodies
    );

    let [Container::Ordered {
        id,
        kind: OrderedKind::Timeline,
        members,
        folders,
        rollback: None,
        placement: None,
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one timeline: {:#?}", ir.design.containers);
    };
    assert_eq!(scope.roots, vec![id.clone()]);
    let names = members
        .iter()
        .map(|member| {
            let Member::Feature(feature) = member else {
                panic!("feature member");
            };
            ir.design
                .features
                .iter()
                .find(|candidate| &candidate.id == feature)
                .and_then(|feature| feature.name.clone())
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["Origin", "Sketch1", "Boss", "Fillet1", "Odd"]);
    assert_eq!(
        folders,
        &[Folder {
            name: Some("Group".to_owned()),
            ..Folder::new(1, 2)
        }]
    );

    let family = |name: &str| match &design::feature(&ir, name).definition.operation {
        FeatureOperation::Unresolved { family, .. } => Some(*family),
        _ => None,
    };
    assert!(matches!(
        &design::feature(&ir, "Origin").definition.operation,
        FeatureOperation::Datum(datum) if matches!(&datum.element, DatumElement::Points(points) if points.len() == 1)
    ));
    assert_eq!(family("Sketch1"), Some(OperationFamily::Sketch));
    assert!(matches!(
        design::feature(&ir, "Boss").definition.operation,
        FeatureOperation::Extrude(_)
    ));
    assert!(matches!(
        design::feature(&ir, "Fillet1").definition.operation,
        FeatureOperation::Fillet(_)
    ));
    assert!(matches!(
        &design::feature(&ir, "Odd").definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "sldprt:CustomOperation"
    ));
    assert_eq!(
        design::feature(&ir, "Fillet1").suppressed,
        Some(Dimension::Literal(true))
    );
    assert_eq!(
        design::feature(&ir, "Boss").suppressed,
        Some(Dimension::Literal(false))
    );
    let boss = design::feature(&ir, "Boss");
    assert_eq!(
        boss.id,
        crate::history::project::neutral_feature_id(
            boss.native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .unwrap()
        )
        .unwrap()
    );

    let [current] = scope.current.as_slice() else {
        panic!("one current state");
    };
    assert_eq!(
        current.at,
        Position::After(Member::Container(id.clone())),
        "the part stores no current mark, so the timeline's rollback is unstated"
    );
    assert_eq!(
        current
            .bodies
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<Vec<_>>(),
        bodies
    );
    assert_no_design_findings(&ir);
}

#[test]
fn part_without_a_history_states_no_design() {
    let ir = decode(&sldprt_with_body(&triangle_body()));
    assert!(!ir.geometry.bodies.is_empty());
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.features.is_empty());
    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(root.is_root());
    assert_eq!(
        root.bodies,
        ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
    );
}

fn expression_json(
    parameter: &cadmpeg_ir::design::parameter::DesignParameter,
) -> serde_json::Value {
    json::to_value(&parameter.definition).unwrap()["value"].clone()
}

#[test]
fn configurations_mark_the_active_one() {
    use cadmpeg_ir::design::configuration::MaterialRef;

    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" SourceIndex="0" Material="Steel"/>
            <Configuration Name="Long" SourceIndex="1" Material="Aluminum"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        </Keywords>"#,
        &[],
    );
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let names = ir
        .design
        .configurations
        .iter()
        .map(|configuration| {
            configuration
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
        })
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("Default"), Some("Long")]);
    let active = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "Default")
        })
        .unwrap();
    assert_eq!(scope.active_configuration.as_ref(), Some(&active.id));
    assert!(active.materials.is_empty());
    assert_eq!(
        active.id,
        crate::history::project::neutral_configuration_id(
            active
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .unwrap()
        )
        .unwrap()
    );
    let long = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "Long")
        })
        .unwrap();
    assert!(matches!(
        long.materials.as_slice(),
        [material] if material.target.is_none()
            && material.material == MaterialRef::Named(cadmpeg_core::nonblank_literal!("Aluminum"))
    ));
    assert_no_design_findings(&ir);
}

#[test]
fn a_configuration_is_placed_by_its_history_list() {
    let ir = part_with_history(
        br#"<Keywords Name="Bracket">
            <Configuration Name="Long" SourceIndex="1"/>
            <Configuration Name="Default" SourceIndex="0"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        </Keywords>"#,
        &[],
    );
    let mut positions = ir
        .design
        .configurations
        .iter()
        .map(|configuration| {
            (
                configuration
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str),
                configuration.position,
            )
        })
        .collect::<Vec<_>>();
    positions.sort_unstable();
    assert_eq!(
        positions,
        [(Some("Default"), Some(1)), (Some("Long"), Some(0))]
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_lone_configuration_without_source_index_is_the_active_one() {
    let keywords: [&[u8]; 2] = [
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default" id="0"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        </Keywords>"#,
        br#"<Keywords Name="Bracket">
            <Configuration Name="Default"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        </Keywords>"#,
    ];
    for keywords in keywords {
        let ir = part_with_history(keywords, &[]);
        let [scope] = ir.design.scopes.as_slice() else {
            panic!("one scope");
        };
        let [design] = ir.design.configurations.as_slice() else {
            panic!("one design configuration: {:#?}", ir.design.configurations);
        };
        assert!(design.name.as_ref().is_some_and(|name| name == "Default"));
        assert!(design.native_ref.is_some());
        assert_eq!(scope.active_configuration.as_ref(), Some(&design.id));
        let [current] = scope.current.as_slice() else {
            panic!("one current state");
        };
        assert_eq!(
            current
                .bodies
                .iter()
                .map(|body| body.as_str().to_owned())
                .collect::<Vec<_>>(),
            body_ids(&ir)
        );
        assert_no_design_findings(&ir);
    }
}

fn identified_triangle(face: &[u32], body: u32) -> Vec<u8> {
    use crate::test_support::parasolid::{int_list_attribute, triangle_nodes};

    let mut nodes = triangle_nodes();
    int_list_attribute(&mut nodes, "FACE_ID_2001", &[9, 9, 1, 1], 1100, 10, face);
    int_list_attribute(&mut nodes, "ATOM_ID_2001", &[9, 1], 1110, 900, &[body]);
    nodes.stream_body()
}

fn native_name(values: &[i64]) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Integers(values.to_vec()),
    }
}

const BOSS: &[u8] = br#"<Keywords Name="Bracket">
    <Extrusion Name="Boss" Type="BossExtrude" id="7">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>
    </Extrusion>
</Keywords>"#;

#[test]
fn faces_and_bodies_are_named_by_their_persistent_ids() {
    let ir = decode(&with_history(
        sldprt_with_body(&identified_triangle(&[72, 7, 0x6523_4178, 0, 3], 41)),
        BOSS,
        &[],
    ));
    let [face] = ir.geometry.faces.as_slice() else {
        panic!("one face");
    };
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    let entries = ir.design.names.entries();
    assert_eq!(entries.len(), 2, "{entries:#?}");
    assert_eq!(
        entries.get(&EntityRef::Face(face.id.clone())),
        Some(&NameEntry {
            name: Some(TopoName::Blend {
                feature: design::feature(&ir, "Boss").id.clone(),
                between: Vec::new(),
                index: Some(3),
            }),
            native: Some(native_name(&[72, 7, 0x6523_4178, 0, 3])),
            ..NameEntry::new()
        })
    );
    assert_eq!(
        entries.get(&EntityRef::Body(body.id.clone())),
        Some(&NameEntry {
            native: Some(native_name(&[41])),
            ..NameEntry::new()
        })
    );
    assert!(ir.design.evaluations.is_empty());
    assert_no_design_findings(&ir);
}

fn face_name_of(face: &[u32]) -> (CadIr, Option<TopoName>) {
    let ir = decode(&with_history(
        sldprt_with_body(&identified_triangle(face, 41)),
        BOSS,
        &[],
    ));
    let entry = ir
        .design
        .names
        .entries()
        .get(&EntityRef::Face(ir.geometry.faces[0].id.clone()))
        .cloned();
    let entry = entry.unwrap_or_else(|| panic!("an entry for {face:?}"));
    assert_eq!(
        entry.native,
        Some(native_name(
            &face.iter().copied().map(i64::from).collect::<Vec<_>>()
        ))
    );
    assert_no_design_findings(&ir);
    (ir, entry.name)
}

#[test]
fn face_names_state_the_role_and_index_their_class_stores() {
    use cadmpeg_ir::design::names::GenerationRole;

    const STAMP: u32 = 0x6523_4178;
    let generated = |ir: &CadIr, role: Option<GenerationRole>, index: Option<u32>| {
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: design::feature(ir, "Boss").id.clone(),
            role,
            generator: None,
            index,
        })
    };
    let other = |code: &str| {
        Some(GenerationRole::Other(
            CodecName::try_from(code.to_owned()).unwrap(),
        ))
    };
    for (face, role, index) in [
        (
            &[74, 7, STAMP, 0, 5][..],
            Some(GenerationRole::Side),
            Some(5),
        ),
        (
            &[83, 7, STAMP, 0, 5, u32::MAX, 1][..],
            Some(GenerationRole::Side),
            Some(5),
        ),
        (
            &[40, 7, STAMP, 0, 0, 0][..],
            Some(GenerationRole::Start),
            Some(0),
        ),
        (
            &[81, 7, STAMP, 0, 1, 4, 0][..],
            Some(GenerationRole::End),
            Some(4),
        ),
        (&[36, 7, STAMP, 0][..], None, None),
        (&[49, 7, STAMP, 0, 2, 0][..], other("sldprt:49"), None),
        (&[40, 7, STAMP, 0, 2, 0][..], other("sldprt:40"), None),
    ] {
        let (ir, name) = face_name_of(face);
        assert_eq!(name, generated(&ir, role, index), "{face:?}");
    }
}

#[track_caller]
fn assert_face_keeps_only_its_native_name(path: &[u32], keywords: &[u8]) {
    let ir = decode(&with_history(
        sldprt_with_body(&identified_triangle(path, 41)),
        keywords,
        &[],
    ));
    let face = &ir.geometry.faces[0];
    assert_eq!(
        ir.design
            .names
            .entries()
            .get(&EntityRef::Face(face.id.clone())),
        Some(&NameEntry {
            native: Some(native_name(
                &path
                    .iter()
                    .map(|value| i64::from(*value))
                    .collect::<Vec<_>>()
            )),
            ..NameEntry::new()
        })
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_face_whose_producer_is_no_feature_keeps_only_its_native_name() {
    assert_face_keeps_only_its_native_name(&[72, 99, 0x6523_4178, 0, 3], BOSS);
}

#[test]
fn a_face_whose_producer_id_several_records_carry_keeps_only_its_native_name() {
    assert_face_keeps_only_its_native_name(
        &[72, 7, 0x6523_4178, 0, 3],
        br#"<Keywords Name="Bracket">
    <Extrusion Name="Boss" Type="BossExtrude" id="7">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="7"/>
    </Extrusion>
</Keywords>"#,
    );
}

const TWO_CONFIGURATIONS: &[u8] = br#"<Keywords Name="Bracket">
    <Configuration Name="First" SourceIndex="0"/>
    <Configuration Name="Second" SourceIndex="1"/>
    <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
    <Sketch Name="Sketch2" Type="ProfileFeature" id="12"/>
</Keywords>"#;

#[test]
fn a_configuration_that_is_not_active_has_its_stored_state() {
    use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
    use cadmpeg_ir::design::refs::Evaluated;

    let mut source = with_history(
        crate::test_support::container::sldprt_with_colliding_sites(),
        TWO_CONFIGURATIONS,
        &[],
    );
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    let ir = decode(&source);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let configuration = |name: &str| {
        ir.design
            .configurations
            .iter()
            .find(|configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|stored| stored == name)
            })
            .unwrap()
            .id
            .clone()
    };
    assert_eq!(scope.active_configuration, Some(configuration("Second")));
    let [current] = scope.current.as_slice() else {
        panic!("one current state");
    };
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation: {:#?}", ir.design.evaluations);
    };
    assert_eq!(evaluation.scope, scope.definition);
    assert_eq!(evaluation.configuration, Some(configuration("First")));
    assert_eq!(
        evaluation.of,
        Evaluated::State(Position::After(Member::Feature(
            design::feature(&ir, "Boss").id.clone()
        )))
    );
    assert_eq!(evaluation.status, EvaluationStatus::Current);
    let content = evaluation.content.as_ref().unwrap();
    assert_eq!(content.base, StateBase::Empty);
    let records = &content.delta.records;
    let [body] = records.bodies.as_slice() else {
        panic!("one body: {records:#?}");
    };
    assert!(!current.bodies.contains(&body.id));
    assert_eq!(records.faces.len(), 1);
    assert_eq!(records.vertices.len(), 3);
    assert_eq!(records.points.len(), 3);
    assert!(records
        .points
        .iter()
        .all(|point| point.position().get().x < 10_000.0));
    assert!(content.delta.removed.is_empty());
    assert_no_design_findings(&ir);
}

fn sketch_and_extrude() -> (
    CadIr,
    crate::native::SldprtNative,
    crate::design_read::DesignRead,
) {
    let (ir, read) = state_zero::read_fixture(10.0);
    let native = crate::test_support::native::sldprt_native(&ir);
    (ir, native, read)
}

#[test]
fn principal_planes_are_datums_on_the_principal_planes() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};

    let (ir, _, _) = sketch_and_extrude();
    for (name, entity) in [
        ("Front", PrincipalEntity::XyPlane),
        ("Top", PrincipalEntity::XzPlane),
        ("Right", PrincipalEntity::YzPlane),
    ] {
        let FeatureOperation::Datum(datum) = &design::feature(&ir, name).definition.operation
        else {
            panic!("{name} is no datum");
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("{name} is no plane");
        };
        let [input] = plane.inputs.as_slice() else {
            panic!("{name} has one input");
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("{name} picks");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("{name} names its pick");
        };
        assert!(matches!(
            picks.as_slice(),
            [pick] if pick.target == PickTarget::Principal { entity, container: None }
        ));
    }
    assert_no_design_findings(&ir);
}

#[test]
fn a_sketch_and_its_extrude_are_typed_with_their_dimensions() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sketch::{DefiningRole, DistanceAxis, Operand, SketchRelation};
    use cadmpeg_ir::design::options::Boolean;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let (mut ir, native, read) = sketch_and_extrude();
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let definition = ir.design.scopes[0].definition.clone();
    let entries = super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::typed::project(
        &ir.model.tessellations,
        &read,
        &super::read::Read::new(
            &native.feature_histories,
            &[],
            &crate::resolved_features::datums::Datums::default(),
            &crate::resolved_features::datums::Datums::default(),
            Hops::default(),
            objects(&native.feature_histories, &native.feature_input_lanes),
            ir.tolerances,
        ),
        &mut timeline,
        &entries,
        &super::typed::Scope {
            ctx: &service_decode_context(),
            definition: &definition,
            outside_profile: &std::collections::HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .expect("the session admits the evaluation");
    assert!(typed.loss.is_none(), "{:?}", typed.loss);
    let sketches = typed.sketches;
    let [sketch] = sketches.records.as_slice() else {
        panic!("one sketch");
    };
    let feature = |name: &str| {
        timeline
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    assert_eq!(
        feature("Sketch1").definition.operation,
        FeatureOperation::Sketch(sketch.id.clone())
    );
    let corner = sketches
        .entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":b"))
        .unwrap();
    assert_eq!(corner.roles.len(), 2);
    assert!(corner
        .roles
        .iter()
        .any(|role| role.role == DefiningRole::End && role.of.as_str().ends_with(":l0")));
    let relation = |index: usize| {
        &sketches
            .constraints
            .iter()
            .find(|constraint| constraint.id.as_str().ends_with(&format!(":{index}")))
            .unwrap_or_else(|| panic!("constraint {index}"))
            .relation
    };
    assert!(sketches
        .constraints
        .iter()
        .all(|constraint| !constraint.id.as_str().ends_with(":0")));
    let point = |key: &str| {
        Operand::Entity(
            sketches
                .entities
                .iter()
                .find(|entity| entity.id.as_str().ends_with(key))
                .unwrap()
                .id
                .clone(),
        )
    };
    let width = entries.owned(&feature("Sketch1").id, "D1").unwrap().clone();
    assert_eq!(
        relation(1),
        &SketchRelation::Distance {
            a: point(":a"),
            b: point(":b"),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            sides: None,
            value: Dimension::Parameter(width.clone()),
        }
    );
    assert!(
        matches!(relation(2), SketchRelation::Native { kind, values, .. }
        if kind.as_str() == "sldprt:sgPntPntVertDist" && values.len() == 1)
    );
    assert!(
        matches!(relation(3), SketchRelation::Native { kind, operands, .. }
        if kind.as_str() == "sldprt:sketch-relation:17" && operands.len() == 1)
    );

    let FeatureOperation::Extrude(extrude) = &feature("Boss").definition.operation else {
        panic!(
            "the extrude is typed: {:?}",
            feature("Boss").definition.operation
        );
    };
    let depth = entries.owned(&feature("Boss").id, "D1").unwrap().clone();
    assert_eq!(
        extrude.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Parameter(depth.clone()))),
        })
    );
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    for parameter in [&width, &depth] {
        assert_eq!(
            typed.bound[parameter],
            ValueKind::Quantity(Quantity::LENGTH)
        );
    }

    let (parameters, _, _) = entries.parameters(
        &definition,
        &super::parameters::Readings {
            decoded: super::parameters::Decoded::new(
                &read.parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(UnitSymbol::Mm),
            length_places: None,
            bound: typed.bound,
            conic_ratio: std::collections::HashSet::new(),
            turns: std::collections::HashSet::new(),
            measured: typed.measured,
            driven: typed.references,
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    for parameter in &parameters {
        assert_eq!(
            expression_json(parameter)["kind"],
            "neutral",
            "{parameter:#?}"
        );
        assert!(parameter.value.is_some(), "{parameter:#?}");
    }
    let diameter = parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("D3")
        })
        .unwrap();
    assert_eq!(expression_json(diameter)["value"]["text"], "10[mm]");
    assert_eq!(diameter.display, None);
    ir.design.features = timeline.features;
    ir.design.parameters = parameters;
    ir.design.sketches = sketches.records;
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    ir.design.sketch_entities = sketches.entities;
    ir.design.sketch_constraints = sketches.constraints;
    assert_no_design_findings(&ir);
}

#[test]
fn a_point_at_the_center_of_a_circle_holds_the_center_role() {
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityRole};

    let (ir, native, mut read) = sketch_and_extrude();
    let center = SketchEntity::new(
        mint::<cadmpeg_ir::design::ids::SketchEntityId>("sldprt:model:sketch-entity#test:center"),
        read.sketches[0].id.clone(),
        SketchGeometry::try_from(Geometry::Point {
            position: cadmpeg_ir::math::Point2::new(25.0, 15.0),
        })
        .unwrap(),
    )
    .with_native_ref(Some("native:center".into()));
    read.sketch_entities.push(center);
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let definition = ir.design.scopes[0].definition.clone();
    let entries = super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::typed::project(
        &ir.model.tessellations,
        &read,
        &super::read::Read::new(
            &native.feature_histories,
            &[],
            &crate::resolved_features::datums::Datums::default(),
            &crate::resolved_features::datums::Datums::default(),
            Hops::default(),
            objects(&native.feature_histories, &[]),
            ir.tolerances,
        ),
        &mut timeline,
        &entries,
        &super::typed::Scope {
            ctx: &service_decode_context(),
            definition: &definition,
            outside_profile: &std::collections::HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .expect("the session admits the evaluation");
    let center = typed
        .sketches
        .entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":center"))
        .unwrap();
    assert_eq!(
        center.roles,
        vec![EntityRole {
            of: mint::<cadmpeg_ir::design::ids::SketchEntityId>(
                "sldprt:model:sketch-entity#test:hole"
            ),
            role: DefiningRole::Center,
        }]
    );
}

fn typed_timeline<'a>(
    ir: &CadIr,
    native: &'a crate::native::SldprtNative,
) -> (
    super::tree::Timeline,
    super::parameters::Entries<'a>,
    super::typed::Typed<'static>,
) {
    typed_timeline_of(ir, native, None)
}

fn typed_timeline_of<'a>(
    ir: &CadIr,
    native: &'a crate::native::SldprtNative,
    active: Option<usize>,
) -> (
    super::tree::Timeline,
    super::parameters::Entries<'a>,
    super::typed::Typed<'static>,
) {
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    typed_timeline_with(ir, native, active, objects)
}

fn typed_timeline_with<'a>(
    ir: &CadIr,
    native: &'a crate::native::SldprtNative,
    active: Option<usize>,
    objects: super::read::objects::Objects<'_>,
) -> (
    super::tree::Timeline,
    super::parameters::Entries<'a>,
    super::typed::Typed<'static>,
) {
    let lanes = native.feature_input_lanes.as_slice();
    let ctx = service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let read = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    typed_timeline_with_read(ir, native, active, objects, &read)
}

fn typed_timeline_with_read<'a>(
    ir: &CadIr,
    native: &'a crate::native::SldprtNative,
    active: Option<usize>,
    objects: super::read::objects::Objects<'_>,
    read: &crate::design_read::DesignRead,
) -> (
    super::tree::Timeline,
    super::parameters::Entries<'a>,
    super::typed::Typed<'static>,
) {
    typed_timeline_with_ids(ir, native, active, objects, read, None, no_ids())
}

fn typed_timeline_with_ids<'a>(
    ir: &CadIr,
    native: &'a crate::native::SldprtNative,
    active: Option<usize>,
    objects: super::read::objects::Objects<'_>,
    read: &crate::design_read::DesignRead,
    built: Option<usize>,
    persistent: super::Persistent<'static>,
) -> (
    super::tree::Timeline,
    super::parameters::Entries<'a>,
    super::typed::Typed<'static>,
) {
    let lanes = native.feature_input_lanes.as_slice();
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let mut entries = super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    entries.shown = super::parameters::repeats::shown_records(
        &native.feature_histories,
        &[],
        lanes,
        objects.witnessed.exact_profiles,
    );
    let unit = ir.model.product_definitions.first();
    let unit = unit.and_then(|definition| definition.units.as_ref().map(|units| units.length));
    let maps = crate::resolved_features::assembly::ConfigurationMaps::new();
    let stored = super::parameters::Decoded::new(&[], lanes, &maps);
    entries.own = stored.own_dimensions(&native.feature_histories, unit, None);
    let decoded = super::parameters::Decoded::new(&read.parameters, lanes, &maps);
    entries.hold(&super::parameters::Readings::new(
        decoded,
        unit,
        None,
        std::collections::HashMap::new(),
    ));
    let typed = super::typed::project(
        &ir.model.tessellations,
        read,
        &super::read::Read::new(
            &native.feature_histories,
            lanes,
            &crate::resolved_features::datums::Datums::default(),
            &crate::resolved_features::datums::Datums::default(),
            Hops::read(
                lanes,
                &native.feature_histories,
                witnessed().exact_profiles,
                None,
                persistent,
                active,
                &mut Vec::new(),
            ),
            objects,
            ir.tolerances,
        ),
        &mut timeline,
        &entries,
        &super::typed::Scope {
            ctx: &service_decode_context(),
            definition: &ir.design.scopes[0].definition,
            outside_profile: &std::collections::HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        persistent,
    )
    .expect("the session admits the evaluation");
    (timeline, entries, typed)
}

fn timeline_feature<'a>(
    timeline: &'a super::tree::Timeline,
    name: &str,
) -> &'a cadmpeg_ir::design::feature::Feature {
    &timeline.features[member_position(timeline, name)]
}

#[test]
fn a_reference_dimension_makes_the_tree_parameter_it_binds_driven() {
    use cadmpeg_ir::design::ops::sketch::SketchRelation;
    use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::scalar::FiniteReal;

    let (mut ir, native, mut read) = sketch_and_extrude();
    for constraint in &mut read.sketch_constraints {
        if constraint.id.as_str().ends_with(":4") {
            constraint.driving = Some(false);
        }
    }
    let (timeline, entries, typed) = typed_timeline_with_read(
        &ir,
        &native,
        None,
        objects(&native.feature_histories, &native.feature_input_lanes),
        &read,
    );
    assert!(typed.loss.is_none(), "{:?}", typed.loss);
    let hole = entries
        .owned(&timeline_feature(&timeline, "Sketch1").id, "D3")
        .unwrap()
        .clone();
    assert!(typed.sketches.constraints.iter().any(|constraint| matches!(
        &constraint.relation,
        SketchRelation::Radial { value: Dimension::Parameter(parameter), .. } if parameter == &hole
    )));
    let (parameters, _, _) = entries.parameters(
        &ir.design.scopes[0].definition,
        &super::parameters::Readings {
            decoded: super::parameters::Decoded::new(
                &read.parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(UnitSymbol::Mm),
            length_places: None,
            bound: typed.bound,
            conic_ratio: std::collections::HashSet::new(),
            turns: std::collections::HashSet::new(),
            measured: typed.measured,
            driven: typed.references,
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    let diameter = parameters
        .iter()
        .find(|parameter| parameter.id == hole)
        .unwrap();
    assert_eq!(diameter.definition, ParameterDefinition::Driven);
    assert_eq!(
        diameter.value,
        Some(ParameterValue::Number(FiniteReal::new(10.0).unwrap()))
    );
    let sketches = typed.sketches;
    ir.design.features = timeline.features;
    ir.design.parameters = parameters;
    ir.design.sketches = sketches.records;
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    ir.design.sketch_entities = sketches.entities;
    ir.design.sketch_constraints = sketches.constraints;
    assert_no_design_findings(&ir);
}

#[test]
fn a_sketch_with_an_unbound_dimension_or_an_entity_without_a_curve_is_stated_with_a_loss() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, SketchRelation};

    const WIDTH: &str = "sldprt:model:sketch-constraint#test:1";
    const TEXT: &str = "sldprt:model:sketch-entity#test:text";
    let bind_width = |parameter: &str| {
        let parameter = parameter.to_owned();
        move |read: &mut crate::design_read::DesignRead| {
            use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
            let constraint = read
                .sketch_constraints
                .iter_mut()
                .find(|constraint| constraint.id.as_str() == WIDTH)
                .unwrap();
            let Kind::HorizontalDistance { first, second, .. } =
                constraint.definition.kind().clone()
            else {
                panic!("horizontal distance")
            };
            constraint.definition = Kind::HorizontalDistance {
                first,
                second,
                parameter: cadmpeg_ir::design::ids::ParameterId::mint(parameter).unwrap(),
            }
            .try_into()
            .unwrap();
        }
    };
    let typed = assert_sketch_stated(
        bind_width("sldprt:model:parameter#unlisted"),
        SldprtLossCode::DesignSketchDimensionUnbound,
        WIDTH,
    );
    let width = typed
        .sketches
        .constraints
        .iter()
        .find(|constraint| constraint.id.as_str() == WIDTH)
        .unwrap();
    let SketchRelation::Distance {
        value: Dimension::Literal(length),
        ..
    } = &width.relation
    else {
        panic!("a distance of the stored value: {:#?}", width.relation);
    };
    assert_eq!(length.get(), 50.0);

    let typed = assert_sketch_stated(
        bind_width("sldprt:model:parameter#absent"),
        SldprtLossCode::DesignSketchDimensionUnbound,
        WIDTH,
    );
    let width = typed
        .sketches
        .constraints
        .iter()
        .find(|constraint| constraint.id.as_str() == WIDTH)
        .unwrap();
    assert!(
        matches!(&width.relation, SketchRelation::Native { values, .. } if values.is_empty()),
        "{:#?}",
        width.relation
    );

    let typed = assert_sketch_stated(
        |read| {
            use crate::design_read::sketches::{SketchEntity, SketchGeometry};
            read.sketch_entities.push(SketchEntity::new(
                cadmpeg_ir::design::ids::SketchEntityId::mint(TEXT).unwrap(),
                read.sketches[0].id.clone(),
                SketchGeometry::native(cadmpeg_core::nonblank_literal!("sldprt:sketch-text")),
            ));
        },
        SldprtLossCode::DesignSketchEntityNative,
        TEXT,
    );
    assert!(typed.sketch_notes.notes().iter().any(|note| {
        note.code == SldprtLossCode::DesignSketchEntityNative.kind()
            && note.message.contains("sldprt:sketch-text")
            && note
                .message
                .contains("stored geometry has no resolved planar curve")
    }));
    let text = typed
        .sketches
        .entities
        .iter()
        .find(|entity| entity.id.as_str() == TEXT)
        .unwrap();
    let EntityDefinition::Defined { form, solved: None } = &text.definition else {
        panic!("a native entity: {:#?}", text.definition);
    };
    assert!(
        matches!(form.as_ref(), EntityForm::Native(kind) if kind.as_str() == "sldprt:sketch-text")
    );
}

fn assert_sketch_stated(
    change: impl FnOnce(&mut crate::design_read::DesignRead),
    code: SldprtLossCode,
    named: &str,
) -> super::typed::Typed<'static> {
    use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    const MINTED: &str = "sldprt:model:parameter#reference";
    let (mut ir, native, mut read) = sketch_and_extrude();
    let hole_constraint = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id.as_str().ends_with(":4"))
        .unwrap();
    hole_constraint.driving = Some(false);
    let Kind::Diameter { entity, parameter } = hole_constraint.definition.kind().clone() else {
        panic!("diameter")
    };
    let mut reference = hole_constraint.clone();
    reference.id = cadmpeg_ir::design::ids::SketchConstraintId::mint(format!(
        "{}:reference",
        reference.id.as_str()
    ))
    .unwrap();
    reference.definition = Kind::Diameter {
        entity,
        parameter: cadmpeg_ir::design::ids::ParameterId::mint(MINTED).unwrap(),
    }
    .try_into()
    .unwrap();
    read.sketch_constraints.push(reference);
    let hole = read
        .parameters
        .iter()
        .find(|candidate| candidate.id == parameter)
        .unwrap()
        .clone();
    let mut minted = hole.clone();
    minted.id = cadmpeg_ir::design::ids::ParameterId::mint(MINTED).unwrap();
    minted.name = "D9".into();
    read.parameters.push(minted);
    let mut unlisted = hole;
    unlisted.id = mint::<cadmpeg_ir::design::ids::ParameterId>("sldprt:model:parameter#unlisted");
    unlisted.name = "D8".into();
    unlisted.value = Some(crate::design_read::parameters::ParameterValue::Length(
        cadmpeg_ir::scalar::Length::new(50.0).unwrap(),
    ));
    read.parameters.push(unlisted);
    change(&mut read);
    let (timeline, entries, typed) = typed_timeline_with_read(
        &ir,
        &native,
        None,
        objects(&native.feature_histories, &native.feature_input_lanes),
        &read,
    );
    let sketch = timeline_feature(&timeline, "Sketch1");
    let [record] = typed.sketches.records.as_slice() else {
        panic!("one sketch: {:#?}", typed.sketches.records);
    };
    assert_eq!(
        sketch.definition.operation,
        FeatureOperation::Sketch(record.id.clone())
    );
    let height = entries.owned(&sketch.id, "D2").unwrap();
    assert_eq!(typed.bound[height], ValueKind::Quantity(Quantity::LENGTH));
    let hole = entries.owned(&sketch.id, "D3").unwrap();
    assert!(typed.references.contains(hole));
    assert!(typed
        .sketches
        .driven
        .iter()
        .any(|parameter| parameter.id.as_str() == MINTED
            && parameter.definition == ParameterDefinition::Driven));
    let depth = entries
        .owned(&timeline_feature(&timeline, "Boss").id, "D1")
        .unwrap();
    assert_eq!(typed.bound[depth], ValueKind::Quantity(Quantity::LENGTH));
    assert!(
        typed
            .sketch_notes
            .notes()
            .iter()
            .any(|note| note.code == code.kind() && note.message.contains(named)),
        "{:#?}",
        typed.sketch_notes.notes()
    );
    let (mut parameters, _, _) = entries.parameters(
        &ir.design.scopes[0].definition,
        &super::parameters::Readings {
            decoded: super::parameters::Decoded::new(
                &read.parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(UnitSymbol::Mm),
            length_places: None,
            bound: typed.bound.clone(),
            conic_ratio: std::collections::HashSet::new(),
            turns: std::collections::HashSet::new(),
            measured: typed.measured.clone(),
            driven: typed.references.clone(),
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    parameters.extend(typed.sketches.driven.iter().cloned());
    ir.design.features = timeline.features.clone();
    ir.design.parameters = parameters;
    ir.design.sketches = typed.sketches.records.clone();
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    ir.design.sketch_entities = typed.sketches.entities.clone();
    ir.design.sketch_constraints = typed.sketches.constraints.clone();
    assert_no_design_findings(&ir);
    typed
}

#[test]
fn a_sketch_left_unresolved_is_reported_and_its_extrude_states_an_unread_profile() {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&with_history(
                sldprt_with_body(&triangle_body()),
                br#"<Keywords Name="Bracket">
                    <Extrusion Name="Boss" Type="BossExtrude" id="7">
                        <Dimension Name="D1">12.5mm</Dimension>
                        <Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>
                    </Extrusion>
                </Keywords>"#,
                &[],
            ))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let notes = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::DesignFeatureUnresolved.kind())
        .collect::<Vec<_>>();
    let [note] = notes.as_slice() else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert!(
        note.message.starts_with("1 sketch features"),
        "{}",
        note.message
    );
    let sketch = design::feature(result.ir(), "Sketch1");
    assert!(matches!(
        sketch.definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(note.message.contains(sketch.id.as_str()));
    let boss = design::feature(result.ir(), "Boss");
    assert!(matches!(&boss.definition.operation,
        FeatureOperation::Extrude(extrude)
            if extrude.profile.picks == cadmpeg_ir::design::selection::Picks::Unread));
    assert_eq!(boss.unstated, Some(cadmpeg_ir::topology::Unstated::Members));
}

fn member_position(timeline: &super::tree::Timeline, name: &str) -> usize {
    timeline
        .features
        .iter()
        .position(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

fn picks(
    timeline: &super::tree::Timeline,
    feature: &str,
    picked: &str,
) -> [(
    cadmpeg_ir::design::ids::FeatureId,
    cadmpeg_ir::design::ids::FeatureId,
); 1] {
    let id = |name| {
        timeline.features[member_position(timeline, name)]
            .id
            .clone()
    };
    [(id(picked), id(feature))]
}

#[test]
fn picked_sketch_precedes_its_consumer_when_marks_reverse_them() {
    let ir = part_with_history(BRACKET, BRACKET_CLASSES);
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let dependency = picks(&timeline, "Boss", "Sketch1");
    let id = |name| {
        timeline.features[member_position(&timeline, name)]
            .id
            .clone()
    };
    let marked = [id("Boss"), id("Sketch1"), id("Fillet1"), id("Odd")];
    super::order::regeneration_order(&mut timeline, &dependency, [&marked[..]]);
    assert!(member_position(&timeline, "Sketch1") < member_position(&timeline, "Boss"));
    assert!(member_position(&timeline, "Fillet1") < member_position(&timeline, "Odd"));
    assert_eq!(timeline.features.len(), 5);
}

#[test]
fn a_sketch_that_refers_to_the_feature_made_from_it_stays_before_that_feature() {
    let ir = part_with_history(BRACKET, BRACKET_CLASSES);
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let [profile] = picks(&timeline, "Boss", "Sketch1");
    let [reference] = picks(&timeline, "Sketch1", "Boss");
    let boss = [profile.1.clone(), profile.0.clone()];
    super::order::regeneration_order(&mut timeline, &[profile, reference], [&boss[..]]);
    assert!(member_position(&timeline, "Sketch1") < member_position(&timeline, "Boss"));
}

#[test]
fn compatible_configuration_marks_fill_gaps_in_the_active_order() {
    let ir = part_with_history(BRACKET, BRACKET_CLASSES);
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    assert!(member_position(&timeline, "Fillet1") < member_position(&timeline, "Odd"));
    let id = |name| {
        timeline.features[member_position(&timeline, name)]
            .id
            .clone()
    };
    let active = [id("Boss"), id("Fillet1")];
    let alternate = [id("Boss"), id("Odd"), id("Fillet1")];
    let reversed = [id("Fillet1"), id("Odd")];
    super::order::regeneration_order(
        &mut timeline,
        &[],
        [&active[..], &alternate[..], &reversed[..]],
    );
    assert!(member_position(&timeline, "Boss") < member_position(&timeline, "Odd"));
    assert!(member_position(&timeline, "Odd") < member_position(&timeline, "Fillet1"));
}

#[test]
fn a_folder_keeps_its_run_or_is_dropped_with_a_note() {
    let ir = part_with_history(BRACKET, BRACKET_CLASSES);
    let native = crate::test_support::native::sldprt_native(&ir);
    let names = |timeline: &super::tree::Timeline| {
        timeline
            .features
            .iter()
            .map(|feature| feature.name.clone().unwrap())
            .collect::<Vec<_>>()
    };

    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let sketch = picks(&timeline, "Sketch1", "Boss");
    let note = super::order::regeneration_order(&mut timeline, &sketch, std::iter::empty());
    assert!(note.is_none(), "{note:?}");
    assert_eq!(
        names(&timeline),
        ["Origin", "Boss", "Sketch1", "Fillet1", "Odd"]
    );
    assert_eq!(
        timeline.folders,
        [Folder {
            name: Some("Group".to_owned()),
            ..Folder::new(1, 2)
        }]
    );
    let mut timeline = super::tree::timeline(&native.feature_histories).unwrap();
    let sketch = picks(&timeline, "Sketch1", "Odd");
    let note =
        super::order::regeneration_order(&mut timeline, &sketch, std::iter::empty()).unwrap();
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::DesignFolderDropped.kind()
    );
    assert!(note.message.contains("Group"), "{}", note.message);
    assert_eq!(
        names(&timeline),
        ["Origin", "Boss", "Fillet1", "Odd", "Sketch1"]
    );
    assert!(timeline.folders.is_empty());
}

const NESTED_FOLDERS: &[u8] = br#"<Keywords Name="Bracket">
            <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
            <Feature Name="Group" Type="FtrFolder" id="110">
                <Extrusion Name="Boss" Type="BossExtrude" id="7">
                    <Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>
                </Extrusion>
                <Feature Name="Inner" Type="FtrFolder" id="120">
                    <Fillet Name="Fillet1" id="9"/>
                </Feature>
            </Feature>
        </Keywords>"#;

/// The history of an inserted part brings an Origin feature of its own, whose number another
/// node of the part has.
#[test]
fn a_further_origin_lies_on_the_first_one() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let keywords = br#"<Keywords Name="Part">
        <Sketch Name="Origin" Type="Origin" id="5"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
        <Sketch Name="Inner Origin" Type="Origin" id="4"/>
    </Keywords>"#;
    let origin = "moOriginProfileFeature_c";
    let ir = part_with_history(
        keywords,
        &[(origin, "Origin", 5), (origin, "Inner Origin", 4)],
    );
    let target = |name: &str| {
        let FeatureOperation::Datum(datum) = &design::feature(&ir, name).definition.operation
        else {
            panic!("{name} is no datum");
        };
        let DatumElement::Points(points) = &datum.element else {
            panic!("{name} is no point");
        };
        let Some(InputReference::Picks(selection)) = &points[0].inputs[0].reference else {
            panic!("{name} picks nothing");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("{name} names nothing");
        };
        picks.as_slice()[0].target.clone()
    };
    assert!(matches!(target("Origin"), PickTarget::Principal { .. }));
    let first = design::feature(&ir, "Origin").id.clone();
    assert_eq!(
        target("Inner Origin"),
        PickTarget::Datum {
            feature: first,
            part: None
        }
    );
}

#[test]
fn folder_without_a_member_run_is_reported_and_end_marker_is_not_a_folder() {
    let keywords = br#"<Keywords Name="Part">
        <Feature Name="Group" Type="Folder" id="110"/>
        <Feature Name="Group___EndTag___" Type="Folder" id="111"/>
        <Feature Name="Boss" Type="BossExtrude" id="7"/>
    </Keywords>"#;
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        keywords,
        &[
            ("moFtrFolder_c", "Group", 110),
            ("moFtrFolder_c", "Group___EndTag___", 111),
        ],
    );
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let note = noted(
        &decoded.report().losses,
        SldprtLossCode::DesignFolderDropped,
    )
    .unwrap();
    assert!(
        note.message.contains("1 feature folders"),
        "{}",
        note.message
    );
    assert!(note.message.contains("Group ("), "{}", note.message);
    assert!(!note.message.contains("___EndTag___"), "{}", note.message);
    assert!(decoded
        .ir()
        .design
        .containers
        .iter()
        .all(|container| match container {
            Container::Ordered { folders, .. } => folders.is_empty(),
            _ => true,
        }));
}

#[test]
fn a_folder_states_its_nested_folder_and_absorbed_sketch_as_children() {
    let ir = part_with_history(
        NESTED_FOLDERS,
        &[
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moFtrFolder_c", "Group", 110),
            ("moFtrFolder_c", "Inner", 120),
        ],
    );
    let [Container::Ordered { folders, .. }] = ir.design.containers.as_slice() else {
        panic!("one timeline: {:#?}", ir.design.containers);
    };
    assert_eq!(
        folders,
        &[
            Folder {
                name: Some("Inner".into()),
                ..Folder::new(3, 3)
            },
            Folder {
                name: Some("Group".into()),
                ..Folder::new(1, 3)
            }
        ]
    );
}

#[test]
fn a_configuration_whose_bodies_are_current_bodies_charges_a_loss() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    use crate::loss::SldprtLossCode;

    let mut source = with_history(
        crate::test_support::container::sldprt_with_colliding_sites(),
        TWO_CONFIGURATIONS,
        &[],
    );
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    let ir = decode(&source);
    let every_body = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut stored = crate::configuration::read(&native.feature_histories).unwrap();
    stored
        .iter_mut()
        .find(|configuration| configuration.name.as_deref() == Some("First"))
        .unwrap()
        .bodies = Some(every_body.clone().try_into().unwrap());
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let [Container::Ordered { id: timeline, .. }] = ir.design.containers.as_slice() else {
        panic!("one timeline: {:#?}", ir.design.containers);
    };
    let features = std::collections::HashMap::new();
    let names = super::names::Names::new(no_ids(), &[], &features);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let mut losses = Vec::new();
    let states = super::states::configuration_states(
        &ctx,
        &ir,
        &super::states::Scope {
            resolver: &ir,
            definition: &scope.definition,
            timeline,
            features: &ir.design.features,
            configurations: &ir.design.configurations,
            active: scope.active_configuration.as_ref(),
            stored: &stored,
            current: &every_body,
            given_up: &std::collections::BTreeSet::new(),
            held_wrapped: &[],
        },
        &names,
        &mut losses,
    )
    .unwrap();
    assert!(states.evaluations.is_empty(), "{:#?}", states.evaluations);
    assert_eq!(states.records, 0);
    assert!(states.retired.is_empty());
    let first = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "First")
        })
        .unwrap();
    let [note] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(note.code, SldprtLossCode::ConfigStateUnstated.kind());
    assert!(note.message.contains(&first.id.to_string()), "{note:#?}");
}

mod configuration_states;
mod configurations;
mod datum;
mod dimension_curves;
mod dressup;
mod extrude;
mod face_makers;
mod hole;
mod hole_sketches;
mod hole_start;
mod hole_witness;
mod native_values;
mod operations;
pub(super) mod outside_history;
mod parameters;
mod pattern;
mod planar_boundary;
pub(crate) mod restated;
mod revolve;
mod rollback;
mod scene_lights;
mod sheet_allowance;
mod short_guide;
mod sketch_groups;
mod sketch_kinds;
mod sketch_text;
pub(crate) mod state_zero;

#[test]
fn the_stream_of_the_active_configuration_states_the_boolean_operation() {
    use crate::records::{FeatureHistory, FeatureInputLane, FeatureInputName, ObjectId};
    use cadmpeg_ir::design::options::BooleanOp;

    // The boss and the revolution state a code that joins in the second
    // configuration, and another code in the first one.
    let lane = |slot: u32, codes: [u32; 3]| {
        let mut payload = vec![0; 96];
        let names = [("Ice1", 7_u32), ("Revolve1", 8), ("Sweep1", 9)]
            .into_iter()
            .zip(codes)
            .enumerate()
            .map(|(ordinal, ((value, object), code))| {
                let name = 20 + 32 * ordinal;
                payload[name - 14..name - 10].copy_from_slice(&code.to_le_bytes());
                payload[name - 2..name].copy_from_slice(&0x8001_u16.to_le_bytes());
                FeatureInputName {
                    id: format!("name-{slot}-{object}"),
                    parent: format!("lane-{slot}"),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    offset: u64::try_from(name).unwrap(),
                    value: value.into(),
                    object_id: ObjectId::from_value(object),
                }
            })
            .collect();
        FeatureInputLane {
            id: format!("lane-{slot}"),
            configuration: Some(slot.to_string()),
            native_payload: payload.into(),
            classes: Vec::new(),
            names,
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    };
    let record = |id: &str, name: &str, kind: &str, class: &str, source: u32| {
        let mut record = crate::test_support::records::history_feature(id, name, kind, Some(class));
        record.source_id = crate::records::FeatureSource::from_value(source);
        record
    };
    let histories = [FeatureHistory {
        features: vec![
            record("cut", "Ice1", "Extrusion", "moICE_c", 7),
            record("revolve", "Revolve1", "Revolution", "moRevolution_c", 8),
            record("sweep", "Sweep1", "Sweep", "moSweep_c", 9),
        ],
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
    }];
    let lanes = [lane(0, [0, 9, 0]), lane(1, [11, 6, 15])];

    let ctx = service_decode_context();
    let objects = super::read::objects::Objects::read(
        &ctx,
        &[],
        &histories,
        &lanes,
        (Some(8), None, None),
        witnessed(),
        &mut crate::resolved_features::stream_votes::StreamVotes::new(Some(1)),
    )
    .unwrap();

    assert_eq!(objects.operations.get("revolve"), Some(&BooleanOp::Join));
    assert!(objects.form_11_cuts.contains("cut"));
    assert!(objects.joined_sweeps.contains("sweep"));
}

#[test]
fn the_stream_of_the_active_configuration_states_the_hole_sketch_and_bodies() {
    use crate::records::{FeatureHistory, FeatureInputLane, FeatureInputName, ObjectId};

    // The two streams state another position sketch and another body of one
    // hole. The second stream is that of the active configuration.
    let lane = |slot: u32, position: u32| {
        let mut payload = vec![0; 200];
        // The trailer of the name "Hole", and the reference to the position
        // sketch in the body behind it.
        payload[14..22].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x40]);
        payload[22..26].copy_from_slice(&7_u32.to_le_bytes());
        payload[62..64].copy_from_slice(&[0x00, 0xc0]);
        payload[64..68].copy_from_slice(&position.to_le_bytes());
        FeatureInputLane {
            id: format!("lane-{slot}"),
            configuration: Some(slot.to_string()),
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![FeatureInputName {
                id: format!("name-{slot}"),
                parent: format!("lane-{slot}"),
                ordinal: 0,
                offset: 0,
                value: "Hole".into(),
                object_id: ObjectId::from_value(7),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    };
    let record = |id: &str, name: &str, kind: &str, class: &str, source: u32| {
        let mut record = crate::test_support::records::history_feature(id, name, kind, Some(class));
        record.source_id = crate::records::FeatureSource::from_value(source);
        record
    };
    let histories = [FeatureHistory {
        features: vec![
            record("hole", "Hole", "HoleWzd", "moHoleFeature_c", 7),
            record("sketch-12", "First", "Sketch", "moProfileFeature_c", 12),
            record("sketch-13", "Second", "Sketch", "moProfileFeature_c", 13),
        ],
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
    }];
    let lanes = [lane(0, 12), lane(1, 13)];
    let patterns = WalkedPatterns::default();
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    for (lane, body) in [("lane-0", 3), ("lane-1", 4)] {
        let walk = crate::carchive::Walk {
            hole_scopes: vec![(7, vec![body])],
            ..Default::default()
        };
        exact.walks.insert(lane.to_owned(), walk);
    }

    let ctx = service_decode_context();
    let objects = super::read::objects::Objects::read(
        &ctx,
        &[],
        &histories,
        &lanes,
        (None, None, None),
        super::Witnessed {
            patterns: &patterns,
            exact_profiles: &exact,
        },
        &mut crate::resolved_features::stream_votes::StreamVotes::new(Some(1)),
    )
    .unwrap();

    assert_eq!(
        objects.hole_positions.get("hole").map(|sketch| &*sketch.id),
        Some("sketch-13")
    );
    assert_eq!(objects.hole_bodies.get("hole"), Some(&vec![4]));
}

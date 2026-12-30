// SPDX-License-Identifier: Apache-2.0
//! Sketch-history binding and sketch-geometry projection decode tests.

use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_features_payload;
use crate::test_support::history::sldprt_with_nested_circular_sketch;
use crate::test_support::history::sldprt_with_nested_elliptical_sketch;
use crate::test_support::history::sldprt_with_nested_nurbs_sketches;
use crate::test_support::history::sldprt_with_nested_sketch_profile;
use crate::test_support::history::sldprt_with_nested_sketch_profiles;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::nurbs_sketch_body;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

const EPS_COORD: f64 = 1.0e-12;

#[track_caller]
fn assert_sweep_profile_is_the_sketch(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    sketch: &cadmpeg_ir::design::ids::SketchId,
) {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .expect("sweep history feature");
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("sweep")
    };
    let SweepSection::Profile(profile) = &sweep.section else {
        panic!("sketch profile")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("named profile")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id == sketch))
    );
}

#[test]
fn decode_projects_nested_feature_input_profile_as_a_sketch() {
    use cadmpeg_ir::design::ops::sketch::{
        DefiningRole, EntityDefinition, PlanarCurve, SketchPlane,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    let source = sldprt_with_nested_sketch_profile(&triangle_body());
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch")
    };
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch")
    };
    let frame = plane.resolved.as_ref().expect("resolved sketch frame");
    assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, 0.0));
    assert_eq!(Vector3::from(frame.z_axis), Vector3::new(0.0, 0.0, 1.0));
    let lines = design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|entity| matches!(
        entity.native_options.get("sldprt:profile_edge"),
        Some(cadmpeg_ir::design::options::NativeOption::Text(cadmpeg_ir::design::dimension::Dimension::Literal(id)))
            if id.as_str().contains(":sldprt:brep:edge#")
    )));
    for line in lines {
        for role in [DefiningRole::Start, DefiningRole::End] {
            assert!(design.sketch_entities.iter().any(|entity| entity
                .roles
                .iter()
                .any(|value| value.of == line.id && value.role == role)));
        }
    }
    assert_eq!(
        design
            .sketch_entities
            .iter()
            .filter(|entity| matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Point(_))
            ) && entity.roles.len() == 2)
            .count(),
        3
    );
    assert!(sketch
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .is_some_and(|native| native.starts_with("sldprt:feature-input:resolved-features#")));
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn decode_binds_uniquely_enclosed_profile_stream_to_sweep() {
    let mut source = sldprt_with_nested_sketch_profile(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sweep Name="Sketch1" Type="Sweep"/></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let [sketch] = decoded.ir().design.sketches.as_slice() else {
        panic!("one enclosed sweep profile stream")
    };
    assert_sweep_profile_is_the_sketch(decoded.ir(), "Sketch1", &sketch.id);
}

fn sweep_with_enclosed_general_curve_profiles(count: usize, alternate: bool) -> Vec<u8> {
    let mut source = sldprt_with_body(&triangle_body());
    let mut payload = crate::test_support::history::resolved_feature_classes_with_ids(&[(
        "moSweep_c",
        "Sweep",
        137,
    )]);
    let class = b"moGeneralCurveRef_w";
    payload.extend_from_slice(&[0xff, 0xff, 1, 0]);
    payload.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(class);
    for _ in 0..count {
        payload.extend(parasolid_with_body(
            "feature input sketch",
            "SCH_SW_33103_11000",
            &triangle_body(),
        ));
    }
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    if alternate {
        source.extend(make_block(
            0x45,
            "Contents/Config-1-ResolvedFeatures",
            &crate::test_support::history::resolved_feature_classes_with_ids(&[(
                "moSweep_c",
                "Sweep",
                137,
            )]),
        ));
    }
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        if alternate {
            br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Alternate" SourceIndex="1"/><Sweep Name="Sweep" Type="Sweep" id="137"/></Keywords>"#
        } else {
            br#"<Keywords><Sweep Name="Sweep" Type="Sweep" id="137"/></Keywords>"#
        },
    ));
    if alternate {
        source.extend(make_block(
            0x43,
            "Contents/SolidWorks",
            br#"<swSolidWorks><swModel swConfigurationName="Default"/></swSolidWorks>"#,
        ));
    }
    source
}

#[test]
fn decode_binds_owned_general_curve_wrapper_to_unique_enclosed_profile() {
    let source = sweep_with_enclosed_general_curve_profiles(1, false);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let [sketch] = decoded.ir().design.sketches.as_slice() else {
        panic!("one enclosed profile")
    };
    assert_sweep_profile_is_the_sketch(decoded.ir(), "Sweep", &sketch.id);
}

#[test]
fn decode_preserves_general_curve_wrapper_when_enclosed_profiles_are_ambiguous() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let source = sweep_with_enclosed_general_curve_profiles(2, false);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().design.sketches.len(), 2);
    let sweep = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep"))
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &sweep.definition.operation else {
        panic!("sweep")
    };
    let SweepSection::Profile(profile) = &sweep.section else {
        panic!("profile")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("native profile")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Native { .. })
        && matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(value) if value.as_str().starts_with("sldprt:feature-input:general-curve-ref:")))
    );
    assert!(matches!(sweep.path.picks, Picks::Unread));
}

#[test]
fn decode_keeps_enclosed_sweep_profile_configuration_local() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let source = sweep_with_enclosed_general_curve_profiles(1, true);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    let feature = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep"))
        .unwrap();
    let FeatureOperation::Sweep(base) = &feature.definition.operation else {
        panic!("sweep")
    };
    assert!(
        matches!(&base.section, SweepSection::Profile(profile)
        if matches!(&profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_))))),
        "base={base:#?}; scopes={:#?}; sketches={:#?}",
        design.scopes,
        design.sketches
    );
    let alternate = design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "Alternate")
        })
        .unwrap();
    let alternate_definition = alternate
        .overrides
        .features
        .get(&feature.id)
        .and_then(|state| state.definition.as_ref())
        .expect("alternate sweep definition");
    assert!(
        matches!(&alternate_definition.operation, FeatureOperation::Sweep(sweep) if matches!(&sweep.section, SweepSection::Profile(profile) if matches!(profile.picks, Picks::Unread))),
        "alternate: {alternate_definition:?}"
    );
    let native = sldprt_native(decoded.ir());
    let lanes = &native.feature_input_lanes;
    let lane = |index: &str| {
        lanes
            .iter()
            .find(|lane| lane.configuration.as_deref() == Some(index))
            .unwrap()
    };
    assert!(lane("0")
        .classes
        .iter()
        .any(|class| class.name == "moGeneralCurveRef_w"));
    assert!(!lane("1")
        .classes
        .iter()
        .any(|class| class.name == "moGeneralCurveRef_w"));
}

#[test]
fn decode_does_not_bind_ambiguous_enclosed_profile_streams_to_sweep() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::Picks;

    let mut source = sldprt_with_nested_sketch_profiles(&triangle_body(), 2);
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sweep Name="Sketch1" Type="Sweep"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .expect("sweep history feature");
    assert!(matches!(&feature.definition.operation,
        FeatureOperation::Sweep(sweep) if matches!(&sweep.section, SweepSection::Profile(profile) if matches!(profile.picks, Picks::Unread))));
}

#[test]
fn decode_binds_uniquely_enclosed_profile_stream_to_extrusion() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let mut source = sldprt_with_nested_sketch_profile(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Extrusion Name="Sketch1" Type="Boss-Extrude"><Dimension Name="D1">25</Dimension></Extrusion></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let [sketch] = decoded.ir().design.sketches.as_slice() else {
        panic!("one enclosed extrusion profile stream")
    };
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .expect("extrusion history feature");
    assert!(matches!(&feature.definition.operation,
        FeatureOperation::Extrude(extrude) if matches!(&extrude.profile.picks, Picks::Named(picks)
            if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id == &sketch.id)))));
}

#[test]
fn decode_binds_configuration_sketch_state_after_geometry_projection() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_nested_sketch_profile(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Sketch Name="Sketch1" Type="Sketch" id="0"/></Keywords>"#));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    let feature = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .expect("projected sketch feature");
    let configuration = design
        .configurations
        .iter()
        .find(|config| config.name.as_ref().is_some_and(|name| name == "Default"))
        .expect("active configuration");
    let definition = configuration
        .overrides
        .features
        .get(&feature.id)
        .and_then(|state| state.definition.as_ref())
        .unwrap_or(&feature.definition);
    assert!(
        matches!(&definition.operation, FeatureOperation::Sketch(id) if design.sketches.iter().any(|sketch| &sketch.id == id))
    );
}

#[test]
fn decode_does_not_bind_ambiguous_enclosed_profile_streams_to_extrusion() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::Picks;

    let mut source = sldprt_with_nested_sketch_profiles(&triangle_body(), 2);
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Extrusion Name="Sketch1" Type="Boss-Extrude"><Dimension Name="D1">25</Dimension></Extrusion></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .expect("extrusion history feature");
    assert!(matches!(&feature.definition.operation,
        FeatureOperation::Extrude(extrude) if matches!(extrude.profile.picks, Picks::Unread)));
}

#[test]
fn decode_binds_unique_sketch_history_to_profile_consumers() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let mut source = sldprt_with_nested_sketch_profile(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Sketch Name="Profile" Type="Sketch" id="21"/><Rib Name="Web" Type="Rib" id="22" Profile="21" Direction="0,1,0" BothSides="false" Operation="Join"><Dimension Name="Thickness">2mm</Dimension></Rib></Keywords>"#));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let design = &decoded.ir().design;
    let sketch_feature = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Profile"))
        .unwrap();
    let FeatureOperation::Sketch(id) = &sketch_feature.definition.operation else {
        panic!("bound profile")
    };
    let sketch = design
        .sketches
        .iter()
        .find(|sketch| &sketch.id == id)
        .unwrap();
    let rib = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Web"))
        .expect("rib");
    assert!(
        matches!(&rib.definition.operation, FeatureOperation::Rib(rib)
        if matches!(&rib.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick]
            if matches!(&pick.target, PickTarget::Sketch(id) if id == &sketch.id))))
    );
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let round_trip = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    assert!(round_trip
        .ir()
        .design
        .features
        .iter()
        .any(|feature| matches!(&feature.definition.operation, FeatureOperation::Sketch(_))));
}

#[test]
fn matching_numbered_sketch_alias_binds_the_base_geometry() {
    use std::collections::BTreeMap;

    use crate::design_read::nodes::{Node, Profile, Role};
    use crate::design_read::sketches::Sketch;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::{Point3, Vector3};

    let sketch_id = mint::<SketchId>("synthetic:test:id#sketch");
    let sketch = Sketch {
        id: sketch_id.clone(),
        name: Some("Profile".into()),
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::try_from(vec![vec![
            crate::design_read::sketches::SketchEntityUse {
                entity: mint::<cadmpeg_ir::design::ids::SketchEntityId>(
                    "synthetic:test:id#sketch:entity",
                ),
                reversed: false,
            },
        ]])
        .unwrap(),
        native_ref: None,
    };
    let node = |id: &str, name: &str, native_ref: &str, role| Node {
        id: FeatureId::mint(id).unwrap(),
        name: Some(name.into()),
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    };
    let mut features = vec![
        node(
            "synthetic:test:id#base",
            "Profile",
            "native-base",
            Role::Sketch(None),
        ),
        node(
            "synthetic:test:id#alias",
            "Profile<3>",
            "native-alias",
            Role::Sketch(None),
        ),
        node(
            "synthetic:test:id#different",
            "Profile<4>",
            "native-different",
            Role::Sketch(None),
        ),
        node(
            "synthetic:test:id#stated",
            "Renamed<5>",
            "native-stated",
            Role::Sketch(None),
        ),
        node(
            "synthetic:test:id#consumer",
            "Boss",
            "native-consumer",
            Role::Extrude(Profile::Record("native-alias".into())),
        ),
    ];
    let native = |id: &str, name: &str, depth: &str| crate::records::Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: name.into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([(cadmpeg_core::nonblank_literal!("Depth"), depth.into())]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: vec![crate::records::FeatureContent::Dimension("Depth".into())],
    };
    let history = crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("native-base", "Profile", "2mm"),
            native("native-alias", "Profile<3>", "2mm"),
            native("native-different", "Profile<4>", "3mm"),
            native("native-stated", "Renamed<5>", "3mm"),
        ],
    };

    crate::history::bind::bind_unique_sketch_feature(
        &mut features,
        &[sketch],
        &[history],
        |name| (name == "Renamed<5>").then_some("Profile"),
    );
    assert_eq!(features[0].sketch(), Some(&sketch_id));
    assert_eq!(features[1].repeats.as_ref(), Some(&features[0].id));
    assert_eq!(features[1].references, [features[0].id.clone()]);
    assert!(features[2].repeats.is_none());
    // The object of the reuse names its base, whatever its name and its dimensions are.
    assert_eq!(features[3].repeats.as_ref(), Some(&features[0].id));
    assert_eq!(
        features[4].role,
        Role::Extrude(Profile::Record("native-alias".into()))
    );
}

#[test]
fn decode_binds_multiple_sketch_history_nodes_by_exact_name() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let mut source = crate::test_support::history::sldprt_with_named_nested_sketches(
        &triangle_body(),
        &[
            "feature input spline sketch",
            "feature input rational spline sketch",
        ],
    );
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Sketch Name="feature input spline sketch" Type="Sketch" id="21"/><Sketch Name="feature input rational spline sketch" Type="Sketch" id="22"/><Sweep Name="Pipe" Type="Sweep" id="23" Profile="21" Path="22" Operation="NewBody"/></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    let bound = design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => Some(sketch),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bound.len(), 2);
    let sweep = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Pipe"))
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &sweep.definition.operation else {
        panic!("sweep")
    };
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("profile")
    };
    let Picks::Named(profile) = &section.picks else {
        panic!("named profile")
    };
    let Picks::Named(path) = &sweep.path.picks else {
        panic!("named path")
    };
    let [profile] = profile.as_slice() else {
        panic!("one profile")
    };
    let [path] = path.as_slice() else {
        panic!("one path")
    };
    let (PickTarget::Sketch(profile), PickTarget::Sketch(path)) = (&profile.target, &path.target)
    else {
        panic!("sketches")
    };
    assert_ne!(profile, path);
    assert!(bound.contains(&profile) && bound.contains(&path));
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn decode_does_not_bind_duplicate_sketch_names_by_order() {
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};

    let mut source = sldprt_with_body(&triangle_body());
    let mut payload = resolved_features_payload(&[1, 1]);
    for _ in 0..2 {
        payload.extend(parasolid_with_body(
            "Duplicate",
            "SCH_SW_33103_11000",
            &nurbs_sketch_body(false),
        ));
    }
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Duplicate" Type="Sketch" id="21"/><Sketch Name="Duplicate" Type="Sketch" id="22"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().design.sketches.len(), 2);
    let features = decoded
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            feature.name.as_deref() == Some("Duplicate") && feature.native_ref.is_some()
        })
        .collect::<Vec<_>>();
    assert_eq!(features.len(), 2);
    assert!(features.iter().all(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Sketch,
            ..
        }
    )));
}

#[test]
fn decode_distinguishes_full_circle_sketch_geometry() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_nested_circular_sketch(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(
            &entity.definition,
            EntityDefinition::Free(PlanarCurve::Circle { center, radius })
                if center.get() == cadmpeg_ir::math::Point2::new(0.0, 0.0) && radius.get() == 1000.0
        )));
}

#[test]
fn decode_projects_full_ellipse_sketch_geometry() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_nested_elliptical_sketch(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(
            &entity.definition,
            EntityDefinition::Free(PlanarCurve::Ellipse { center, major, radii, range: None })
                if center.get() == cadmpeg_ir::math::Point2::new(0.0, 0.0)
                    && major.get()[0].abs() < EPS_COORD
                    && (major.get()[1] - 1.0).abs() < EPS_COORD
                    && radii[0].get() == 2000.0 && radii[1].get() == 1000.0
        )));
}

#[test]
fn decode_projects_non_rational_and_rational_nurbs_sketch_geometry() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_nested_nurbs_sketches(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let splines = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Nurbs(curve)) => Some(curve),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(splines.len(), 2);
    assert!(splines.iter().all(|curve| {
        curve.degree() == 2
            && curve.knots().as_slice() == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
            && curve.control_points().len() == 3
            && !curve.periodic()
    }));
    assert!(splines.iter().any(|curve| curve.weights().is_none()));
    assert!(splines
        .iter()
        .any(|curve| curve.pole_rows().weights() == Some(vec![1.0, 0.5, 1.0])));
}

#[test]
fn a_numbered_sketch_alias_whose_own_sketch_closes_no_profile_repeats_its_base() {
    use std::collections::BTreeMap;

    use crate::design_read::nodes::{Node, Role};
    use crate::design_read::sketches::{Sketch, SketchEntityUse, SketchProfiles};
    use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
    use cadmpeg_ir::math::{Point3, Vector3};

    let sketch = |id: &str, name: &str, closed: bool| Sketch {
        id: SketchId::mint(id).unwrap(),
        name: Some(name.into()),
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: if closed {
            SketchProfiles::try_from(vec![vec![SketchEntityUse {
                entity: SketchEntityId::mint(format!("{id}:entity")).unwrap(),
                reversed: false,
            }]])
            .unwrap()
        } else {
            SketchProfiles::default()
        },
        native_ref: None,
    };
    let node = |id: &str, name: &str, native_ref: &str| Node {
        id: FeatureId::mint(id).unwrap(),
        name: Some(name.into()),
        suppressed: false,
        native_ref: native_ref.into(),
        role: Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    };
    let native = |id: &str, name: &str| crate::records::Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: name.into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let history = crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("native-base", "Profile"),
            native("native-empty", "Profile<3>"),
            native("native-drawn", "Profile<4>"),
        ],
    };
    let sketches = [
        sketch("synthetic:test:id#base-sketch", "Profile", true),
        sketch("synthetic:test:id#empty-sketch", "Profile<3>", false),
        sketch("synthetic:test:id#drawn-sketch", "Profile<4>", true),
    ];
    let mut features = vec![
        node("synthetic:test:id#base", "Profile", "native-base"),
        node("synthetic:test:id#empty", "Profile<3>", "native-empty"),
        node("synthetic:test:id#drawn", "Profile<4>", "native-drawn"),
    ];

    crate::history::bind::bind_unique_sketch_feature(&mut features, &sketches, &[history], |_| {
        None
    });

    assert_eq!(features[1].repeats.as_ref(), Some(&features[0].id));
    assert!(features[2].repeats.is_none());
    let note = crate::history::bind::reused_contours_note(&features, &[], |_| false, &sketches)
        .expect("the empty alias takes every contour of its base");
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::SketchReuseContoursAssumed.kind()
    );
    assert!(
        note.message.contains("synthetic:test:id#empty"),
        "{}",
        note.message
    );
    assert!(
        !note.message.contains("synthetic:test:id#drawn"),
        "{}",
        note.message
    );
    let mut alias = native("native-empty", "Profile<3>");
    alias.source_id = crate::records::FeatureSource::from_value(12);
    let mut parent = native("native-loft", "Loft");
    let children = cadmpeg_core::nonblank_literal!("DissectableChildren");
    parent.properties.insert(children, "11, 12".to_owned());
    let lofted = [crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![alias, parent],
    }];
    // The extrude reads the contours that the walk states. A sweep of the alias does not.
    let mut user = node("synthetic:test:id#user", "Boss", "native-user");
    user.role = Role::Extrude(crate::design_read::nodes::Profile::Record(
        "native-empty".into(),
    ));
    features.push(user.clone());
    let note = |features: &[Node]| {
        crate::history::bind::reused_contours_note(features, &lofted, |_| true, &sketches)
    };
    assert_eq!(note(&features), None);
    // A loft that lists the alias among its children takes every contour.
    let mut loft = node("synthetic:test:id#loft", "Loft", "native-loft");
    loft.role = Role::Other;
    features.push(loft);
    assert!(note(&features).is_some());
    features.pop();
    user.role = Role::Sweep {
        profile: crate::design_read::nodes::Profile::Record("native-empty".into()),
        path: true,
    };
    features.push(user);
    assert!(note(&features).is_some());
}

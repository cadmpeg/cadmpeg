//! The form, the tools and the faces of split lines.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{Split, SplitMethod, SplitMode, SplitTool};
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedEntity, WalkedSplitForm, WalkedSplitLine};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

/// The split that the split line of `form` with `tools` states, and whether its direction is noted
/// as assumed.
fn split(form: WalkedSplitForm, tools: Vec<Option<WalkedEntity>>) -> (Split, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Boss1" id="7"/><Feature Name="Split1" id="9"/></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moExtrusion_c", "Boss1", 7),
            ("moPLine_c", "Split1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let line = WalkedSplitLine {
        feature: 9,
        form,
        tools,
        faces: vec![Some(WalkedEntity::Face(vec![74, 7, 1, 0, 1]))],
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).split_lines = vec![line];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Split1");
    let Operation::Split(split) = &feature.definition.operation else {
        panic!("expected a split")
    };
    let code = SldprtLossCode::DesignSplitLineDirectionAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == code);
    ((**split).clone(), assumed)
}

#[test]
fn a_split_line_by_intersection_takes_its_plane_and_its_faces() {
    let plane = Some(WalkedEntity::Datum(5));
    let (split, assumed) = split(WalkedSplitForm::Intersection, vec![plane]);
    assert!(!assumed);
    let SplitMode::ByTools {
        targets: Some(targets),
        tools,
        method,
        ..
    } = &split.mode
    else {
        panic!("a split by tools")
    };
    assert!(matches!(targets.picks, Picks::Named(_)));
    assert!(matches!(tools, SplitTool::Plane(_)));
    assert_eq!(*method, Some(SplitMethod::Intersect));
}

#[test]
fn a_projected_split_line_keeps_the_byte_of_one_direction() {
    let option = cadmpeg_ir::codec_name!("sldprt:one_way_projection");
    for one_way in [None, Some(false), Some(true)] {
        let (split, assumed) = split(WalkedSplitForm::Projection { one_way }, Vec::new());
        assert_eq!(assumed, one_way.is_some());
        let stated = split.native_options.contains_key(&option);
        assert_eq!(stated, one_way == Some(true));
        // No sketch is known, so no projection is stated.
        assert!(matches!(
            split.mode,
            SplitMode::ByTools { method: None, .. }
        ));
    }
}

/// A 3D sketch has no plane, so the split names its whole result and no sketch normal.
#[test]
fn a_projected_split_line_takes_the_curves_of_a_spatial_sketch() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::{
        SpatialSketch, SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchGeometryDefinition,
    };
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::design::options::ProjectionDirection;
    use cadmpeg_ir::design::selection::PickTarget;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_test_support::ids::mint;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" Type="3DSketch" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" id="5"/><Feature Name="Split1" id="9" DissectableChildren="8"/></Keywords>"#,
        &[
            ("mo3DProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 5),
            ("moPLine_c", "Split1", 9),
        ],
    );
    let (ir, mut read) = super::super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let spatial = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#split");
    let mut nodes = read.nodes.iter_mut();
    let node = nodes.find(|node| node.name.as_deref() == Some("Sketch1"));
    node.unwrap().role = Role::SpatialSketch(Some(spatial.clone()));
    read.sketches.clear();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    let id = |key: &str| {
        let id = format!("sldprt:model:spatial-sketch-entity#split:{key}");
        mint::<SpatialSketchEntityId>(&id)
    };
    let at = |x| Point3::new(x, 0.0, 0.0);
    let line = |x| SpatialSketchGeometryDefinition::Line {
        start: at(x),
        end: at(x + 5.0),
    };
    let entity = |key, geometry, construction| {
        let geometry = SpatialSketchGeometry::try_from(geometry).unwrap();
        SpatialSketchEntity::new(id(key), spatial.clone(), geometry).with_construction(construction)
    };
    let point = SpatialSketchGeometryDefinition::Point { position: at(0.0) };
    read.spatial_sketch_entities.extend([
        entity("line", line(0.0), false),
        entity("helper", line(9.0), true),
        entity("point", point, false),
    ]);
    read.spatial_sketches.push(SpatialSketch {
        id: spatial.clone(),
        name: Some("Sketch1".into()),
        configuration: None,
        native_ref: None,
    });
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, _, _) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Split(split) = &timeline_feature(&timeline, "Split1").definition.operation
    else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, .. },
        method: Some(SplitMethod::Project(direction)),
        ..
    } = &split.mode
    else {
        panic!("a projection")
    };
    assert!(matches!(**direction, ProjectionDirection::Native(_)));
    let Picks::Named(picks) = &tools.picks else {
        panic!("a named tool")
    };
    let targets = picks.as_slice().iter().map(|pick| pick.target.clone());
    let line = PickTarget::SpatialSketchEntity(id("line"));
    assert_eq!(targets.collect::<Vec<_>>(), [line]);
}

#[test]
fn a_projected_split_line_keeps_the_length_that_its_sketch_does_not_state() {
    let option = cadmpeg_ir::codec_name!("sldprt:projection_length");
    for (shown, own) in [
        (r#"<Dimension Name="D1">70mm</Dimension>"#, true),
        ("", false),
    ] {
        let history = [
            r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"><Dimension Name="D1">4mm</Dimension><Dimension Name="D2">6mm</Dimension></Sketch><Feature Name="Split1" id="9" DissectableChildren="8">"#,
            shown,
            r#"<Dimension Name="D1">4mm</Dimension><Dimension Name="D2">6mm</Dimension>"#,
            "</Feature></Keywords>",
        ];
        let ir = part_with_history(
            history.concat().as_bytes(),
            &[
                ("moProfileFeature_c", "Sketch1", 8),
                ("moPLine_c", "Split1", 9),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let line = WalkedSplitLine {
            feature: 9,
            form: WalkedSplitForm::Projection {
                one_way: Some(false),
            },
            tools: Vec::new(),
            faces: Vec::new(),
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).split_lines = vec![line];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Split1");
        let Operation::Split(split) = &feature.definition.operation else {
            panic!("expected a split")
        };
        assert_eq!(split.native_options.contains_key(&option), own);
        let code = SldprtLossCode::DesignSplitLineLengthRetained.kind();
        assert_eq!(typed.operations.iter().any(|note| note.code == code), own);
        let mut notes = typed.operations.iter();
        assert!(!notes.any(|note| note.message.contains("a dimension that no operand holds")));
    }
}

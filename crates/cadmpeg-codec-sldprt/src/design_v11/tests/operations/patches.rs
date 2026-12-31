//! The boundary of fill surfaces.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds, PatchEdge};
use cadmpeg_ir::design::options::SectionCondition;
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedCurveContact, WalkedEntity};
use crate::carchive::references::ReferenceList;
use crate::resolved_features::profiles::ExactProfiles;

fn side(local: u32) -> Vec<u32> {
    vec![74, 7, 1, 0, local]
}

fn edge() -> WalkedEntity {
    WalkedEntity::Edge(vec![side(1), side(2)])
}

fn filled(contacts: &[(Option<WalkedEntity>, u32)], constraints: Option<WalkedEntity>) -> Patch {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Feature Name="Fill1" id="9"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moFillRefSurface_c", "Fill1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fill1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let contacts = contacts.iter().enumerate();
    let contacts = contacts.map(|(index, (curve, condition))| WalkedCurveContact {
        end: at + 1 + index,
        curve: curve.clone(),
        condition: Some(*condition),
    });
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).curve_contacts = contacts.collect();
    let lists = constraints.map(|curve| ReferenceList {
        at: at + 6,
        items: Some(vec![Some(curve)]),
    });
    walk_of(&mut exact, &lane.id).reference_lists = lists.into_iter().collect();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Fill1");
    let Operation::Patch(patch) = &feature.definition.operation else {
        panic!("expected a patch")
    };
    (**patch).clone()
}

fn outer(patch: &Patch) -> &[PatchEdge] {
    let PatchBounds::Loops { outer, .. } = &patch.bounds else {
        panic!("expected loops")
    };
    outer
}

#[test]
fn a_fill_surface_meets_each_curve_with_the_condition_of_its_contact() {
    let contacts = [0x10, 0x11, 0x12, 0x17].map(|word| (Some(edge()), word));
    let patch = filled(&contacts, None);
    assert!(matches!(
        outer(&patch)
            .iter()
            .map(|edge| &edge.condition)
            .collect::<Vec<_>>()[..],
        [
            Some(SectionCondition::Free { .. }),
            Some(SectionCondition::Tangent { .. }),
            Some(SectionCondition::Curvature { .. }),
            None
        ]
    ));
    assert!(outer(&patch)
        .iter()
        .all(|edge| matches!(edge.curve.picks, Picks::Named(_))));
    assert_eq!(patch.passing, None);
}

#[test]
fn a_fill_surface_keeps_the_curves_beside_one_that_is_unread() {
    let patch = filled(&[(None, 0), (Some(edge()), 0x10)], Some(edge()));
    let [unread, named] = outer(&patch) else {
        panic!("two segments")
    };
    assert_eq!(unread.curve.picks, Picks::Unread);
    assert!(matches!(named.curve.picks, Picks::Named(_)));
    let passing = patch.passing.expect("the constraint curves");
    assert!(matches!(passing.picks, Picks::Named(_)));
}

#[test]
fn a_fill_surface_meets_the_curves_of_a_spatial_sketch() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::SpatialSketch;
    use cadmpeg_ir::design::ids::SpatialSketchId;
    use cadmpeg_ir::design::selection::PickTarget;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" Type="3DSketch" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" id="5"/><Feature Name="Fill1" id="9"/></Keywords>"#,
        &[
            ("mo3DProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 5),
            ("moFillRefSurface_c", "Fill1", 9),
        ],
    );
    let (ir, mut read) = super::super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let sketch = SpatialSketchId::mint("sldprt:model:spatial-sketch#path").unwrap();
    let mut nodes = read.nodes.iter_mut();
    let node = nodes.find(|node| node.name.as_deref() == Some("Sketch1"));
    let node = node.unwrap();
    let owner = node.id.clone();
    node.role = Role::SpatialSketch(Some(sketch.clone()));
    read.sketches.clear();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    read.spatial_sketches.push(SpatialSketch {
        id: sketch,
        name: Some("Sketch1".into()),
        configuration: None,
        native_ref: None,
    });
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fill1");
    let contact = WalkedCurveContact {
        end: usize::try_from(name.unwrap().offset).unwrap() + 1,
        curve: Some(WalkedEntity::Curve(8)),
        condition: Some(0x10),
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).curve_contacts = vec![contact];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Patch(patch) = &timeline_feature(&timeline, "Fill1").definition.operation else {
        panic!("expected a patch")
    };
    let [PatchEdge { curve, .. }] = outer(patch) else {
        panic!("expected one curve")
    };
    let Picks::Named(picks) = &curve.picks else {
        panic!("the sketch is read")
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick")
    };
    assert!(matches!(&pick.target, PickTarget::FeatureResult(feature) if *feature == owner));
}

#[test]
fn a_fill_surface_that_names_a_repeated_sketch_meets_the_first_one() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::SpatialSketch;
    use cadmpeg_ir::design::ids::SpatialSketchId;
    use cadmpeg_ir::design::selection::PickTarget;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" Type="3DSketch" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" id="5"/><Feature Name="Fill1" id="9"/><Sketch Name="Sketch1&lt;2&gt;" id="10"/></Keywords>"#,
        &[
            ("mo3DProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 5),
            ("moFillRefSurface_c", "Fill1", 9),
            ("mo3DProfileFeature_c", "Sketch1<2>", 10),
        ],
    );
    let (ir, mut read) = super::super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let sketch = SpatialSketchId::mint("sldprt:model:spatial-sketch#path").unwrap();
    let mut nodes = read.nodes.iter_mut();
    let node = nodes.find(|node| node.name.as_deref() == Some("Sketch1"));
    let node = node.unwrap();
    let owner = node.id.clone();
    node.role = Role::SpatialSketch(Some(sketch.clone()));
    read.sketches.clear();
    read.sketch_entities.clear();
    read.sketch_constraints.clear();
    read.spatial_sketches.push(SpatialSketch {
        id: sketch,
        name: Some("Sketch1".into()),
        configuration: None,
        native_ref: None,
    });
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fill1");
    let contact = WalkedCurveContact {
        end: usize::try_from(name.unwrap().offset).unwrap() + 1,
        curve: Some(WalkedEntity::Curve(10)),
        condition: Some(0x10),
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).curve_contacts = vec![contact];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Patch(patch) = &timeline_feature(&timeline, "Fill1").definition.operation else {
        panic!("expected a patch")
    };
    let [PatchEdge { curve, .. }] = outer(patch) else {
        panic!("expected one curve")
    };
    let Picks::Named(picks) = &curve.picks else {
        panic!("the sketch is read")
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick")
    };
    assert!(matches!(&pick.target, PickTarget::FeatureResult(feature) if *feature == owner));
}

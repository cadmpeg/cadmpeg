//! The sizes that the object of a fillet gives to its edges and its vertices.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::dressup::{
    FilletProfile, FilletSection, FilletSet, FilletSize, StationAt,
};

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{RadiusForm, WalkedEntity, WalkedList, WalkedRadius};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

fn side(local: u32) -> Vec<u32> {
    vec![74, 42, 7, 0, local]
}

/// The size of the one set of the fillet of `class` whose object gives `sizes`, and whether the
/// sides of its distances are noted as assumed.
fn size(
    class: &str,
    sizes: &[(RadiusForm, &str, Option<WalkedEntity>)],
) -> (Option<FilletSize>, bool) {
    let (section, assumed) = section(class, sizes, "");
    (section.size, assumed)
}

/// [`size`], with the profile, of a fillet that also has the dimensions `others`.
fn section(
    class: &str,
    sizes: &[(RadiusForm, &str, Option<WalkedEntity>)],
    others: &str,
) -> (FilletSection, bool) {
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    let lists = [vec![edge], vec![], vec![], vec![], vec![None]];
    let (set, assumed) = set(class, sizes, others, lists.to_vec());
    let FilletSet::Edges { section, .. } = set else {
        panic!("a set of edges")
    };
    (section, assumed)
}

/// The one set of [`section`] for an object that holds `lists`.
fn set(
    class: &str,
    sizes: &[(RadiusForm, &str, Option<WalkedEntity>)],
    others: &str,
    lists: Vec<Vec<Option<WalkedEntity>>>,
) -> (FilletSet, bool) {
    let keywords = format!(
        r#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Rib" id="43"/><Feature Name="Fillet1" id="44"><Dimension Name="D1">10mm</Dimension><Dimension Name="D2">15mm</Dimension>{others}</Feature></Keywords>"#
    );
    let ir = part_with_history(
        keywords.as_bytes(),
        &[
            ("moICE_c", "Boss", 42),
            ("moICE_c", "Rib", 43),
            (class, "Fillet1", 44),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fillet1");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
    let mut exact = ExactProfiles::default();
    let radii = sizes.iter().map(|(form, name, edge)| WalkedRadius {
        at,
        form: *form,
        name: (*name).to_owned(),
        edge: edge.clone(),
    });
    walk_of(&mut exact, &lane.id).edge_radii = radii.collect();
    let lists = lists.into_iter();
    let lists = lists.map(|members| WalkedList { at, members });
    walk_of(&mut exact, &lane.id).fillet_lists = lists.collect();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Fillet1");
    let Operation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected a fillet")
    };
    let [set] = &fillet.sets[..] else {
        panic!("one set")
    };
    let code = SldprtLossCode::DesignFilletDistanceSideAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == code);
    (set.clone(), assumed)
}

#[test]
fn a_fillet_of_two_distances_states_both_setbacks() {
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    // The object names the first distance, and the record holds the other dimension.
    let stated = ["D1", "D2"].map(|name| {
        let (size, assumed) = size("Fillet_c", &[(RadiusForm::Distance, name, edge.clone())]);
        assert!(assumed);
        let Some(FilletSize::Offsets { first, second }) = size else {
            panic!("two distances")
        };
        assert!(first.is_some() && second.is_some() && first != second);
        [first, second]
    });
    let [[first, second], swapped] = stated;
    assert_eq!(swapped, [second, first]);
}

#[test]
fn a_variable_fillet_states_a_radius_at_each_vertex() {
    let vertex = |local| Some(WalkedEntity::Vertex((local..local + 3).map(side).collect()));
    let named = [
        (RadiusForm::Vertex, "D1", vertex(1)),
        (RadiusForm::Vertex, "D2", vertex(2)),
    ];
    let (stated, assumed) = size("VarFillet_c", &named);
    let Some(FilletSize::Variable(stations)) = stated else {
        panic!("stations")
    };
    assert!(!assumed);
    let at_points = stations.points.iter();
    assert_eq!(
        at_points
            .filter(|station| matches!(station.at, StationAt::Point(_)))
            .count(),
        2
    );
    let partly = [
        (RadiusForm::Vertex, "D1", vertex(1)),
        (RadiusForm::Vertex, "D2", None),
    ];
    assert_eq!(size("VarFillet_c", &partly).0, None);
}

#[test]
fn a_fillet_with_two_sizes_keeps_its_conic_profile() {
    let vertex = |local| Some(WalkedEntity::Vertex((local..local + 3).map(side).collect()));
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    let stations = [
        (RadiusForm::Vertex, "D1", vertex(1)),
        (RadiusForm::Vertex, "D2", vertex(2)),
    ];
    let distances = [(RadiusForm::Distance, "D1", edge)];
    let ratio = r#"<Dimension Name="D3">&lt;MOD-RHO&gt;0.5</Dimension>"#;
    for sizes in [&stations[..], &distances] {
        let (section, _) = section("Fillet_c", sizes, ratio);
        assert!(matches!(
            section.size,
            Some(FilletSize::Variable(_) | FilletSize::Offsets { .. })
        ));
        assert!(matches!(section.profile, Some(FilletProfile::Conic(_))));
    }
}

/// A variable radius has two stations at least.
#[test]
fn a_fillet_with_a_radius_at_one_vertex_states_no_stations() {
    let vertex = Some(WalkedEntity::Vertex((1..4).map(side).collect()));
    let (size, _) = size("VarFillet_c", &[(RadiusForm::Vertex, "D1", vertex)]);
    assert!(!matches!(size, Some(FilletSize::Variable(_))));
}

/// The edge between the faces of two features exists from the later feature on, in any order of
/// the faces, and so do its ends.
#[test]
fn an_end_of_an_edge_is_a_vertex_of_the_later_feature() {
    use crate::carchive::reader::WalkedFaceHop;
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::names::TopoName;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let list = |fid, local| vec![74, fid, 7, 0, local];
    let hop = |class: &str, fid| WalkedFaceHop {
        class: class.to_owned(),
        fid,
        ts: 7,
        own: vec![1, 0, 0, 0],
        wraps: None,
    };
    let edge =
        |[first, second]: [u32; 2]| WalkedEntity::Edge(vec![list(first, 1), list(second, 2)]);
    let beside = |fids: [u32; 2]| {
        WalkedEntity::Beside(fids.map(|fid| hop("moExtensionSurfIdRep_c", fid)).to_vec())
    };
    let end = |edge| Some(WalkedEntity::End(Box::new(edge)));
    let corner = |fids: [u32; 2]| {
        Some(WalkedEntity::Corner(
            fids.map(|fid| hop("moTopEdgeIdRep_c", fid)).to_vec(),
        ))
    };
    let makers = |sizes: [Option<WalkedEntity>; 2]| {
        let [first, second] = sizes;
        let sizes = [
            (RadiusForm::Vertex, "D1", first),
            (RadiusForm::Vertex, "D2", second),
        ];
        let Some(FilletSize::Variable(stations)) = size("VarFillet_c", &sizes).0 else {
            panic!("stations")
        };
        let makers = stations.points.iter().map(|station| {
            let StationAt::Point(point) = &station.at else {
                panic!("a point")
            };
            let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
                panic!("picks")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("a named vertex")
            };
            match &picks.as_slice()[0].target {
                PickTarget::Entity(TopoName::Generated { feature, .. }) => feature.clone(),
                other => panic!("a vertex of a feature, not {other:?}"),
            }
        });
        makers.collect::<Vec<_>>()
    };
    let later = makers([end(edge([43, 43])), end(edge([43, 43]))]);
    assert_ne!(later, makers([end(edge([42, 42])), end(edge([42, 42]))]));
    for sizes in [
        [end(edge([42, 43])), end(edge([43, 42]))],
        [end(beside([42, 43])), end(beside([43, 42]))],
        [corner([42, 43]), corner([43, 42])],
    ] {
        assert_eq!(makers(sizes), later);
    }
}

#[test]
fn a_face_fillet_of_two_lengths_has_a_distance_on_each_side() {
    let face = |local| Some(WalkedEntity::Face(side(local)));
    let lists = vec![vec![face(1)], vec![face(2)], vec![]];
    let (set, assumed) = set("Fillet_c", &[], "", lists);
    assert!(assumed);
    let FilletSet::Faces { section, .. } = set else {
        panic!("a face fillet")
    };
    let Some(FilletSize::Offsets { first, second }) = section.size else {
        panic!("two distances")
    };
    assert!(first.is_some() && second.is_some() && first != second);
}

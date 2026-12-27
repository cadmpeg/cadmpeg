//! Ruled surfaces.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::surface::{
    DirectionRelation, ImplicitSection, ImplicitSweep, LineLength, LineMode, SurfaceRelation,
};
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::surface_words::{SurfaceWords, WalkedSurfaces};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

fn edge(local: u32) -> WalkedEntity {
    let face = |local| vec![74, 7, 1, 0, local];
    WalkedEntity::Edge(vec![face(0), face(local)])
}

/// The ruled surface of the kind `kind` whose object names `entities`, and what the decoder states
/// as unread, and whether it reports the reading of its closing words. `directed` says whether the
/// last entity is the one of a direction.
fn ruled(kind: u32, entities: Vec<WalkedEntity>, directed: bool) -> (ImplicitSweep, String, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="3"/><Feature Name="Sheet1" id="7"/><Feature Name="Ruled1" id="9"><Dimension Name="D1">50mm</Dimension><Dimension Name="D2">15deg</Dimension></Feature></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 3),
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moRuledSrfFromEdge_c", "Ruled1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Ruled1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    // The object ends the lane.
    let end = lane.native_payload.len();
    let mut exact = ExactProfiles::default();
    let entities = entities.into_iter().map(|entity| (at + 1, Some(entity)));
    walk_of(&mut exact, &lane.id).entities = entities.collect();
    let options = [0, 0, 1];
    let words = SurfaceWords::Ruled {
        kind,
        options,
        directed,
    };
    let surfaces = WalkedSurfaces {
        words: vec![(end, words)],
        ..WalkedSurfaces::default()
    };
    walk_of(&mut exact, &lane.id).surfaces = surfaces;
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Ruled1");
    let Operation::ImplicitSweep(sweep) = &feature.definition.operation else {
        panic!("expected a ruled surface")
    };
    let words = SldprtLossCode::DesignSurfaceWordsAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == words);
    let notes = typed.operations.iter();
    let unread = SldprtLossCode::DesignOperandUnread.kind();
    let unread = notes.filter(|note| note.code == unread);
    let unread = unread.map(|note| note.message.as_str()).collect();
    ((**sweep).clone(), unread, assumed)
}

#[test]
fn a_ruled_surface_leaves_its_edges_as_its_kind_states() {
    let plane = WalkedEntity::Datum(3);
    for (kind, along) in [(0, None), (1, None), (2, Some(&plane)), (3, Some(&plane))] {
        let entities = [edge(1), edge(2)].into_iter().chain(along.cloned());
        let (sweep, unread, assumed) = ruled(kind, entities.collect(), along.is_some());
        assert!(assumed);
        for operand in ["the section and the edges", "a dimension that"] {
            assert!(!unread.contains(operand), "kind {kind}: {unread}");
        }
        let ImplicitSection::Line { mode, lengths } = &sweep.section else {
            panic!("expected lines")
        };
        assert!(matches!(
            lengths,
            [Some(LineLength::Law(Law::Constant(_))), None]
        ));
        let (guide, fits, angle) = match mode {
            LineMode::Surface {
                guide, from, angle, ..
            } => {
                let tangent = *from == Some(SurfaceRelation::Tangent);
                (guide, kind == u32::from(!tangent), angle)
            }
            LineMode::Direction {
                guide, from, angle, ..
            } => {
                let parallel = *from == Some(DirectionRelation::Parallel);
                (guide, kind == if parallel { 2 } else { 3 }, angle)
            }
            _ => panic!("expected a kind of a ruled surface"),
        };
        assert!(fits, "kind {kind}");
        assert_eq!(angle.is_some(), kind == 2);
        // The angle of another kind is an option beside the three words.
        assert_eq!(sweep.native_options.len(), 3 + usize::from(kind != 2));
        assert!(matches!(&guide.picks, Picks::Named(picks) if picks.as_slice().len() == 2));
    }
}

#[test]
fn a_ruled_surface_without_edges_or_of_another_kind_is_unread() {
    let plane = WalkedEntity::Datum(3);
    for (kind, entities, directed) in [
        (0, vec![edge(1), plane.clone()], true),
        (3, vec![plane.clone()], true),
        (4, vec![edge(1), plane], true),
        // No direction holds the last entity.
        (2, vec![edge(1), edge(2)], false),
        (3, vec![edge(1), WalkedEntity::Body(None)], false),
    ] {
        let (sweep, unread, assumed) = ruled(kind, entities, directed);
        assert!(!assumed);
        assert!(matches!(sweep.section, ImplicitSection::Native(_)));
        assert!(unread.contains("the section and the edges"));
    }
}

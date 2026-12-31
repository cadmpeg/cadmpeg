//! Cuts of solids by a surface.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{Kept, SplitMode, SplitTool};
use cadmpeg_ir::design::selection::{PickTarget, Picks, Selection};

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::surface_cuts::SurfaceCut;
use crate::carchive::surface_words::WalkedSurfaces;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

/// Whether the bodies are named, what the tool is, and the kept side of the cut that holds
/// `targets` and `tool`.
fn cut(
    targets: Option<Vec<Option<WalkedEntity>>>,
    tool: Option<WalkedEntity>,
    reversed: Option<bool>,
) -> (bool, Option<PickTarget>, Option<Kept<Dimension<bool>>>) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="3"/><Extrusion Name="Boss" id="5"/><Feature Name="Sheet1" id="7"/><Feature Name="Cut1" id="9"/></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 3),
            ("moExtrusion_c", "Boss", 5),
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moSurfCut_c", "Cut1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let cut = SurfaceCut {
        // The object ends the lane.
        end: lane.native_payload.len(),
        targets,
        tool,
        reversed,
    };
    let surfaces = WalkedSurfaces {
        cuts: vec![cut],
        ..WalkedSurfaces::default()
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).surfaces = surfaces;
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let Operation::Split(split) = &timeline_feature(&timeline, "Cut1").definition.operation else {
        panic!("expected a cut")
    };
    let SplitMode::ByTools {
        targets: Some(targets),
        tools,
        kept,
        ..
    } = &split.mode
    else {
        panic!("expected a cut by a tool")
    };
    let tool = match tools {
        SplitTool::Geometry { tools, .. } => match &tools.picks {
            Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
            _ => None,
        },
        SplitTool::Plane(plane) => match &plane.inputs[0].reference {
            Some(InputReference::Picks(Selection {
                picks: Picks::Named(picks),
                ..
            })) => Some(picks.as_slice()[0].target.clone()),
            _ => panic!("a plane without its datum"),
        },
        SplitTool::Silhouette(_) => panic!("a cut by a silhouette"),
    };
    (matches!(targets.picks, Picks::Named(_)), tool, kept.clone())
}

#[test]
fn a_surface_cut_names_its_bodies_its_surface_and_the_side_it_keeps() {
    let body = || Some(WalkedEntity::Body(Some(vec![74, 5, 1, 0, 1])));
    let side = |reversed| {
        Some(Kept::Side {
            side: Dimension::Literal(reversed),
        })
    };
    let (named, tool, kept) = cut(
        Some(vec![body()]),
        Some(WalkedEntity::Surface(7)),
        Some(true),
    );
    assert!(named);
    assert!(matches!(tool, Some(PickTarget::FeatureResult(_))));
    assert_eq!(kept, side(true));
    // One body has no face that names it, and the tool is a plane.
    let targets = Some(vec![body(), Some(WalkedEntity::Body(None))]);
    let (named, tool, kept) = cut(targets, Some(WalkedEntity::Datum(3)), Some(false));
    assert!(!named);
    assert!(matches!(tool, Some(PickTarget::Datum { .. })));
    assert_eq!(kept, side(false));
    // A component with no identifier names no body. One with an identifier that no feature lists
    // names a body that the design does not hold.
    for (ids, known) in [(vec![], true), (vec![99], false)] {
        let targets = Some(vec![body(), Some(WalkedEntity::BodyIds(ids))]);
        let (named, ..) = cut(targets, Some(WalkedEntity::Datum(3)), Some(false));
        assert_eq!(named, known);
    }
    assert_eq!(cut(None, None, None), (false, None, None));
}

//! The edges, the end and the method of surface extensions and untrimmed surfaces.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::surface::{Extend, ExtendLimit, ExtendMethod};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks, SelectionRule};

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedEntity, WalkedExtension};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

/// The extension that a feature of `class` with the edges `edges` states, where `end` is the
/// entity after its data, and whether its method is noted as assumed.
fn stated(
    class: &str,
    edges: Vec<Option<WalkedEntity>>,
    end: Option<WalkedEntity>,
    own_faces: bool,
) -> (Extend, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Feature Name="Extend1" id="9"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            (class, "Extend1", 9),
        ],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let lane = &mut native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Extend1");
    let from = usize::try_from(name.unwrap().offset).unwrap();
    // The data of the extension ends with an f64.
    let at = from + 8;
    lane.native_payload[from..at].copy_from_slice(&70_f64.to_le_bytes());
    let lane = &native.feature_input_lanes[0];
    let mut exact = ExactProfiles::default();
    let up_to = end.is_some();
    exact.insert_extensions(
        &lane.id,
        vec![WalkedExtension {
            at,
            edges,
            up_to,
            own_faces,
        }],
    );
    exact.insert_entities(&lane.id, vec![(at + 1, end)]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Extend1");
    let Operation::Extend(extend) = &feature.definition.operation else {
        panic!("expected an extension")
    };
    let code = SldprtLossCode::DesignExtensionMethodAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == code);
    ((**extend).clone(), assumed)
}

/// A side face of the sheet, by its list.
fn side(local: u32) -> Vec<u32> {
    vec![74, 7, 1, 0, local]
}

fn edge() -> WalkedEntity {
    WalkedEntity::Edge(vec![side(1), side(2)])
}

#[test]
fn an_extension_up_to_a_body_ends_at_the_faces_of_the_body() {
    let body = Some(WalkedEntity::Body(Some(side(1))));
    let (extend, assumed) = stated("moExtendRefSurface_c", vec![Some(edge())], body, false);
    assert!(assumed);
    assert_eq!(extend.method, Some(ExtendMethod::Natural));
    assert!(matches!(extend.edges.picks, Picks::Named(_)));
    let Some(ExtendLimit::UpTo(target)) = &extend.limit else {
        panic!("an end at an entity")
    };
    let Picks::Named(picks) = &target.picks else {
        panic!("a named end")
    };
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

#[test]
fn an_extension_with_faces_of_its_own_runs_on_tangent() {
    let (extend, assumed) = stated("moExtendRefSurface_c", vec![Some(edge())], None, true);
    assert!(assumed);
    assert_eq!(extend.method, Some(ExtendMethod::Tangent));
}

#[test]
fn an_extension_with_an_edge_that_has_no_name_leaves_its_edges_unread() {
    let (extend, _) = stated(
        "moExtendRefSurface_c",
        vec![Some(edge()), None],
        None,
        false,
    );
    assert_eq!(extend.edges.picks, Picks::Unread);
}

/// An untrimmed surface extends to the natural boundary. A picked face gives all its edges.
#[test]
fn an_untrimmed_surface_runs_to_the_natural_boundary() {
    let face = Some(WalkedEntity::Face(side(1)));
    let (extend, assumed) = stated("moUnTrimRefSurf_c", vec![face.clone()], None, false);
    assert!(!assumed);
    assert_eq!(extend.limit, Some(ExtendLimit::Natural));
    let Picks::Rule { terms, .. } = &extend.edges.picks else {
        panic!("a rule")
    };
    let edges = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    assert_eq!(terms[0].rule, edges);

    let (extend, _) = stated("moUnTrimRefSurf_c", vec![Some(edge())], None, false);
    assert!(matches!(extend.edges.picks, Picks::Named(_)));
    let percentage = cadmpeg_ir::codec_name!("sldprt:untrim_distance");
    let Some(NativeOption::Real(Dimension::Literal(percentage))) =
        extend.native_options.get(&percentage)
    else {
        panic!("a percentage")
    };
    assert!((percentage.get() - 70.0).abs() < 1e-12);
    let (extend, _) = stated("moUnTrimRefSurf_c", vec![Some(edge()), face], None, false);
    assert_eq!(extend.edges.picks, Picks::Unread);
}

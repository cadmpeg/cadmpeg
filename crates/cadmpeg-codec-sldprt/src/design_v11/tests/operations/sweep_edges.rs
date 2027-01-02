// SPDX-License-Identifier: Apache-2.0
//! The path of a sweep along edges of the model.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::design_read::SweepPath;
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

#[test]
fn a_path_that_one_configuration_retains_is_charged() {
    use cadmpeg_ir::design::ids::ConfigurationId;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
        &[
            ("moExtrusion_c", "Boss", 5),
            ("moSweepRefSurface_c", "Last", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    let datums = crate::resolved_features::datums::Datums::default();
    let read = || {
        let objects = objects(histories, lanes);
        let hops = crate::design_v11::read::selections::Hops::default();
        crate::design_v11::read::Read::new(
            histories,
            lanes,
            &datums,
            &datums,
            hops,
            objects,
            ir.tolerances,
        )
    };
    let id =
        |key: &str| ConfigurationId::mint(format!("sldprt:model:configuration#{key}")).unwrap();
    let configured = [(id("active"), read()), (id("other"), read())];
    let active = id("active");
    for retains in ["active", "other"] {
        let retained = SweepPath::Retained("its path record".to_owned());
        let paths = std::collections::HashMap::from([(record_id(&native, "Last"), retained)]);
        let stated = crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                histories,
                &datums,
                lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap(),
            configuration_sweep_paths: [(id(retains), paths)].into_iter().collect(),
            ..Default::default()
        };
        let mut timeline = crate::design_v11::tree::timeline(histories).unwrap();
        let entries =
            crate::design_v11::parameters::Entries::new(histories, histories, &timeline).unwrap();
        let typed = crate::design_v11::typed::project(
            &ir.model.tessellations,
            &stated,
            &read(),
            &mut timeline,
            &entries,
            &crate::design_v11::typed::Scope {
                ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
                definition: &ir.design.scopes[0].definition,
                outside_profile: &std::collections::HashSet::new(),
                geometry: &ir.geometry,
                linear: ir.tolerances.linear.get(),
                configured: &configured,
                active: Some(&active),
                built: None,
                sheet: crate::design_v11::sheet_metal::Inputs::default(),
            },
            crate::design_v11::tests::no_ids(),
        )
        .unwrap();
        let code = SldprtLossCode::FeatureSweepPathRetained.kind();
        let notes = typed.operations.iter().filter(|note| note.code == code);
        assert_eq!(notes.count(), 1, "{retains}");
    }
}

#[test]
fn a_sweep_along_edges_takes_those_of_its_second_group() {
    let side = |local: u32| vec![74, 5, 7, 0, local];
    let edge = |first| WalkedEntity::Edge(vec![side(first), side(first + 1)]);
    let face = WalkedEntity::Face(side(1));
    let section = || vec![edge(1)];
    for (groups, known) in [
        (vec![section(), vec![edge(2), edge(3)]], 2),
        (vec![section(), vec![edge(2), face]], 0),
        (vec![section()], 0),
    ] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
            &[
                ("moExtrusion_c", "Boss", 5),
                ("moSweepRefSurface_c", "Last", 9),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Last");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let mut exact = ExactProfiles::default();
        let groups = groups.into_iter().map(|group| (at, group));
        walk_of(&mut exact, &lane.id).groups = groups.collect();
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let datums = crate::resolved_features::datums::Datums::default();
        let lanes = &native.feature_input_lanes;
        let retained = SweepPath::Retained("its path record".to_owned());
        let read = crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                &native.feature_histories,
                &datums,
                lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap(),
            sweep_paths: std::collections::HashMap::from([(record_id(&native, "Last"), retained)]),
            ..Default::default()
        };
        let (timeline, _, typed) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a sweep")
        };
        let count = match &sweep.path.picks {
            Picks::Named(picks) => picks.as_slice().len(),
            _ => 0,
        };
        assert_eq!(count, known);
        // The design names the edges, so the native record is no loss.
        let retained = noted(&typed.operations, SldprtLossCode::FeatureSweepPathRetained);
        assert_eq!(retained.is_some(), known == 0);
    }
}

/// A sweep whose object holds a face as its section takes that face. A face that no feature of the
/// design made leaves the section unread, and no sketch stands in for it.
#[test]
fn a_sweep_of_a_face_has_it_as_its_section() {
    use crate::carchive::reader::{WalkedSweep, WalkedSweepCurve, WalkedSweepSection};
    use cadmpeg_ir::design::ops::swept::SweepSection;

    let (ir, read, native, _) = super::sweep_paths::with_chained_sketch("moSweep_c");
    let face = |producer| Some(WalkedEntity::Face(vec![74, producer, 7, 0, 1]));
    for (section, named, entity) in [
        (WalkedSweepSection::Source(8), true, false),
        (WalkedSweepSection::Face(face(7)), true, true),
        (WalkedSweepSection::Face(face(99)), false, false),
        (WalkedSweepSection::Face(None), false, false),
    ] {
        let case = format!("{section:?}");
        let sweep = WalkedSweep {
            curve: WalkedSweepCurve::Unread,
            options: None,
            name: "Last".to_owned(),
            section,
            path: None,
            chain: None,
            partial: false,
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &native.feature_input_lanes[0].id).sweeps = vec![sweep];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a sweep")
        };
        let SweepSection::Profile(section) = &sweep.section else {
            panic!("a profile")
        };
        let picks = match &section.picks {
            Picks::Named(picks) => picks.as_slice(),
            _ => &[],
        };
        assert_eq!(!picks.is_empty(), named, "{case}");
        let face = matches!(picks, [pick] if matches!(pick.target, PickTarget::Entity(_)));
        assert_eq!(face, entity, "{case}");
        let mut notes = typed.operations.iter();
        let unread = notes.any(|note| {
            note.code == SldprtLossCode::DesignOperandUnread.kind()
                && note.message.contains("the section of a sweep")
        });
        assert_eq!(unread, !named, "{case}");
    }
}

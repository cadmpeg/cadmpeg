// SPDX-License-Identifier: Apache-2.0
//! The curves of its sketch that the path of a sweep names.

use super::*;

/// The path that names curves of its sketch by their chain identifiers takes
/// them in its order, also where the sketch holds other curves. An identifier
/// of no curve leaves the path unread.
#[test]
fn a_walked_path_takes_the_curves_that_its_chain_names() {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Sweep1" Type="Sweep" id="9"/>
        </Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7), ("moSweep_c", "Sweep1", 9)],
    );
    let (ir, mut read) = super::super::state_zero::read_fixture_for(ir);
    for entity in &mut read.sketch_entities {
        let marker = entity.native_ref.take();
        entity.native_ref = marker.map(|marker| marker.replace("native:", "sldprt:native:marker#"));
    }
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let sketch = record_id(&native, "Sketch1");
    let lane = &mut native.feature_input_lanes[0];
    let mut payload = lane.native_payload.to_vec();
    for (identifier, curve) in [
        (27u32, "sldprt:native:marker#l0"),
        (24, "sldprt:native:marker#l1"),
        (4, "sldprt:native:marker#l2"),
    ] {
        payload.extend(identifier.to_le_bytes());
        payload.extend([0; 4]);
        let offset = u64::try_from(payload.len()).unwrap();
        crate::test_support::sketch_records::sketch_record_head(&mut payload);
        payload.extend([0, 0, 1, 0, 1, 0, 0, 0]);
        payload.extend((-1.0f64).to_le_bytes());
        payload.extend([0; 16]);
        let kind = crate::records::SketchInputKind::LineOrCircle;
        let mut marker =
            crate::records::SketchInputEntity::new(curve, lane.id.as_str(), 0, offset, kind);
        marker.feature_ref = Some(sketch.clone());
        lane.sketch_entities.push(marker);
    }
    lane.native_payload = payload.into();
    let lane = &native.feature_input_lanes[0];
    let curves = ["sldprt:native:marker#l2", "sldprt:native:marker#l0"].map(|curve| {
        let mut entities = read.sketch_entities.iter();
        let entity = entities.find(|entity| entity.native_ref.as_deref() == Some(curve));
        PickTarget::SketchEntity(entity.unwrap().id().clone())
    });
    for (chain, known) in [(vec![4, 27], true), (vec![4, 9999], false)] {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        let sweep = crate::carchive::reader::WalkedSweep {
            curve: crate::carchive::reader::WalkedSweepCurve::Unread,
            options: None,
            name: "Sweep1".to_owned(),
            section: None,
            path: Some(8),
            chain: Some(chain),
        };
        exact.insert_sweeps(&lane.id, vec![sweep]);
        let mut objects =
            super::super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Sweep1").definition.operation
        else {
            panic!("sweep")
        };
        let Picks::Named(picks) = &sweep.path.picks else {
            assert!(!known);
            continue;
        };
        assert!(known);
        let picks = picks.as_slice().iter().map(|pick| pick.target.clone());
        assert!(picks.eq(curves.clone()));
    }
}

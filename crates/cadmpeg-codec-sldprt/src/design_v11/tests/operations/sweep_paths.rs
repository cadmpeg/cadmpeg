// SPDX-License-Identifier: Apache-2.0
//! The curves of a sketch that the path of a sweep or the guide of a loft names.

use super::*;
use crate::design_read::DesignRead;
use crate::native::SldprtNative;
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::bytes::push_fields;

/// A part with the sketch `Sketch1`, whose curves have the chain identifiers 27,
/// 24 and 4, and a feature `Last` of `class`. The picks are those of the curves 4
/// and 27.
fn with_chained_sketch(class: &str) -> (CadIr, DesignRead, SldprtNative, [PickTarget; 2]) {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Last" id="9"/>
        </Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7), (class, "Last", 9)],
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
        push_fields(&mut payload, "00 00 01 00 01 00 00 00 f64:-1.0 00*16");
        let kind = crate::records::SketchInputKind::LineOrCircle;
        let mut marker =
            crate::records::SketchInputEntity::new(curve, lane.id.as_str(), 0, offset, kind);
        marker.feature_ref = Some(sketch.clone());
        lane.sketch_entities.push(marker);
    }
    lane.native_payload = payload.into();
    let curves = ["sldprt:native:marker#l2", "sldprt:native:marker#l0"].map(|curve| {
        let mut entities = read.sketch_entities.iter();
        let entity = entities.find(|entity| entity.native_ref.as_deref() == Some(curve));
        PickTarget::SketchEntity(entity.unwrap().id().clone())
    });
    (ir, read, native, curves)
}

#[test]
fn a_walked_path_takes_the_curves_that_its_chain_names() {
    let (ir, read, native, curves) = with_chained_sketch("moSweep_c");
    let lane = &native.feature_input_lanes[0];
    for (chain, known) in [(vec![4, 27], true), (vec![4, 9999], false)] {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        let sweep = crate::carchive::reader::WalkedSweep {
            curve: crate::carchive::reader::WalkedSweepCurve::Unread,
            options: None,
            name: "Last".to_owned(),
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
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Last").definition.operation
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

/// A guide of a loft that is one contour of a sketch takes the curves of that
/// contour. A guide that the walk does not give stays unread.
#[test]
fn a_loft_guide_takes_the_curves_of_its_contour() {
    use crate::carchive::reader::{GuideContour, WalkedGuides};
    let (ir, read, native, curves) = with_chained_sketch("moBlend_c");
    let lane = &native.feature_input_lanes[0];
    let (sketch, loft) = (record_id(&native, "Sketch1"), record_id(&native, "Last"));
    let contour = |curves| Some(GuideContour { sketch: 8, curves });
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    let guides = WalkedGuides {
        name: "Last".to_owned(),
        guides: vec![contour(vec![4, 27]), contour(vec![9999]), None],
    };
    exact.insert_guides(&lane.id, vec![guides]);
    let mut objects = super::super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let operands = LoftOperands {
        sections: Ok(vec![Ok(sketch.clone()), Ok(sketch)]),
        guides: Ok(vec![None, None, None]),
        short_form: false,
    };
    objects.lofts.insert(loft, operands);
    let (timeline, _, _) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Loft(loft) = &timeline_feature(&timeline, "Last").definition.operation else {
        panic!("loft")
    };
    let [first, others @ ..] = &loft.guides[..] else {
        panic!("three guides")
    };
    let Picks::Named(picks) = &first.path.picks else {
        panic!("the first guide is read")
    };
    let picks = picks.as_slice().iter().map(|pick| pick.target.clone());
    assert!(picks.eq(curves));
    assert_eq!(others.len(), 2);
    assert!(others.iter().all(|guide| guide.path.picks == Picks::Unread));
}

//! The operands of projected curves.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with_read};
use crate::carchive::reader::WalkedEntity;
use crate::design_read::nodes::Role;
use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

/// The curve feature whose object names the features `children` and the entities `entities`,
/// after a sheet with the number 7 and the sketches 8 and 9.
fn projected(children: Vec<u32>, entities: Vec<WalkedEntity>) -> CurveFeature {
    projected_with_notes(children, entities).0
}

/// [`projected`], and whether a loss names an operand that is not read.
fn projected_with_notes(children: Vec<u32>, entities: Vec<WalkedEntity>) -> (CurveFeature, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Sketch Name="Sketch1" id="8"/><Sketch Name="Sketch2" id="9"/><Feature Name="Curve1" id="10"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moProfileFeature_c", "Sketch2", 9),
            ("moRefCurve_c", "Curve1", 10),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Curve1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    exact.insert_children(&lane.id, vec![(10, children)]);
    let entities = entities.into_iter().enumerate();
    let entities = entities.map(|(index, entity)| (at + 1 + index, Some(entity)));
    exact.insert_entities(&lane.id, entities.collect());
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(histories, &datums, lanes).unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, histories).unwrap(),
        ..Default::default()
    };
    for name in ["Sketch1", "Sketch2"] {
        let id = SketchId::mint(format!("sldprt:model:sketch#test:{name}")).unwrap();
        let mut nodes = read.nodes.iter_mut();
        let node = nodes.find(|node| node.name.as_deref() == Some(name));
        node.unwrap().role = Role::Sketch(Some(id.clone()));
        read.sketches.push(Sketch {
            id,
            name: Some(name.into()),
            configuration: None,
            placement: SketchPlacement::Unresolved {},
            profiles: SketchProfiles::default(),
            native_ref: None,
        });
    }
    let (timeline, _, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Curve1");
    let Operation::Curve(curve) = &feature.definition.operation else {
        panic!("expected a curve")
    };
    let code = SldprtLossCode::DesignOperandUnread.kind();
    let clause = "what a projected curve names beside its sketches";
    let mut unread = typed.operations.iter().filter(|note| note.code == code);
    let unread = unread.any(|note| note.message.contains(clause));
    ((**curve).clone(), unread)
}

#[test]
fn a_projected_curve_of_two_sketches_keeps_them_in_stored_order() {
    let curve = projected(vec![9, 8], Vec::new());
    assert!(matches!(curve.definition, CurveDefinition::Native(_)));
    let option = cadmpeg_ir::codec_name!("sldprt:projected_sketches");
    let Some(NativeOption::OrderedSelection(sketches)) = curve.native_options.get(&option) else {
        panic!("the sketches")
    };
    let Picks::Named(picks) = &sketches.picks else {
        panic!("named sketches")
    };
    let sketch = |name| {
        let id = format!("sldprt:model:sketch#test:{name}");
        PickTarget::Sketch(SketchId::mint(id).unwrap())
    };
    let targets = picks.as_slice().iter().map(|pick| pick.target.clone());
    assert_eq!(
        targets.collect::<Vec<_>>(),
        [sketch("Sketch2"), sketch("Sketch1")]
    );
}

#[test]
fn a_projected_curve_of_one_sketch_lies_on_the_faces_that_its_object_names() {
    let face = WalkedEntity::Face(vec![74, 7, 1, 0, 1]);
    let curve = projected(vec![8], vec![face]);
    let CurveDefinition::Projection { source, onto, .. } = &curve.definition else {
        panic!("a projection")
    };
    assert!(matches!(source.picks, Picks::Named(_)));
    assert!(matches!(onto.picks, Picks::Named(_)));
    let alone = projected(vec![8], Vec::new());
    assert!(matches!(alone.definition, CurveDefinition::Native(_)));
    assert!(alone.native_options.is_empty());
}

/// An object that names another entity than a face beside its two sketches keeps the sketches, and
/// the loss names the rest.
#[test]
fn a_projected_curve_of_two_sketches_reports_what_else_its_object_names() {
    let edge = WalkedEntity::Edge(vec![vec![74, 7, 1, 0, 1], vec![74, 7, 1, 0, 2]]);
    for (entities, reported) in [(Vec::new(), false), (vec![edge], true)] {
        let (curve, unread) = projected_with_notes(vec![9, 8], entities);
        assert_eq!(curve.native_options.len(), 1);
        assert_eq!(unread, reported);
    }
}

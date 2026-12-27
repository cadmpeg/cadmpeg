// SPDX-License-Identifier: Apache-2.0
//! Sketch blocks in the neutral document.

use super::*;
use crate::sketch::tests::block::{attached, labels, stated_inventory};
use crate::sketch::SketchProjection;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::ops::sketch::EntityForm;
use cadmpeg_ir::ids::Identity;

fn neutral(projected: &SketchProjection) -> CadIr {
    let mut ir = crate::test_support::root_part_ir();
    let sketches = &projected.reads;
    let natives = sketches
        .sketches
        .iter()
        .filter_map(|sketch| sketch.native_ref.clone())
        .chain(sketches.blocks.iter().map(|block| block.native_ref.clone()))
        .chain(
            sketches
                .block_instances
                .iter()
                .map(|instance| instance.native_ref.clone()),
        )
        .chain(sketches.constraints.iter().filter_map(|constraint| {
            Some(constraint.design.native_ref.as_ref()?.as_str().to_owned())
        }))
        .chain(
            sketches
                .entities
                .iter()
                .chain(sketches.blocks.iter().flat_map(|block| &block.entities))
                .flat_map(|entity| entity.native_ref.iter().chain(&entity.endpoint_refs))
                .cloned(),
        )
        .collect::<std::collections::BTreeSet<_>>();
    let records = natives
        .into_iter()
        .map(|id| {
            let id = Identity::new(&id).expect("native id");
            cadmpeg_ir::native::NativeRecord::new(id, serde_json::Map::new())
                .expect("native record")
        })
        .collect::<Vec<_>>();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .insert(cadmpeg_core::nonblank_literal!("records"), records);

    let host = &sketches.sketches[0];
    let node = crate::feature::node::Node {
        id: host.owner.clone(),
        record: host.native_ref.clone().expect("sketch record"),
        ordinal: 0,
        name: Some("Sketch".into()),
        suppressed: None,
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Sketch,
    };
    let nodes = [node];
    let operations = crate::feature::operation::Operations::new();
    let reads = crate::design_v11::Reads {
        sketches,
        nodes: crate::feature::node::Nodes {
            nodes: &nodes,
            operations: &operations,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut Vec::new())
        .expect("history");
    project(&ctx, &mut ir, reads).expect("sketches");
    ir
}

#[test]
fn a_block_is_a_sketch_of_its_folder_and_an_instance_shows_its_curves() {
    let inventory = stated_inventory();
    let projected = attached(&inventory, &labels());
    let ir = neutral(&projected);
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");

    let block = ir
        .design
        .sketches
        .iter()
        .find(|sketch| matches!(sketch.plane, SketchPlane::Block))
        .expect("block sketch");
    let owner = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == block.owner)
        .expect("block feature");
    assert_eq!(owner.name.as_deref(), Some("Vane"));
    assert_eq!(
        owner.definition.operation,
        FeatureOperation::Sketch(block.id.clone())
    );
    assert!(ir.design.containers.iter().any(|container| matches!(
        container,
        Container::Unordered { kind: UnorderedKind::Group, name: Some(name), members, .. }
            if name == "Blocks" && members.len() == 1
    )));

    let definition = |id: &str| {
        &ir.design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str() == format!("inventor:design:sketch-entity#{id}"))
            .expect(id)
            .definition
    };
    assert!(matches!(
        definition("segment-21"),
        EntityDefinition::Free(PlanarCurve::Circle { center, .. })
            if center.get() == Point2::new(0.0, 0.0)
    ));
    let EntityDefinition::Defined { form, .. } = definition("segment-9") else {
        panic!("block instance form");
    };
    let EntityForm::BlockInstance(instance) = form.as_ref() else {
        panic!("block instance form");
    };
    assert_eq!(instance.block, block.id);
    assert_eq!(
        instance
            .placement
            .expect("placement")
            .apply_point(Point2::new(1.0, 2.0)),
        Point2::new(51.0, 12.0)
    );
    let EntityDefinition::Defined {
        form,
        solved: Some(PlanarCurve::Circle { center, .. }),
    } = definition("segment-9-21")
    else {
        panic!("shown circle");
    };
    assert_eq!(center.get(), Point2::new(50.0, 10.0));
    assert!(matches!(
        form.as_ref(),
        EntityForm::Instanced { instance, of }
            if instance.as_str() == "inventor:design:sketch-entity#segment-9"
                && of.as_str() == "inventor:design:sketch-entity#segment-21"
    ));
    assert!(ir.design.sketch_constraints.iter().any(|constraint| {
        matches!(constraint.relation, SketchRelation::Tangent { .. })
            && serde_json::to_string(&constraint.relation)
                .expect("relation")
                .contains("sketch-entity#segment-9-21")
    }));
}

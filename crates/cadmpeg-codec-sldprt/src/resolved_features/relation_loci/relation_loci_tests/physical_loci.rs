use super::super::canonicalize_physical_loci;
use crate::design_read::sketches::SketchEntity;
use crate::test_support::design::line_entity;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;

const EPS_PHYSICAL_LOCUS_QUANTIZATION: f64 = 1.0e-8;

fn canonicalize(loci: &mut Vec<SketchLocus>, entities: &[SketchEntity]) {
    let index = entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect();
    canonicalize_physical_loci(loci, &index, EPS_PHYSICAL_LOCUS_QUANTIZATION);
}

#[test]
fn coincident_physical_loci_keep_the_smallest_identity_and_role() {
    let sketch = SketchId::mint("synthetic:test:id#physical").unwrap();
    let first = line_entity(
        "synthetic:test:id#first",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
    );
    let second = line_entity(
        "synthetic:test:id#second",
        &sketch,
        Point2::new(1.0, 0.0),
        Point2::new(2.0, 0.0),
    );
    let mut loci = vec![
        SketchLocus::Start(second.id().clone()),
        SketchLocus::End(first.id().clone()),
    ];
    let expected = vec![SketchLocus::End(first.id().clone())];
    let entities = [first, second];
    canonicalize(&mut loci, &entities);
    assert_eq!(loci, expected);
}

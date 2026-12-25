// SPDX-License-Identifier: Apache-2.0

use super::{one, PatternLayout, PatternOperands, Reader};
use crate::design_read::sketches::Helper;
use crate::design_v11::sketch::{pick, selection};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget};
use std::collections::HashMap;

/// The points that records state, with their helper kinds.
type PointRecords = HashMap<SketchEntityId, Option<Helper>>;

pub(super) fn read(reader: &mut Reader<'_>, operands: &PatternOperands<'_>) -> PatternLayout {
    reader.unread("the skipped instances of a sketch-driven pattern");
    reader.unread("the geometry-pattern switch of a sketch-driven pattern");
    let layout = one(&operands.point_layouts).and_then(|layout| {
        let sketch = reader.sketch_of(&layout.sketch.id)?;
        let records = reader.context.point_records;
        let stated = reader
            .context
            .entities
            .iter()
            .filter(|entity| entity.sketch == sketch && states_point(entity, records))
            .collect::<Vec<_>>();
        reader.out.sketch_pattern_counts.push((
            reader.feature.id.clone(),
            stated.len(),
            layout.stored_instances,
        ));
        let points = points(&stated, records, layout.stored_instances)?;
        reader
            .out
            .sketch_pattern_layouts
            .push((reader.feature.id.clone(), layout.at));
        let reference = reader.placed(
            "the way the reference point of a sketch-driven pattern was picked",
            Some(layout.reference),
        );
        Some(PatternLayout::Points {
            points,
            reference: Some(Locus::Point(Box::new(reference))),
        })
    });
    layout.unwrap_or_else(|| {
        reader.unread("the sketch and ordered points of a sketch-driven pattern");
        reader.unread("the way the reference point of a sketch-driven pattern was picked");
        PatternLayout::Native(cadmpeg_core::nonblank_literal!("sldprt:pattern"))
    })
}

/// Whether `entity` is a point that a record of the sketch states. Neither a point
/// the decoder makes, for a curve end, a relation or a block insertion, nor a
/// helper that is no position holds an instance.
fn states_point(entity: &SketchEntity<Planar>, records: &PointRecords) -> bool {
    is_point(entity)
        && records
            .get(&entity.id)
            .is_some_and(|helper| !helper.is_some_and(Helper::no_position))
}

/// The picks of the `stated` points, in their order. None where it is open which
/// of them hold an instance: one is a construction point or a helper, or ends or
/// centers a curve.
fn points(
    stated: &[&SketchEntity<Planar>],
    records: &PointRecords,
    instances: Option<usize>,
) -> Option<OrderedSelection> {
    let mut selected = Vec::new();
    for entity in stated {
        let helper = records.get(&entity.id).copied().flatten();
        if entity.construction == Some(true) || helper.is_some() || !entity.roles.is_empty() {
            return None;
        }
        selected.push(pick(PickTarget::SketchEntity(entity.id.clone())));
    }
    if selected.is_empty() || instances.is_some_and(|count| count <= selected.len()) {
        return None;
    }
    selection(selected).ok()
}

fn is_point(entity: &SketchEntity<Planar>) -> bool {
    matches!(
        entity.definition,
        EntityDefinition::Free(PlanarCurve::Point(_))
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Point(_)),
                ..
            }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityRole};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    fn entity(name: &str, construction: bool) -> SketchEntity<Planar> {
        SketchEntity {
            id: SketchEntityId::mint(format!("synthetic:test:entity#{name}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#points").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
            )),
            roles: Vec::new(),
            construction: Some(construction),
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    fn records(entities: &[SketchEntity<Planar>]) -> PointRecords {
        entities
            .iter()
            .map(|entity| (entity.id.clone(), None))
            .collect()
    }

    /// The picks of the points of `entities` that `records` state.
    fn picked(
        entities: &[SketchEntity<Planar>],
        records: &PointRecords,
        instances: Option<usize>,
    ) -> Option<Vec<PickTarget>> {
        let stated = entities
            .iter()
            .filter(|entity| states_point(entity, records))
            .collect::<Vec<_>>();
        let Picks::Named(named) = points(&stated, records, instances)?.picks else {
            panic!("named points")
        };
        Some(
            named
                .as_slice()
                .iter()
                .map(|pick| pick.target.clone())
                .collect(),
        )
    }

    fn targets(entities: &[SketchEntity<Planar>]) -> Option<Vec<PickTarget>> {
        Some(
            entities
                .iter()
                .map(|entity| PickTarget::SketchEntity(entity.id.clone()))
                .collect(),
        )
    }

    #[test]
    fn point_picks_keep_stored_order() {
        let entities = [entity("second", false), entity("first", false)];
        assert_eq!(
            picked(&entities, &records(&entities), Some(3)),
            targets(&entities)
        );
    }

    #[test]
    fn a_point_no_record_states_holds_no_instance() {
        let entities = [entity("stated", false), entity("line/end-point", false)];
        assert_eq!(
            picked(&entities, &records(&entities[..1]), Some(2)),
            targets(&entities[..1])
        );
    }

    #[test]
    fn a_helper_that_is_no_position_holds_no_instance() {
        let entities = [entity("stated", false), entity("helper", false)];
        for helper in [Helper::Stated, Helper::PointType(8)] {
            let mut records = records(&entities);
            records.insert(entities[1].id.clone(), Some(helper));
            assert_eq!(
                picked(&entities, &records, Some(2)),
                targets(&entities[..1])
            );
        }
    }

    #[test]
    fn a_helper_that_may_be_a_position_keeps_the_layout_native() {
        let entities = [entity("stated", false), entity("helper", false)];
        let mut records = records(&entities);
        records.insert(entities[1].id.clone(), Some(Helper::PointType(6)));
        assert_eq!(picked(&entities, &records, None), None);
    }

    #[test]
    fn a_point_that_ends_a_curve_keeps_the_layout_native() {
        let mut entities = [entity("stated", false), entity("end", false)];
        entities[1].roles.push(EntityRole {
            of: SketchEntityId::mint("synthetic:test:entity#line").unwrap(),
            role: DefiningRole::Start,
        });
        assert_eq!(picked(&entities, &records(&entities), None), None);
    }

    #[test]
    fn fewer_stored_instances_keep_the_layout_native() {
        let entities = [entity("a", false), entity("b", false)];
        assert_eq!(picked(&entities, &records(&entities), Some(2)), None);
    }

    #[test]
    fn a_construction_point_keeps_the_layout_native() {
        let entities = [entity("a", false), entity("b", true)];
        assert_eq!(picked(&entities, &records(&entities), None), None);
    }

    #[test]
    fn a_missing_sketch_has_no_point_layout() {
        assert_eq!(picked(&[], &records(&[]), None), None);
    }
}

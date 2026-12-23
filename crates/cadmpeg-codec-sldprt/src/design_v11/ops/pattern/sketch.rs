// SPDX-License-Identifier: Apache-2.0

use super::{one, PatternLayout, PatternOperands, Reader};
use crate::design_v11::sketch::{pick, selection};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget};

pub(super) fn read(reader: &mut Reader<'_>, operands: &PatternOperands<'_>) -> PatternLayout {
    reader.unread("the skipped instances of a sketch-driven pattern");
    reader.unread("the geometry-pattern switch of a sketch-driven pattern");
    let layout = one(&operands.point_layouts).and_then(|layout| {
        let sketch = reader.sketch_of(&layout.sketch.id)?;
        let entities = reader
            .context
            .entities
            .iter()
            .filter(|entity| entity.sketch == sketch);
        let entities = entities.collect::<Vec<_>>();
        let count = entities.iter().filter(|entity| is_point(entity)).count();
        reader.out.sketch_pattern_counts.push((
            reader.feature.id.clone(),
            count,
            layout.stored_instances,
        ));
        let points = points(entities.into_iter(), layout.stored_instances)?;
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

fn points<'a>(
    entities: impl Iterator<Item = &'a SketchEntity<Planar>>,
    instances: Option<usize>,
) -> Option<OrderedSelection> {
    let mut selected = Vec::new();
    for entity in entities {
        if !is_point(entity) {
            continue;
        }
        if entity.construction == Some(true) {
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
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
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

    #[test]
    fn point_picks_keep_stored_order() {
        let entities = [entity("second", false), entity("first", false)];
        let selected = points(entities.iter(), Some(3)).unwrap();
        let Picks::Named(named) = selected.picks else {
            panic!("named points")
        };
        let targets = named
            .as_slice()
            .iter()
            .map(|pick| pick.target.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            entities
                .iter()
                .map(|entity| PickTarget::SketchEntity(entity.id.clone()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn fewer_stored_instances_keep_the_layout_native() {
        let entities = [entity("a", false), entity("b", false)];
        assert!(points(entities.iter(), Some(2)).is_none());
    }

    #[test]
    fn a_construction_point_keeps_the_layout_native() {
        let entities = [entity("a", false), entity("b", true)];
        assert!(points(entities.iter(), None).is_none());
    }

    #[test]
    fn a_missing_sketch_has_no_point_layout() {
        assert!(points(std::iter::empty(), None).is_none());
    }
}

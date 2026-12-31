// SPDX-License-Identifier: Apache-2.0
//! The rows of the relation tables of spatial sketches.

use std::collections::HashMap;

use cadmpeg_ir::design::ids::{SpatialSketchConstraintId, SpatialSketchEntityId};

use crate::design_read::nodes::Node;
use crate::design_read::relations::{
    ArrayKind, RecordDimension, RecordOperand, RecordOrigin, RowRelations, SpatialRow, UnownedRow,
};
use crate::design_read::spatial_sketches::{
    SpatialSketchConstraint, SpatialSketchConstraintDefinition,
    SpatialSketchConstraintDefinitionInput as Kind, SpatialSketchEntity,
};

/// Join the rows that belong to no planar sketch to the spatial sketches of `nodes`, where each
/// operand is an entity of the sketch or comes from outside it. State the native dimensions of
/// `constraints` between the entities that their objects name.
pub(crate) fn project(
    relations: &mut RowRelations,
    nodes: &[Node],
    entities: &[SpatialSketchEntity],
    constraints: &mut [SpatialSketchConstraint],
) {
    let sketches = nodes.iter();
    let sketches = sketches.filter_map(|node| Some((&*node.native_ref, node.spatial_sketch()?)));
    let sketches = sketches.collect::<HashMap<_, _>>();
    let records = entities.iter();
    let records = records.filter_map(|entity| Some((entity.native_ref.as_deref()?, entity)));
    let records = records.collect::<HashMap<_, _>>();
    let listed = entities.iter();
    let listed = listed.filter_map(|entity| Some((entity.list_record.as_ref()?, entity)));
    let listed = listed.collect::<HashMap<_, _>>();
    let own = |operand: &RecordOperand| {
        let marked = operand.record.as_deref();
        let marked = marked.and_then(|record| records.get(record).copied());
        marked.or_else(|| listed.get(&operand.list_record).copied())
    };
    for constraint in constraints {
        let entity = |operand: &RecordOperand| {
            let entity = own(operand).filter(|_| operand.origin == RecordOrigin::Sketch)?;
            (entity.sketch == constraint.sketch).then(|| entity.id().clone())
        };
        if let Some(definition) = dimension(constraint, &relations.unowned_dimensions, entity) {
            constraint.definition = definition;
        }
    }
    let stated = |row: &UnownedRow| {
        let relation = row.stated.as_ref()?;
        let sketch = *sketches.get(row.feature.as_deref()?)?;
        let entities = relation.operands.iter().map(|operand| {
            if operand.origin != RecordOrigin::Sketch {
                return Some(None);
            }
            let entity = own(operand)?;
            (&entity.sketch == sketch).then(|| Some(entity.id().clone()))
        });
        let entities = entities.collect::<Option<Vec<_>>>()?;
        entities.iter().any(Option::is_some).then_some(())?;
        let (_, place) = row.id.split_once('#')?;
        let id = format!("sldprt:model:spatial-sketch-constraint#{place}");
        Some(SpatialRow {
            row: row.id.clone(),
            id: SpatialSketchConstraintId::mint(id).ok()?,
            sketch: sketch.clone(),
            relation: relation.clone(),
            entities,
        })
    };
    let rows = relations.unowned.values().flatten();
    let mut rows = rows.filter_map(stated).collect::<Vec<_>>();
    rows.sort_by(|one, other| one.id.cmp(&other.id));
    relations.spatial = rows;
}

/// The distance of two points or the angle of two lines that the native `constraint` measures, from
/// the one dimension object of `dimensions` that holds its record.
fn dimension(
    constraint: &SpatialSketchConstraint,
    dimensions: &[RecordDimension],
    entity: impl Fn(&RecordOperand) -> Option<SpatialSketchEntityId>,
) -> Option<SpatialSketchConstraintDefinition> {
    let Kind::Native {
        parameter: Some(parameter),
        ..
    } = constraint.definition.kind()
    else {
        return None;
    };
    let (_, place) = constraint.native_ref.as_deref()?.split_once('#')?;
    let (lane, offset) = place.rsplit_once(':')?;
    let offset = offset.parse().ok()?;
    let mut holding = dimensions.iter();
    let dimension =
        holding.find(|dimension| dimension.lane == lane && dimension.span.contains(&offset))?;
    let [first, second] = dimension.operands.as_slice() else {
        return None;
    };
    let kinds = (dimension.class.as_str(), first.kind, second.kind);
    let parameter = parameter.clone();
    let ends = [entity(first)?, entity(second)?];
    let kind = match kinds {
        ("sgPntPntDist", ArrayKind::Point, ArrayKind::Point) => Kind::PointPointDistance {
            points: ends,
            parameter,
        },
        ("sgAnglDim", ArrayKind::Line, ArrayKind::Line) => Kind::LineLineAngle {
            lines: ends,
            parameter,
        },
        _ => return None,
    };
    SpatialSketchConstraintDefinition::try_from(kind).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_read::nodes::Role;
    use crate::design_read::relations::RecordRelation;
    use crate::design_read::sketches::ListRecord;
    use crate::design_read::spatial_sketches::SpatialSketchGeometry;
    use crate::test_support::records::feature_node;
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SpatialSketchId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_test_support::ids::mint;

    const LANE: &str = "7";

    fn operand(kind: ArrayKind, offset: usize, marked: bool) -> RecordOperand {
        RecordOperand {
            kind,
            tag: "0x8001".into(),
            slot: 0,
            record: marked.then(|| format!("marker:{offset}")),
            list_record: ListRecord {
                lane: LANE.to_owned(),
                offset,
            },
            origin: RecordOrigin::Sketch,
        }
    }

    /// Two lines, of which no marker record states the second.
    fn lines(sketch: &SpatialSketchId) -> [SpatialSketchEntity; 2] {
        let line = |name: &str| {
            let id = mint::<SpatialSketchEntityId>(&format!("{sketch}:entity:{name}"));
            let [from, to] = [0.0, 10.0].map(|x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)));
            let geometry = SpatialSketchGeometry::try_line_from_parts(from.unwrap(), to.unwrap());
            SpatialSketchEntity::new(id, sketch.clone(), geometry.unwrap())
        };
        let marked = line("marked").with_native_ref(Some("marker:100".into()));
        let mut listed = line("listed");
        listed.list_record = Some(operand(ArrayKind::Line, 200, false).list_record);
        [marked, listed]
    }

    #[test]
    fn a_row_of_a_spatial_sketch_names_its_entities_by_their_records() {
        let sketch = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#1");
        let entities = lines(&sketch);
        let feature = mint::<FeatureId>("sldprt:model:feature#1");
        let role = Role::SpatialSketch(Some(sketch.clone()));
        let node = feature_node(feature, None, "history:1", role);
        let row = |offset: usize, operands| UnownedRow {
            id: format!("sldprt:model:sketch-constraint#relation-row:7:{offset}"),
            feature: Some("history:1".into()),
            applied: true,
            stated: Some(RecordRelation {
                code: 7,
                flag: 0,
                operands,
            }),
        };
        let line = |offset, marked| operand(ArrayKind::Line, offset, marked);
        let rows = vec![
            row(300, vec![line(100, true), line(200, false)]),
            // A record that no entity states.
            row(400, vec![line(100, true), line(250, true)]),
        ];
        let mut relations = RowRelations {
            unowned: HashMap::from([("lane".to_owned(), rows)]),
            unowned_dimensions: vec![RecordDimension {
                lane: LANE.into(),
                span: 500..600,
                class: "sgAnglDim".into(),
                operands: vec![line(100, true), line(200, false)],
            }],
            ..RowRelations::default()
        };
        let parameter = mint::<ParameterId>("sldprt:model:parameter#1");
        let native = Kind::Native {
            native_kind: cadmpeg_core::nonblank_literal!("sldprt:sgAnglDim"),
            parameter: Some(parameter.clone()),
            operands: vec![crate::design_read::relations::SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("cd80"),
                object_index: Some(0),
                native_ref: None,
            }],
        };
        let mut constraints = [SpatialSketchConstraint {
            id: mint("sldprt:model:spatial-sketch-constraint#1"),
            sketch: sketch.clone(),
            definition: native.try_into().unwrap(),
            driving: Some(true),
            native_ref: Some("sldprt:feature-input:relation-instance#7:550".into()),
        }];
        project(&mut relations, &[node], &entities, &mut constraints);
        let ids = entities.each_ref().map(|entity| entity.id().clone());
        let [stated] = relations.spatial.as_slice() else {
            panic!("one row, not {:?}", relations.spatial);
        };
        assert_eq!(stated.sketch, sketch);
        assert_eq!(stated.entities, ids.clone().map(Some));
        let angle = Kind::LineLineAngle {
            lines: ids,
            parameter,
        };
        assert_eq!(constraints[0].definition.kind(), &angle);
    }
}

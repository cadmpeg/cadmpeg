// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::carchive::reader::{WalkedOffset, WalkedRow};
use crate::test_support::records::feature_lane;
use crate::word::CLASS_TAG_BIT;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;

const LINE_TAG: u16 = 0x9cc8;
const ARC_TAG: u16 = 0x9cc6;
const POINT_TAG: u16 = 0x9cc2;

#[derive(Default)]
struct Lane {
    payload: Vec<u8>,
}

impl Lane {
    fn prefix(&mut self, count: Option<u32>, external: bool) {
        if let Some(count) = count {
            self.payload.extend_from_slice(&count.to_le_bytes());
        } else {
            self.payload.extend_from_slice(&[0; 4]);
        }
        self.payload
            .extend_from_slice(&u16::from(external).to_le_bytes());
        self.payload.extend_from_slice(&[0; 8]);
    }

    fn head(&mut self) -> usize {
        let at = self.payload.len();
        push_fields(&mut self.payload, "ff ff 1f 00 03 ff*8 00 00 80 bf");
        self.payload.resize(at + 48, 0);
        self.payload.extend_from_slice(&1.0f64.to_le_bytes());
        at
    }

    fn point(&mut self, count: Option<u32>, u: f64, v: f64, cells: &[(u16, u16)]) -> usize {
        self.prefix(count, false);
        let at = self.head();
        self.payload.resize(at + 64, 0);
        self.payload.extend_from_slice(&[0x1e, 0x00]);
        self.payload.extend_from_slice(&u.to_le_bytes());
        self.payload.extend_from_slice(&v.to_le_bytes());
        self.payload.extend_from_slice(&[0; 4]);
        for &(tag, slot) in cells {
            self.cell(tag, slot);
        }
        self.payload
            .extend_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
        self.payload.resize(self.payload.len() + 20, 0);
        at
    }

    fn curve_head(&mut self, count: Option<u32>, start: u16, end: u16) -> usize {
        self.prefix(count, false);
        let at = self.head();
        self.payload.resize(at + 64, 0);
        self.payload.extend_from_slice(&start.to_le_bytes());
        self.payload.extend_from_slice(&end.to_le_bytes());
        self.payload.extend_from_slice(&[0; 4]);
        self.payload.extend_from_slice(&(-1.0f64).to_le_bytes());
        at
    }

    fn line(&mut self, count: Option<u32>, start: u16, end: u16) -> usize {
        let at = self.curve_head(count, start, end);
        self.payload.resize(at + 92, 0);
        at
    }

    fn arc(&mut self, count: Option<u32>, start: u16, end: u16, centre: u16) -> usize {
        let at = self.curve_head(count, start, end);
        self.payload.extend_from_slice(&1i32.to_le_bytes());
        self.payload.extend_from_slice(&centre.to_le_bytes());
        self.payload.extend_from_slice(&ARC_TAIL);
        self.payload.resize(at + 112, 0);
        at
    }

    fn cell(&mut self, tag: u16, slot: u16) {
        self.payload.extend_from_slice(&tag.to_le_bytes());
        self.payload.extend_from_slice(&slot.to_le_bytes());
        self.payload
            .extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    }

    fn row(&mut self, code: u32, flag: u16, cells: &[(u16, u16)]) -> usize {
        let at = self.payload.len();
        self.payload.extend_from_slice(&code.to_le_bytes());
        self.payload.extend_from_slice(&[0x02, 0x00]);
        self.payload.extend_from_slice(&flag.to_le_bytes());
        self.payload
            .extend_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0x00, 0x00]);
        for &(tag, slot) in cells {
            self.cell(tag, slot);
        }
        self.payload.resize(self.payload.len() + 40, 0);
        at
    }
}

fn chain_and_arc() -> (Lane, [usize; 3]) {
    chain_and_arc_with(LINE_TAG)
}

fn chain_and_arc_with(line_tag: u16) -> (Lane, [usize; 3]) {
    let mut lane = Lane::default();
    lane.payload.resize(64, 0);
    lane.point(Some(7), 0.0, 0.0, &[(line_tag, 0)]);
    lane.point(None, 0.01, 0.0, &[(line_tag, 0), (line_tag, 1)]);
    lane.point(None, 0.01, 0.01, &[(line_tag, 1), (line_tag, 2)]);
    lane.point(None, 0.0, 0.01, &[(line_tag, 2)]);
    lane.point(None, 0.03, 0.0, &[(ARC_TAG, 0)]);
    lane.point(None, 0.02, 0.01, &[(ARC_TAG, 0)]);
    lane.point(None, 0.02, 0.0, &[]);
    lane.line(Some(3), 0, 1);
    lane.line(None, 1, 2);
    lane.line(None, 2, 3);
    lane.arc(Some(1), 4, 5, 6);
    lane.payload.resize(lane.payload.len() + 30, 0);
    let horizontal = lane.row(4, 0, &[(line_tag, 0)]);
    let tangent = lane.row(6, 1, &[(ARC_TAG, 0), (line_tag, 2)]);
    let coincident = lane.row(9, 0, &[(POINT_TAG, 0), (POINT_TAG, 5)]);
    (lane, [horizontal, tangent, coincident])
}

#[test]
fn a_scalar_operand_takes_the_record_of_the_array_that_its_lane_gives_the_tag() {
    use crate::records::operand_tag::NativeOperandTag;
    use crate::records::{FeatureInputOperand, FeatureInputOperandKind, SketchInputKind};
    use crate::resolved_features::operands::resolve_scalar_operand_markers;

    let (lane, _) = chain_and_arc();
    let sketch = &lane_tables(&lane.payload)[0];
    let marker = |kind, slot: usize, record: usize| {
        let index = u32::try_from(slot).unwrap();
        SketchInputEntity::new(
            format!("{kind:?}-{slot}"),
            "lane",
            index,
            u64::try_from(record).unwrap(),
            kind,
        )
        .with_test_identity(Some(index), None)
    };
    let markers = [
        (SketchInputKind::Point, &sketch.points),
        (SketchInputKind::LineOrCircle, &sketch.lines),
        (SketchInputKind::Arc, &sketch.arcs),
    ]
    .into_iter()
    .flat_map(|(kind, records)| {
        records
            .iter()
            .enumerate()
            .map(move |(slot, &record)| marker(kind, slot, record))
    })
    .collect::<Vec<_>>();
    let operand = |tag: u16, slot| FeatureInputOperand {
        kind: FeatureInputOperandKind::Native(NativeOperandTag::try_from(tag).unwrap()),
        entity_index: slot,
        offset: 0,
        reference_ref: "reference".into(),
        entity_ref: None,
    };
    let operands = [operand(LINE_TAG, 1), operand(ARC_TAG, 0)];
    let named = |handles: &LaneHandles| {
        resolve_scalar_operand_markers(&markers, &operands, handles)
            .into_iter()
            .map(|marker| marker.map(SketchInputEntity::id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        named(&LaneHandles::new(&lane.payload)),
        [Some("LineOrCircle-1"), Some("Arc-0")]
    );
    assert_ne!(
        named(&LaneHandles::default()),
        [Some("LineOrCircle-1"), Some("Arc-0")]
    );
}

/// The fixed reading knows tag `e1 80` as a line tag too, by object index.
#[test]
fn a_line_operand_takes_its_slot_where_the_fixed_reading_agrees_on_the_array() {
    use crate::records::{FeatureInputOperand, FeatureInputOperandKind, SketchInputKind};
    use crate::resolved_features::operands::resolve_scalar_operand_markers;

    let (mut lane, _) = chain_and_arc_with(0x80e1);
    let unplaced = lane_tables(&lane.payload)[0].points[6];
    lane.payload[unplaced + 64..unplaced + 66].copy_from_slice(&[0x12, 0x00]);
    let sketch = &lane_tables(&lane.payload)[0];
    let markers = sketch
        .lines
        .iter()
        .zip(1u32..)
        .map(|(&record, index)| {
            SketchInputEntity::new(
                format!("line-{}", index - 1),
                "lane",
                index,
                u64::try_from(record).unwrap(),
                SketchInputKind::LineOrCircle,
            )
            .with_test_identity(Some(index), None)
        })
        .collect::<Vec<_>>();
    let named = |slot| {
        let operand = FeatureInputOperand {
            kind: FeatureInputOperandKind::E1,
            entity_index: slot,
            offset: 0,
            reference_ref: "reference".into(),
            entity_ref: None,
        };
        resolve_scalar_operand_markers(&markers, &[operand], &LaneHandles::new(&lane.payload))[0]
            .map(SketchInputEntity::id)
    };
    assert_eq!(named(1), Some("line-1"));
    assert_eq!(named(3), None);
}

mod projection {
    use super::*;
    use crate::design_read::sketches::SketchGeometry;
    use crate::records::SketchInputKind;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    use cadmpeg_test_support::ids::mint;

    const LANE: &str = "sldprt:feature-input:resolved-features#7";
    const FEATURE: &str = "feature";

    struct Fixture {
        lane: FeatureInputLane,
        sketch: SketchId,
        entities: Vec<SketchEntity>,
        rows: [usize; 4],
    }

    fn entity(
        id: &str,
        sketch: &SketchId,
        definition: SketchGeometryDefinition,
        marker: &str,
    ) -> SketchEntity {
        let geometry = SketchGeometry::try_from(definition).expect("geometry");
        let mut entity = SketchEntity::new(
            SketchEntityId::mint(format!("sldprt:model:sketch-entity#test:{id}")).expect("id"),
            sketch.clone(),
            geometry,
        );
        entity.native_ref = Some(marker.to_owned());
        entity
    }

    fn fixture() -> Fixture {
        let (mut lane_bytes, [horizontal, tangent, coincident]) = chain_and_arc();
        let on_line = lane_bytes.row(9, 0, &[(POINT_TAG, 1), (LINE_TAG, 1)]);
        let rows = [horizontal, tangent, coincident, on_line];
        let tables = lane_tables(&lane_bytes.payload);
        let table = &tables[0];
        let sketch = mint::<SketchId>("sldprt:model:sketch#test:1");
        let mut markers = Vec::new();
        let mut entities = Vec::new();
        let marker_id = |offset: usize| format!("sldprt:feature-input:sketch-entity#7:{offset}");
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [30.0, 0.0],
            [20.0, 10.0],
            [20.0, 0.0],
        ];
        for (slot, &offset) in table.points.iter().enumerate() {
            let kind = SketchInputKind::Point;
            let mut marker = SketchInputEntity::new(
                marker_id(offset),
                LANE,
                0,
                u64::try_from(offset).expect("offset fits u64"),
                kind,
            );
            marker.feature_ref = Some(FEATURE.into());
            markers.push(marker);
            let [u, v] = points[slot];
            entities.push(entity(
                &format!("p{slot}"),
                &sketch,
                SketchGeometryDefinition::Point {
                    position: Point2::new(u, v),
                },
                &marker_id(offset),
            ));
        }
        for (slot, &offset) in table.lines.iter().enumerate() {
            let mut marker = SketchInputEntity::new(
                marker_id(offset),
                LANE,
                0,
                u64::try_from(offset).expect("offset fits u64"),
                SketchInputKind::LineOrCircle,
            );
            marker.feature_ref = Some(FEATURE.into());
            markers.push(marker);
            let [a, b] = [points[slot], points[slot + 1]];
            entities.push(entity(
                &format!("l{slot}"),
                &sketch,
                SketchGeometryDefinition::Line {
                    start: Point2::new(a[0], a[1]),
                    end: Point2::new(b[0], b[1]),
                },
                &marker_id(offset),
            ));
        }
        for (slot, &offset) in table.arcs.iter().enumerate() {
            let mut marker = SketchInputEntity::new(
                marker_id(offset),
                LANE,
                0,
                u64::try_from(offset).expect("offset fits u64"),
                SketchInputKind::Arc,
            );
            marker.feature_ref = Some(FEATURE.into());
            markers.push(marker);
            entities.push(entity(
                &format!("a{slot}"),
                &sketch,
                SketchGeometryDefinition::Arc {
                    center: Point2::new(20.0, 0.0),
                    radius: Length::new(10.0).expect("radius"),
                    start_angle: Angle::new(0.0).expect("angle"),
                    end_angle: Angle::new(std::f64::consts::FRAC_PI_2).expect("angle"),
                },
                &marker_id(offset),
            ));
        }
        let lane = FeatureInputLane {
            sketch_entities: markers,
            ..feature_lane(LANE, lane_bytes.payload)
        };
        Fixture {
            lane,
            sketch,
            entities,
            rows,
        }
    }

    fn project(fixture: &Fixture, constraints: &mut Vec<SketchConstraint>) {
        let sketches_by_feature = HashMap::from([(FEATURE, &fixture.sketch)]);
        project_relation_tables(
            constraints,
            &sketches_by_feature,
            &fixture.entities,
            std::slice::from_ref(&fixture.lane),
        );
    }

    fn by_row(constraints: &[SketchConstraint], offset: usize) -> &SketchConstraint {
        let id = row_id("7", offset);
        constraints
            .iter()
            .find(|constraint| constraint.id.as_str() == id)
            .expect("row projected")
    }

    /// The stream of another configuration repeats the rows of a sketch that the design draws once.
    #[test]
    fn a_repeated_table_adds_only_the_rows_that_the_drawn_one_does_not_hold() {
        let fixture = fixture();
        let other = "sldprt:feature-input:resolved-features#other";
        let mut repeat = fixture.lane.clone();
        repeat.id = other.into();
        for marker in &mut repeat.sketch_entities {
            let mut renamed = SketchInputEntity::new(
                format!("other:{}", marker.offset()),
                other,
                0,
                marker.offset(),
                SketchInputKind::Point,
            );
            renamed.feature_ref.clone_from(&marker.feature_ref);
            *marker = renamed;
        }
        let project = |lanes: &[FeatureInputLane]| {
            let sketches = HashMap::from([(FEATURE, &fixture.sketch)]);
            let mut constraints = Vec::new();
            project_relation_tables(&mut constraints, &sketches, &fixture.entities, lanes);
            let ids = constraints.into_iter().map(|constraint| constraint.id);
            ids.collect::<Vec<_>>()
        };
        let alone = project(std::slice::from_ref(&fixture.lane));
        assert!(!alone.is_empty());
        let lanes = [fixture.lane.clone(), repeat.clone()];
        assert_eq!(project(&lanes), alone);
        // The projection of the other stream alone gives its rows, which that of all streams names.
        let sketches = HashMap::from([(FEATURE, &fixture.sketch)]);
        let read = crate::resolved_features::relation_table::project_relation_tables_with_cache(
            crate::resolved_features::lane_cache::CachedLaneContext::default(),
            &mut Vec::new(),
            &sketches,
            &fixture.entities,
            &lanes,
        );
        let mut other_rows = Vec::new();
        project_relation_tables(&mut other_rows, &sketches, &fixture.entities, &lanes[1..]);
        assert_eq!(other_rows.len(), alone.len());
        assert!(other_rows.iter().all(|row| read.repeats(row)));
        let mut payload = repeat.native_payload.to_vec();
        payload[fixture.rows[0]] = 5;
        repeat.native_payload = payload.into();
        let changed = project(&[fixture.lane.clone(), repeat]);
        assert_eq!(changed.len(), alone.len() + 1);
    }

    #[test]
    fn a_flag_zero_row_types_and_a_flag_one_row_or_a_row_the_geometry_breaks_stays_native() {
        let fixture = fixture();
        let mut constraints = Vec::new();
        project(&fixture, &mut constraints);
        let [horizontal, tangent, coincident, on_line] = fixture.rows;
        assert!(matches!(
            by_row(&constraints, on_line).definition.kind(),
            SketchConstraintDefinitionInput::PointOnObject {
                point: SketchLocus::End(_) | SketchLocus::Start(_),
                ..
            }
        ));
        assert!(matches!(
            by_row(&constraints, horizontal).definition.kind(),
            SketchConstraintDefinitionInput::Horizontal { .. }
        ));
        assert!(matches!(
            by_row(&constraints, tangent).definition.kind(),
            SketchConstraintDefinitionInput::Native {
                native_flags: Some(1),
                ..
            }
        ));
        assert!(matches!(
            by_row(&constraints, coincident).definition.kind(),
            SketchConstraintDefinitionInput::Native { .. }
        ));
    }

    /// The definition of the tangency row of the fixture with flag `0`, code `code` and the lines
    /// `cells`, or its own operands where there are none.
    fn recoded(
        fixture: &mut Fixture,
        code: u32,
        cells: Option<[u16; 2]>,
    ) -> SketchConstraintDefinitionInput {
        let [_, tangent, ..] = fixture.rows;
        let mut payload = fixture.lane.native_payload.to_vec();
        payload[tangent..tangent + 4].copy_from_slice(&code.to_le_bytes());
        payload[tangent + 6..tangent + 8].copy_from_slice(&[0, 0]);
        for (cell, slot) in cells.into_iter().flatten().enumerate() {
            let at = tangent + 14 + 12 * cell;
            payload[at..at + 2].copy_from_slice(&LINE_TAG.to_le_bytes());
            payload[at + 2..at + 4].copy_from_slice(&slot.to_le_bytes());
        }
        fixture.lane.native_payload = payload.into();
        let mut constraints = Vec::new();
        project(fixture, &mut constraints);
        by_row(&constraints, tangent).definition.kind().clone()
    }

    /// `docs/formats/sldprt.md`, "relation rows": code `62` is a tangency, and code `56` joins two
    /// pieces of one carrier.
    #[test]
    fn a_tangency_at_an_end_and_two_pieces_of_a_line_are_typed() {
        use SketchConstraintDefinitionInput as Def;
        let mut fixture = fixture();
        let tangent = recoded(&mut fixture, EQUAL_TANGENT, None);
        assert!(matches!(tangent, Def::Tangent { .. }), "{tangent:?}");
        let corner = recoded(&mut fixture, INTERSECTION, Some([0, 1]));
        assert!(matches!(corner, Def::Native { .. }), "{corner:?}");
        let mut lines = fixture.entities.iter_mut();
        let second = lines.find(|entity| entity.id().as_str().ends_with(":l1"));
        let line = SketchGeometryDefinition::Line {
            start: Point2::new(5.0, 0.0),
            end: Point2::new(20.0, 0.0),
        };
        second.unwrap().geometry = SketchGeometry::try_from(line).unwrap();
        let pieces = recoded(&mut fixture, INTERSECTION, Some([0, 1]));
        assert!(matches!(pieces, Def::Collinear { .. }), "{pieces:?}");
    }

    #[test]
    fn a_row_names_a_curve_record_without_a_marker() {
        let mut fixture = fixture();
        let line = fixture
            .entities
            .iter_mut()
            .find(|entity| entity.id().as_str().ends_with(":l0"))
            .expect("the first line");
        let marker = line.native_ref.take().expect("its marker");
        let markers = &mut fixture.lane.sketch_entities;
        let at = markers.iter().position(|record| record.id() == marker);
        let marker = markers.remove(at.expect("the marker of the line"));
        line.list_record = Some(crate::design_read::sketches::ListRecord {
            lane: "7".into(),
            offset: usize::try_from(marker.offset()).expect("offset"),
        });
        let line = line.id().clone();
        let mut constraints = Vec::new();
        project(&fixture, &mut constraints);
        assert_eq!(
            by_row(&constraints, fixture.rows[0]).definition.kind(),
            &SketchConstraintDefinitionInput::Horizontal { entity: line }
        );
    }

    #[test]
    fn an_entity_of_another_sketch_leaves_the_row_native() {
        let mut fixture = fixture();
        let other = mint::<SketchId>("sldprt:model:sketch#test:2");
        for entity in &mut fixture.entities {
            if entity.id().as_str().ends_with(":l0") {
                entity.sketch = other.clone();
            }
        }
        let mut constraints = Vec::new();
        project(&fixture, &mut constraints);
        assert!(matches!(
            by_row(&constraints, fixture.rows[0]).definition.kind(),
            SketchConstraintDefinitionInput::Native { .. }
        ));
    }

    #[test]
    fn two_sketches_with_equal_marker_counts_leave_the_choice_to_the_bound_sketch() {
        let mut fixture = fixture();
        for marker in &mut fixture.lane.sketch_entities {
            if matches!(marker.kind(), SketchInputKind::Arc) {
                marker.feature_ref = None;
            }
        }
        let other = mint::<SketchId>("sldprt:model:sketch#test:2");
        for entity in &mut fixture.entities {
            if (0..5).any(|slot| entity.id().as_str().ends_with(&format!(":p{slot}"))) {
                entity.sketch = other.clone();
            }
        }
        let mut constraints = Vec::new();
        project(&fixture, &mut constraints);
        let horizontal = by_row(&constraints, fixture.rows[0]);
        assert_eq!(horizontal.sketch, fixture.sketch);
        assert!(matches!(
            horizontal.definition.kind(),
            SketchConstraintDefinitionInput::Horizontal { .. }
        ));
    }
}

#[test]
fn the_class_of_a_handle_tag_gives_the_array_ahead_of_the_votes() {
    let operand = |tag| RowOperand { tag, slot: 0 };
    let tag = HandleTag::Class(LINE_TAG);
    let votes = HashMap::from([(tag.clone(), ArrayKind::Arc)]);
    let class = |name: &str| HashMap::from([(LINE_TAG & !CLASS_TAG_BIT, name.to_owned())]);
    let kind = |classes: Option<&HashMap<u16, String>>| {
        operand_kind(&operand(tag.clone()), &votes, classes)
    };
    assert_eq!(kind(None), Some(ArrayKind::Arc));
    assert_eq!(kind(Some(&class(LINE_HANDLE))), Some(ArrayKind::Line));
    assert_eq!(kind(Some(&class("sgTextHandle"))), None);
}

#[test]
fn handle_cells_stop_at_max_operands() {
    let mut lane = Lane::default();
    for slot in 0..20 {
        lane.cell(LINE_TAG, slot);
    }
    let (cells, after) = handle_cells(&lane.payload, 0);
    assert_eq!(cells.len(), MAX_OPERANDS);
    assert_eq!(after, MAX_OPERANDS * 12);
}

/// `docs/formats/sldprt.md`, "Sketch objects": a sketch can hold several offset dimensions, and an
/// offset takes the value of the one that the sketch applies.
#[test]
fn an_offset_is_sized_by_the_dimension_that_the_sketch_applies() {
    let words = [16_u16, 0, 2, 0, 0, 0, 0];
    let mut payload = words.map(u16::to_le_bytes).concat();
    let cells = payload.len();
    payload.extend_from_slice(&[0; 32]);
    let operand = |slot| ("sgLineHandle".to_owned(), Some(slot));
    let row = WalkedRow {
        at: 0,
        cells,
        place: Some((2, 7)),
        applied: true,
        index: 0,
        operands: vec![operand(0), operand(1)],
    };
    let offset = |name: &str, applied| WalkedOffset {
        name: name.to_owned(),
        sketch: false,
        applied,
        operand: Some(7),
    };
    let sized = |offsets: &[WalkedOffset]| {
        let row = RelationRow::walked(&payload, &row, offsets);
        row.expect("a relation").size
    };
    let (other, own) = (offset("D1", false), offset("D2", true));
    assert_eq!(sized(&[other.clone(), own]), Some("D2".to_owned()));
    assert_eq!(sized(&[other]), None);
}

#[test]
fn a_point_can_halve_an_arc() {
    let operand = |kind, name: &str| {
        let entity = mint::<SketchEntityId>(&format!("synthetic:test:id#{name}"));
        Resolved {
            kind: Some(kind),
            tag: HandleTag::Declared(String::new()),
            slot: 0,
            record: None,
            marker: None,
            locus: Some(SketchLocus::Entity(entity.clone())),
            entity: Some(entity),
        }
    };
    let midpoint = Some(SketchConstraintDefinitionInput::Midpoint {
        point: SketchLocus::Entity(mint("synthetic:test:id#point")),
        entity: mint("synthetic:test:id#curve"),
    });
    for kind in [ArrayKind::Line, ArrayKind::Arc] {
        let operands = [operand(ArrayKind::Point, "point"), operand(kind, "curve")];
        assert_eq!(typed_definition(12, &operands), midpoint);
        let [point, curve] = operands;
        assert_eq!(typed_definition(12, &[curve, point]), midpoint);
    }
}

/// `docs/formats/sldprt.md`, "relation rows": a point concentric with a curve of the sketch stands on
/// the center of the curve. A curve outside the sketch keeps the code of the row.
#[test]
fn a_point_concentric_with_a_curve_outside_the_sketch_keeps_the_code() {
    const RECORD: usize = 40;
    let own = |name: &str| mint::<SketchEntityId>(&format!("synthetic:test:id#{name}"));
    let operand = |kind, name: Option<&str>| Resolved {
        kind: Some(kind),
        tag: HandleTag::Declared(String::new()),
        slot: 0,
        record: Some(RECORD),
        marker: None,
        locus: name.map(|name| SketchLocus::Entity(own(name))),
        entity: name.map(own),
    };
    let row = RelationRow {
        offset: 0,
        code: CONCENTRIC,
        flag: 0,
        operands: Vec::new(),
        size: None,
    };
    let outside = |record| (record == RECORD).then_some(RowPlace::Outside(None));
    let read = |operands: [Resolved<'_>; 2]| row_relation(&row, &operands, |_| true, outside);
    let point = (
        ArrayKind::Point,
        RowPlace::Own(SketchLocus::Entity(own("point"))),
    );
    for kind in [ArrayKind::Arc, ArrayKind::Ellipse] {
        let relation = |code, curve| RowRelation {
            code,
            operands: vec![point.clone(), curve],
            size: None,
        };
        let center = RowPlace::Own(SketchLocus::Center(own("curve")));
        assert_eq!(
            read([
                operand(ArrayKind::Point, Some("point")),
                operand(kind, Some("curve"))
            ]),
            Some(relation(COINCIDENT, (ArrayKind::Point, center)))
        );
        assert_eq!(
            read([
                operand(ArrayKind::Point, Some("point")),
                operand(kind, None)
            ]),
            Some(relation(CONCENTRIC, (kind, RowPlace::Outside(None))))
        );
    }
}

/// `docs/formats/sldprt.md`, "relation rows": two splines are symmetric where a line maps the
/// control points of one onto those of the other.
#[test]
fn two_splines_are_symmetric_where_their_poles_mirror() {
    use crate::design_read::sketches::SketchGeometry;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let sketch = mint::<SketchId>("sldprt:model:sketch#test");
    let id =
        |name: &str| mint::<SketchEntityId>(&format!("sldprt:model:sketch-entity#test:{name}"));
    let spline = |name: &str, poles: [[f64; 2]; 3]| {
        let points = poles.map(|[u, v]| Point2::new(u, v)).to_vec();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let poles = PcurveNurbsPoles::Polynomial { points };
        let curve = PcurveNurbs::new(2, knots, poles, false).unwrap();
        SketchEntity::new(id(name), sketch.clone(), SketchGeometry::nurbs(curve))
    };
    let axis = SketchGeometryDefinition::Line {
        start: Point2::new(0.0, -1.0),
        end: Point2::new(0.0, 4.0),
    };
    let entities = [
        spline("one", [[1.0, 0.0], [2.0, 1.0], [4.0, 3.0]]),
        spline("image", [[-1.0, 0.0], [-2.0, 1.0], [-4.0, 3.0]]),
        spline("other", [[-1.0, 0.0], [-2.0, 1.5], [-4.0, 3.0]]),
        SketchEntity::new(
            id("axis"),
            sketch.clone(),
            SketchGeometry::try_from(axis).unwrap(),
        ),
    ];
    let entities = entities.iter().map(|entity| (entity.id(), entity));
    let entities = entities.collect::<HashMap<_, _>>();
    let symmetric = |second: &str| {
        let definition = SketchConstraintDefinitionInput::Symmetric {
            first: SketchLocus::Entity(id("one")),
            second: SketchLocus::Entity(id(second)),
            axis: id("axis"),
        };
        holds(&definition, &entities)
    };
    assert!(symmetric("image"));
    assert!(!symmetric("other"));
}

/// The class map of a lane holds no wide class tag, and the walk reads the class of its object.
#[test]
fn a_wide_handle_tag_takes_the_class_that_the_walk_reads() {
    let mut payload = Vec::new();
    push_fields(&mut payload, "u32:32 u32:2");
    let cells = payload.len();
    push_fields(&mut payload, "u16:32767 u32:2147523631 u16:4 i32:-1 u32:0");
    let row = WalkedRow {
        at: 0,
        cells,
        place: None,
        applied: true,
        index: 0,
        operands: vec![("sgSplineHandle".to_owned(), Some(4))],
    };
    let row = RelationRow::walked(&payload, &row, &[]).unwrap();
    let [operand] = &row.operands[..] else {
        panic!("one operand");
    };
    let kind = operand_kind(operand, &HashMap::new(), None);
    assert_eq!((kind, operand.slot), (Some(ArrayKind::Spline), 4));
}

#[test]
fn the_instances_of_the_taken_dimensions_lie_in_their_objects() {
    let dimension = |at: usize, name: &str, slot: u16| WalkedDimension {
        at,
        end: at + 100,
        class: "sgCircleDim".into(),
        name: name.into(),
        value: None,
        measure: Some(15),
        applied: true,
        operands: vec![("sgArcHandle".into(), Some(slot))],
        sides: None,
        direction: None,
    };
    let instance = |offset: u64| crate::records::FeatureInputRelationInstance {
        id: format!("instance#{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        family: crate::classification::FeatureInputRelationFamily::CircleDiameter,
        class_ref: "class".into(),
        feature_ref: "feature".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .expect("scalars"),
        operands: Vec::new(),
    };
    let mut lane = feature_lane("other", Vec::new());
    lane.relation_instances = [40, 160, 260, 300].map(instance).to_vec();
    let drawn = [dimension(900, "D1", 0), dimension(1000, "D2", 1)];
    let drawn = drawn.iter().map(dimension_key).collect::<HashSet<_>>();
    // The first two repeat a drawn dimension; the third names another arc.
    let other = [
        dimension(0, "D1", 0),
        dimension(100, "D2", 1),
        dimension(200, "D2", 2),
    ];
    let repeated = instances_within(&lane, &other, |one| drawn.contains(&dimension_key(one)));
    assert_eq!(
        repeated.collect::<Vec<_>>(),
        ["instance#40", "instance#160"]
    );
}

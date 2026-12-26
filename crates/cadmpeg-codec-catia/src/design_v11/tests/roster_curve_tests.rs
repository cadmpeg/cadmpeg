// SPDX-License-Identifier: Apache-2.0
//! Compact sketch curves that the roster selects (`catia.md` §7.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, Derivation, DerivationMode, EntityDefinition, EntityForm, Operand, Planar,
    PlanarCurve, SketchEntity, SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::EditableDecodeResult;

use super::{
    design_findings, entity, field_packet, has_loss, member_field, point_packet, roster_field,
    solver, with_data_bloc, SOLVER,
};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    early_named_stream, escaped, named_part, part, part_records, stream_with_catalog_values,
    NamedEntity, Property, Stored, ValuedEntity, CATALOG, CURRENT_FEATURE, FTR_LIST,
    REFERENCE_PLANES, SKETCH,
};

const FIRST_CLASS: u8 = 0x45;

fn valued(entity_id: u32, class: u8, payload: Vec<u8>, packet: Vec<u8>) -> ValuedEntity {
    ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x08, FIRST_CLASS + class, FIRST_CLASS + class],
        payload,
        value: field_packet(packet),
        suffix: Vec::new(),
    }
}

fn spline_packet(bound0: f64, bound1: f64) -> Vec<u8> {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x84, 0x81];
    for bound in [bound0, bound1] {
        bytes.push(0xe6);
        bytes.extend_from_slice(&bound.to_le_bytes());
    }
    bytes.extend([0xe7, 0xfe]);
    bytes
}

fn decode_roster(
    classes: &[&str],
    members: Vec<ValuedEntity>,
    roster: Vec<u8>,
) -> EditableDecodeResult {
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Sketch"]);
    catalog.extend(classes);
    catalog.push("SolveManager");
    let catalog = with_data_bloc(catalog);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
            suffix: Vec::new(),
        })
        .collect::<Vec<_>>();
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = roster;
    records[4] = solver(FIRST_CLASS + u8::try_from(classes.len()).expect("class tag"));
    records.extend(members);
    super::decode(
        outer_container_catpart(&stream_with_catalog_values(&records, &catalog)).0,
        &DecodeOptions::default(),
    )
}

fn sketch_entities(result: &EditableDecodeResult) -> Vec<SketchEntity<Planar>> {
    let ir = result.ir();
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    ir.design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .cloned()
        .collect()
}

fn point_at(entity: &SketchEntity<Planar>) -> Option<[f64; 2]> {
    match &entity.definition {
        EntityDefinition::Free(PlanarCurve::Point(point)) => Some([point.get().u, point.get().v]),
        _ => None,
    }
}

/// A compact token `81..D0` holds the identity `lead − 81` (§7.3).
#[test]
fn a_compact_roster_reference_selects_the_stored_entity() {
    let result = decode_roster(
        &["2DPoint"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 2.0)),
            valued(9, 0, vec![0xfe], point_packet(3.0, 4.0)),
        ],
        roster_field(&[8]),
    );
    let entities = sketch_entities(&result);
    assert_eq!(
        entities.iter().map(point_at).collect::<Vec<_>>(),
        [Some([1.0, 2.0])]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// An escaped reference stores the entity identity, also at the largest
/// value that a paged atom holds (§7.3).
#[test]
fn an_escaped_roster_reference_selects_the_stored_entity() {
    let mut roster = vec![FTR_LIST, 0x83, 0x81, 0x81 + SOLVER, 0x81, 0x80];
    roster.extend(5120_u32.to_le_bytes());
    roster.extend([0x81, 0xfe]);
    let result = decode_roster(
        &["2DPoint"],
        vec![
            valued(5119, 0, vec![0xfe], point_packet(1.0, 2.0)),
            valued(5120, 0, vec![0xfe], point_packet(3.0, 4.0)),
        ],
        roster,
    );
    let entities = sketch_entities(&result);
    assert_eq!(
        entities.iter().map(point_at).collect::<Vec<_>>(),
        [Some([3.0, 4.0])]
    );
}

/// The value of the field after the roster is no member (§7.3).
#[test]
fn the_field_after_the_roster_adds_no_member() {
    let mut roster = roster_field(&[8]);
    roster.pop();
    roster.extend([CURRENT_FEATURE, 0x8a, 0xfe]);
    let result = decode_roster(
        &["2DPoint"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 2.0)),
            valued(9, 0, vec![0xfe], point_packet(3.0, 4.0)),
        ],
        roster,
    );
    let entities = sketch_entities(&result);
    assert_eq!(
        entities.iter().map(point_at).collect::<Vec<_>>(),
        [Some([1.0, 2.0])]
    );
}

/// The members of another list field are no roster members (§7.3).
#[test]
fn a_list_before_the_roster_adds_no_member() {
    let mut payload = vec![REFERENCE_PLANES, 0x82, 0x81, 0x8a, 0x81];
    payload.extend(roster_field(&[8]));
    let result = decode_roster(
        &["2DPoint"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 2.0)),
            valued(9, 0, vec![0xfe], point_packet(3.0, 4.0)),
        ],
        payload,
    );
    let entities = sketch_entities(&result);
    assert_eq!(
        entities.iter().map(point_at).collect::<Vec<_>>(),
        [Some([1.0, 2.0])]
    );
}

/// A member can have a persistent identity and the prefix `05` (§7.3.2). The
/// members after it stay in the roster.
#[test]
fn roster_members_have_persistent_identities_and_prefixes() {
    let mut roster = vec![FTR_LIST, 0x84, 0x81, 0x81 + SOLVER, 0xd1, 0x90, 0x05, 0x89];
    roster.extend(escaped(0x2000));
    roster.extend([0x8a, 0x81, 0xfe]);
    let result = decode_roster(
        &["2DPoint"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 2.0)),
            valued(9, 0, vec![0xfe], point_packet(3.0, 4.0)),
        ],
        roster,
    );
    assert_eq!(
        sketch_entities(&result)
            .iter()
            .map(point_at)
            .collect::<Vec<_>>(),
        [Some([1.0, 2.0]), Some([3.0, 4.0])]
    );
}

fn repeated_field(first: &[u8], entity: u8, count: u32) -> Vec<u8> {
    let members = u32::try_from(first.len() / 2).expect("fixture count") + count;
    let mut field = vec![FTR_LIST];
    field.extend(escaped(members));
    field.push(0x81);
    field.extend(first);
    field.extend([0x81 + entity, 0x81].repeat(usize::try_from(count).expect("fixture count")));
    field.push(0xfe);
    field
}

#[test]
fn a_repeated_spline_is_one_roster_member() {
    let count = 1 << 15;
    let result = decode_roster(
        &["2DCstPoint", "2DSplineCurve"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 1.0)),
            valued(9, 1, repeated_field(&[], 8, count), spline_packet(0.0, 7.0)),
        ],
        repeated_field(&[0x81 + SOLVER, 0x81], 9, count),
    );
    assert_eq!(
        sketch_entities(&result)
            .iter()
            .map(point_at)
            .collect::<Vec<_>>(),
        [Some([1.0, 1.0])]
    );
}

fn decode_spline(bound0: f64, bound1: f64) -> EditableDecodeResult {
    decode_roster(
        &["2DCstPoint", "2DSplineCurve"],
        vec![
            valued(8, 0, vec![0xfe], point_packet(1.0, 1.0)),
            valued(9, 0, vec![0xfe], point_packet(4.0, 5.0)),
            valued(10, 0, vec![0xfe], point_packet(4.0, 7.0)),
            valued(
                11,
                1,
                member_field(&[8, 9, 10]),
                spline_packet(bound0, bound1),
            ),
        ],
        roster_field(&[8, 11]),
    )
}

/// A spline whose bounds span the chord length of its control points states
/// them as its ordered fit points, and no curve (§7.3).
#[test]
fn a_spline_transfers_through_its_control_points() {
    let result = decode_spline(0.0, 7.0);
    let entities = sketch_entities(&result);
    let spline = entities
        .iter()
        .find(|entity| {
            matches!(
                &entity.definition,
                EntityDefinition::Defined { form, solved: None }
                    if matches!(&**form, EntityForm::Native(name) if name.as_str() == "catia:2DSplineCurve")
            )
        })
        .expect("the spline");
    let mut fits = entities
        .iter()
        .filter_map(|entity| {
            let [role] = entity.roles.as_slice() else {
                return None;
            };
            let DefiningRole::Fit(index) = role.role else {
                return None;
            };
            (role.of == spline.id).then_some((index, point_at(entity)?))
        })
        .collect::<Vec<_>>();
    fits.sort_by_key(|(index, _)| *index);
    assert_eq!(fits, [(0, [1.0, 1.0]), (1, [4.0, 5.0]), (2, [4.0, 7.0])]);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSketchSplineConditionsUnread,
        spline.id.as_str()
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// A spline that ends inside its control points stays native, and the
/// points transfer (§7.3).
#[test]
fn a_trimmed_spline_stays_native() {
    let result = decode_spline(2.0, 7.0);
    let entities = sketch_entities(&result);
    assert_eq!(entities.len(), 3);
    assert!(entities
        .iter()
        .all(|entity| point_at(entity).is_some() && entity.roles.is_empty()));
}

/// Another property with as many reals, and a slot that selects an entry, do
/// not change the curve of `DataBloc` (§7.3.3).
#[test]
fn an_element_has_the_scalars_of_its_property() {
    let mut other = point_packet(7.0, 8.0);
    other[3] = 0x36;
    let mut packet = point_packet(1.0, 2.0);
    *packet.last_mut().expect("a slot") = 0x36;
    let mut point = valued(8, 0, vec![0xfe], packet);
    point.value.splice(0..0, [vec![0x35, 0x81], other].concat());
    let result = decode_roster(&["2DPoint"], vec![point], roster_field(&[8]));
    assert_eq!(
        sketch_entities(&result)
            .iter()
            .map(point_at)
            .collect::<Vec<_>>(),
        [Some([1.0, 2.0])]
    );
}

fn support(entity_id: u8, axes: [&'static str; 3]) -> Vec<NamedEntity> {
    let frame = vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 3.0, 4.0, 5.0];
    let mut records = vec![NamedEntity::new(entity_id, "SketchSupport")
        .one("GenerElts", 4)
        .list("_FtrList", &[14, 15, 16])
        .property("DataBloc", Property::Reals(frame))];
    records.extend(
        (14..)
            .zip(axes)
            .map(|(id, axis)| NamedEntity::new(id, axis)),
    );
    records
}

fn reals(entity: NamedEntity, values: &[f64]) -> NamedEntity {
    entity.property("DataBloc", Property::Reals(values.to_vec()))
}

/// A catalog that opens with `catalogManager` names a sketch and its elements
/// without `PRT` and `2D` (`catia.md` §7.3).
#[test]
fn an_early_sketch_has_its_frame_and_its_elements() {
    let decode = |roster: &[u8], support_class: Option<&'static str>| {
        let mut sketch = NamedEntity::new(5, "Sketch").list("_FtrList", roster);
        if support_class.is_some() {
            sketch = sketch.one("AbsoluteAxis", 6);
        }
        let mut records = vec![
            sketch,
            NamedEntity::new(7, "SolveManager"),
            reals(NamedEntity::new(8, "Point"), &[1.0, 2.0]),
            reals(
                NamedEntity::new(9, "Line"),
                &[1.0, 2.0, 0.0, 1.0, 0.0, 6.0, 1.0],
            ),
            NamedEntity::new(10, "Datum"),
        ];
        let mut support = support(6, ["Origin", "HDirection", "VDirection"]);
        support[0].class = support_class.unwrap_or("SketchSupport");
        records.extend(support);
        let stream = early_named_stream(&part_records(&[5], records));
        super::decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        )
    };
    let unread = |result: &EditableDecodeResult| {
        let code = CatiaLossCode::DesignSketchEntitiesUnread.note("").code;
        result.report().losses.iter().any(|loss| loss.code == code)
    };
    for class in ["SketchSupport", "AbsoluteAxis"] {
        let result = decode(&[6, 7, 8, 9], Some(class));
        let entities = sketch_entities(&result);
        let [point, line] = entities.as_slice() else {
            panic!("two elements: {entities:?}");
        };
        assert_eq!(point_at(point), Some([1.0, 2.0]));
        let EntityDefinition::Free(PlanarCurve::Line { start, end }) = &line.definition else {
            panic!("a line: {line:?}");
        };
        assert_eq!(
            [start.get().u, start.get().v, end.get().u, end.get().v],
            [1.0, 2.0, 1.0, 8.0]
        );
        let SketchPlane::Placed(plane) = &result.ir().design.sketches[0].plane else {
            panic!("a placed sketch");
        };
        let origin = plane.resolved.as_ref().expect("a frame").origin.get();
        assert_eq!([origin.x, origin.y, origin.z], [3.0, 4.0, 5.0]);
        assert!(!unread(&result));
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }

    assert!(unread(&decode(&[6, 7, 8, 9, 10], Some("SketchSupport"))));
    assert!(decode(&[6, 7, 8, 9], None).ir().design.sketches.is_empty());
}

fn decode_set(
    class: &'static str,
    source: Option<u8>,
    element: NamedEntity,
) -> EditableDecodeResult {
    let mut set = NamedEntity::new(7, class).list("_FtrList", &[8]);
    if let Some(source) = source {
        set = set.one("ImportedGeometry", source);
    }
    let mut records = vec![
        NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .list("_FtrList", &[6, 7]),
        set,
        element,
    ];
    records.extend(support(
        6,
        ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
    ));
    super::decode(
        outer_container_catpart(&named_part(&[5], records)).0,
        &DecodeOptions::default(),
    )
}

fn derived(entity: &SketchEntity<Planar>) -> (&Derivation, Option<&PlanarCurve>) {
    let EntityDefinition::Defined { form, solved } = &entity.definition else {
        panic!("a defined entity: {entity:?}");
    };
    let EntityForm::Derived(derivation) = &**form else {
        panic!("a derived entity: {form:?}");
    };
    (derivation, solved.as_ref())
}

/// `DataType` names the curve of `DataBloc`, and the set names the source and
/// the operation (`catia.md` §7.3).
#[test]
fn a_projected_element_has_its_source_and_its_curve() {
    let line = [0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0];
    let element = || {
        reals(NamedEntity::new(8, "R7Imported3DGeometry"), &line)
            .property("DataType", Property::Integer(2))
    };
    for (class, mode, loses) in [
        ("R7ProjectedGeometrySet", DerivationMode::Project, false),
        ("IntersectedGeomSet", DerivationMode::Intersect, false),
        ("R6SilhouetteGeometrySet", DerivationMode::Silhouette, false),
        ("SilhouetteGeomSet", DerivationMode::Silhouette, false),
        (
            "OffsetGeometrySet",
            DerivationMode::Native(cadmpeg_core::nonblank_literal!("catia:OffsetGeometrySet")),
            true,
        ),
    ] {
        let marked = element().property("MngFlgs", Property::Octets(vec![2, 0, 0, 0]));
        let result = decode_set(class, Some(4), marked);
        let entities = sketch_entities(&result);
        let [entity] = entities.as_slice() else {
            panic!("one element: {entities:?}");
        };
        let (derivation, curve) = derived(entity);
        assert_eq!((&derivation.mode, derivation.piece), (&mode, None));
        let Picks::Named(picks) = &derivation.source.picks else {
            panic!("a source: {derivation:?}");
        };
        assert!(matches!(
            picks.as_slice()[0].target,
            PickTarget::Datum { .. } | PickTarget::Principal { .. }
        ));
        assert!(matches!(curve, Some(PlanarCurve::Line { .. })));
        assert_eq!(entity.construction, Some(true));
        assert_eq!(
            has_loss(
                &result,
                CatiaLossCode::DesignSketchEntitiesUnread,
                entity.sketch.as_str()
            ),
            loses,
            "{class}"
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }

    let result = decode_set("R7ProjectedGeometrySet", None, element());
    let entities = sketch_entities(&result);
    assert_eq!(derived(&entities[0]).0.source.picks, Picks::Unread);
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn a_projected_element_without_a_curve_keeps_its_source() {
    let element = || {
        reals(
            NamedEntity::new(8, "R7Imported3DGeometry"),
            &[0.0, 0.0, 1.0],
        )
        .property("DataType", Property::Integer(24))
    };
    for (source, count) in [(Some(4), 1), (None, 0)] {
        let result = decode_set("R7ProjectedGeometrySet", source, element());
        let entities = sketch_entities(&result);
        assert_eq!(entities.len(), count);
        for entity in &entities {
            assert!(derived(entity).1.is_none());
            assert_eq!(entity.construction, None);
        }
        let sketch = &result.ir().design.sketches[0];
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignSketchEntitiesUnread,
            sketch.id.as_str()
        ));
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }
}

/// A constraint can relate a projected element whose curve has no reading. It
/// stays native where the element itself is not stated.
#[test]
fn a_constraint_relates_a_projected_element_without_a_curve() {
    for (kind, operands, source, transfers) in [
        (34, &[9, 8][..], Some(4), true),
        (32, &[8], Some(4), true),
        (34, &[9, 8], None, false),
        (32, &[8], None, false),
        // A distance needs the curve.
        (33, &[9, 8], Some(4), false),
    ] {
        let mut set = NamedEntity::new(7, "R7ProjectedGeometrySet").list("_FtrList", &[8]);
        if let Some(source) = source {
            set = set.one("ImportedGeometry", source);
        }
        let mut constraint = NamedEntity::new(10, "ConstraintDYS")
            .linked("ftype", kind)
            .list("elts", operands);
        if kind == 33 {
            constraint = constraint.list("values", &[11]);
        }
        let mut records = vec![
            NamedEntity::new(5, "PRTSketch")
                .named("Sketch")
                .one("AbsoluteAxis", 6)
                .list("_FtrList", &[6, 7, 9, 10]),
            set,
            reals(
                NamedEntity::new(8, "R7Imported3DGeometry"),
                &[0.0, 0.0, 1.0],
            )
            .property("DataType", Property::Integer(24)),
            reals(NamedEntity::new(9, "2DPoint"), &[0.0, 0.0]),
            constraint,
            NamedEntity::new(11, "LENGTH").stores(Stored::Real(1.0)),
        ];
        records.extend(support(
            6,
            ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
        ));
        let result = super::decode(
            outer_container_catpart(&named_part(&[5], records)).0,
            &DecodeOptions::default(),
        );
        let design = &result.ir().design;
        let relations = design.sketch_constraints.iter().map(|it| &it.relation);
        let related = relations
            .map(|relation| match relation {
                SketchRelation::Coincident { b, .. } => b,
                SketchRelation::Fixed { of } => of,
                other => panic!("a coincidence or a fixed element: {other:?}"),
            })
            .collect::<Vec<_>>();
        let projected = sketch_entities(&result)
            .into_iter()
            .filter(|it| matches!(it.definition, EntityDefinition::Defined { .. }))
            .map(|it| Operand::Entity(it.id))
            .collect::<Vec<_>>();
        assert_eq!(projected.len(), usize::from(source.is_some()));
        let expected = if transfers {
            projected.iter().collect()
        } else {
            Vec::new()
        };
        assert_eq!(related, expected);
        assert_eq!(
            has_loss(
                &result,
                CatiaLossCode::DesignSketchConstraintsUnstated,
                design.sketches[0].id.as_str()
            ),
            !transfers
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }
}

#[test]
fn an_element_of_two_projected_sets_is_stated_once() {
    let line = [0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0];
    let set = |entity_id, class| {
        NamedEntity::new(entity_id, class)
            .one("ImportedGeometry", 4)
            .list("_FtrList", &[8])
    };
    let mut records = vec![
        NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .list("_FtrList", &[6, 7, 9]),
        set(7, "R7ProjectedGeometrySet"),
        reals(NamedEntity::new(8, "R7Imported3DGeometry"), &line)
            .property("DataType", Property::Integer(2)),
        set(9, "R7IntersectedGeometrySet"),
    ];
    records.extend(support(
        6,
        ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
    ));
    let result = super::decode(
        outer_container_catpart(&named_part(&[5], records)).0,
        &DecodeOptions::default(),
    );
    let entities = sketch_entities(&result);
    let [entity] = entities.as_slice() else {
        panic!("one element: {entities:?}");
    };
    assert_eq!(derived(entity).0.mode, DerivationMode::Project);
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn curve_endpoints_and_centers_assign_defining_roles() {
    let mut records = vec![
        NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .list("_FtrList", &[6, 7, 8, 9, 10, 11, 12, 13]),
        reals(NamedEntity::new(7, "2DPoint"), &[0.0, 0.0]),
        reals(NamedEntity::new(8, "2DPoint"), &[4.0, 0.0]),
        reals(
            NamedEntity::new(9, "2DLine"),
            &[0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0],
        )
        .one("StartPoint", 7)
        .one("EndPoint", 8),
        reals(
            NamedEntity::new(10, "2DCircle"),
            &[4.0, 0.0, 0.0, 2.0, 0.0, std::f64::consts::TAU, 1.0],
        )
        .one("Center", 8),
        reals(
            NamedEntity::new(11, "2DEllipse"),
            &[0.0, 0.0, 0.0, 3.0, 2.0, 0.0, std::f64::consts::TAU, 1.0],
        )
        .one("Center", 7),
        // Origin target (entity 14 from `support`) is a frame principal, not a sketch entity.
        reals(
            NamedEntity::new(12, "2DCircle"),
            &[0.0, 0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU, 1.0],
        )
        .one("Center", 14),
        NamedEntity::new(13, "R7ProjectedGeometrySet")
            .one("ImportedGeometry", 4)
            .list("_FtrList", &[18]),
        reals(
            NamedEntity::new(18, "R7Imported3DGeometry"),
            &[0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0],
        )
        .property("DataType", Property::Integer(2))
        .one("StartPoint", 7)
        .one("EndPoint", 8),
    ];
    records.extend(support(
        6,
        ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
    ));
    let result = super::decode(
        outer_container_catpart(&named_part(&[5], records)).0,
        &DecodeOptions::default(),
    );
    let entities = sketch_entities(&result);
    let free_line = entities
        .iter()
        .find(|item| {
            matches!(
                &item.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
        })
        .expect("free line")
        .id
        .clone();
    let circle_at_end = entities
        .iter()
        .find(|item| {
            matches!(
                &item.definition,
                EntityDefinition::Free(PlanarCurve::Circle { radius, .. })
                    if (radius.get() - 2.0).abs() < 1e-9
            )
        })
        .expect("circle r=2")
        .id
        .clone();
    let circle_at_origin = entities
        .iter()
        .find(|item| {
            matches!(
                &item.definition,
                EntityDefinition::Free(PlanarCurve::Circle { radius, .. })
                    if (radius.get() - 1.0).abs() < 1e-9
            )
        })
        .expect("circle r=1")
        .id
        .clone();
    let ellipse = entities
        .iter()
        .find(|item| {
            matches!(
                &item.definition,
                EntityDefinition::Free(PlanarCurve::Ellipse { .. })
            )
        })
        .expect("ellipse")
        .id
        .clone();
    let derived_line = entities
        .iter()
        .find(|item| matches!(&item.definition, EntityDefinition::Defined { .. }))
        .expect("derived line")
        .id
        .clone();
    let roles_of = |coords: [f64; 2]| {
        entities
            .iter()
            .find(|item| point_at(item) == Some(coords))
            .expect("point")
            .roles
            .iter()
            .map(|role| (role.of.clone(), role.role.clone()))
            .collect::<Vec<_>>()
    };
    let start_roles = roles_of([0.0, 0.0]);
    assert!(start_roles.contains(&(free_line.clone(), DefiningRole::Start)));
    assert!(start_roles.contains(&(ellipse, DefiningRole::Center)));
    assert!(start_roles.contains(&(derived_line.clone(), DefiningRole::Start)));
    let end_roles = roles_of([4.0, 0.0]);
    assert!(end_roles.contains(&(free_line, DefiningRole::End)));
    assert!(end_roles.contains(&(circle_at_end, DefiningRole::Center)));
    assert!(end_roles.contains(&(derived_line, DefiningRole::End)));
    assert!(
        entities
            .iter()
            .flat_map(|item| &item.roles)
            .all(|role| role.of != circle_at_origin),
        "origin target must assign no role"
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// `CurrentCenterLine` marks a line as a centerline regardless of `MngFlgs`.
#[test]
fn current_center_line_marks_its_line_without_mng_flgs() {
    let mut records = vec![
        NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .one("CurrentCenterLine", 7)
            .list("_FtrList", &[6, 7, 8]),
        reals(
            NamedEntity::new(7, "2DLine"),
            &[0.0, 0.0, 1.0, 0.0, 0.0, 4.0, 1.0],
        ),
        reals(
            NamedEntity::new(8, "2DLine"),
            &[0.0, 1.0, 1.0, 0.0, 0.0, 4.0, 1.0],
        ),
    ];
    records.extend(support(
        6,
        ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
    ));
    let result = super::decode(
        outer_container_catpart(&named_part(&[5], records)).0,
        &DecodeOptions::default(),
    );
    let entities = sketch_entities(&result);
    let flags = |v: f64| {
        let entity = entities
            .iter()
            .find(|item| {
                matches!(
                    &item.definition,
                    EntityDefinition::Free(PlanarCurve::Line { start, .. })
                        if (start.get().v - v).abs() < 1e-9
                )
            })
            .expect("line");
        (entity.construction, entity.centerline)
    };
    assert_eq!(flags(0.0), (Some(true), Some(true)));
    assert_eq!(flags(1.0), (Some(false), Some(false)));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Nonblank `MMAlias` on `PRTSketch` populates the owning sketch feature's name
/// (neutral projection moves `Sketch::name` onto the owner per §6.1); blank or
/// absent values leave the feature name unset (or fall back to the second field).
#[test]
fn sketch_mm_alias_sets_the_sketch_name() {
    let decode_alias = |alias: Option<&'static str>| {
        let mut sketch = NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .list("_FtrList", &[6]);
        if let Some(alias) = alias {
            sketch = sketch.property("MMAlias", Property::Text(alias));
        }
        let mut records = vec![sketch];
        records.extend(support(
            6,
            ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
        ));
        let result = super::decode(
            outer_container_catpart(&named_part(&[5], records)).0,
            &DecodeOptions::default(),
        );
        let sketch = &result.ir().design.sketches[0];
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|f| f.id == sketch.owner)
            .expect("owning sketch feature");
        assert_eq!(sketch.name, None);
        feature.name.clone()
    };
    assert_eq!(
        decode_alias(Some("BaseProfile")),
        Some("BaseProfile".to_owned())
    );
    assert_eq!(decode_alias(Some("   ")), Some("Sketch".to_owned()));
    assert_eq!(decode_alias(None), Some("Sketch".to_owned()));
}

/// A sketch of `curve`, which selects the points 11 and 12 at `positions`, and
/// the roles that each point holds.
fn point_roles(curve: NamedEntity, positions: [[f64; 2]; 2]) -> [Vec<DefiningRole>; 2] {
    let mut records = vec![
        NamedEntity::new(5, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 6)
            .list("_FtrList", &[6, 10, 11, 12]),
        curve,
        reals(NamedEntity::new(11, "2DPoint"), &positions[0]),
        reals(NamedEntity::new(12, "2DPoint"), &positions[1]),
    ];
    records.extend(support(
        6,
        ["2DAxis_Origin", "2DAxis_HDirection", "2DAxis_VDirection"],
    ));
    let result = super::decode(
        outer_container_catpart(&named_part(&[5], records)).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let entities = sketch_entities(&result);
    let curve = &entities[0].id;
    [1, 2].map(|at| {
        let roles = entities[at].roles.iter();
        roles
            .map(|held| {
                assert_eq!(&held.of, curve);
                held.role.clone()
            })
            .collect()
    })
}

/// The points that a curve selects hold the roles of the places where they
/// lie. An arc with sense negative one starts at its second bound.
#[test]
fn the_points_that_a_curve_selects_hold_its_roles() {
    use std::f64::consts::FRAC_PI_2;
    use DefiningRole::{Center, End, Start};

    let ends = |curve: NamedEntity| curve.one("StartPoint", 11).one("EndPoint", 12);
    let line = || {
        reals(
            NamedEntity::new(10, "2DLine"),
            &[1.0, 2.0, 0.0, 1.0, 0.0, 6.0, 1.0],
        )
    };
    let arc = |sense: f64| {
        reals(
            NamedEntity::new(10, "2DCircle"),
            &[0.0, 0.0, 0.0, 2.0, 0.0, FRAC_PI_2, sense],
        )
    };
    let stored = [[1.0, 2.0], [1.0, 8.0]];
    assert_eq!(point_roles(ends(line()), stored), [vec![Start], vec![End]]);
    // The second point lies at no end of the line.
    assert_eq!(
        point_roles(ends(line()), [[1.0, 2.0], [1.0, 8.1]]),
        [vec![Start], vec![]]
    );
    // The origin of the sketch is no element.
    let origin = line().one("StartPoint", 14).one("EndPoint", 12);
    assert_eq!(point_roles(origin, stored), [vec![], vec![End]]);
    let quarter = [[2.0, 0.0], [0.0, 2.0]];
    assert_eq!(
        point_roles(ends(arc(1.0)), quarter),
        [vec![Start], vec![End]]
    );
    assert_eq!(
        point_roles(ends(arc(-1.0)), quarter),
        [vec![End], vec![Start]]
    );
    assert_eq!(
        point_roles(arc(1.0).one("Center", 11), [[0.0, 0.0], [0.0, 2.0]]),
        [vec![Center], vec![]]
    );
}

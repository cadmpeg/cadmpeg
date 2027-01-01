// SPDX-License-Identifier: Apache-2.0
//! The width that the edge wrappers of a flange state.

use super::*;
use cadmpeg_ir::design::construction::{InputReference, Relation, ScalarDimension};

const MITER: &str = "the miter between adjacent walls";

fn located(value: u32) -> Located<u32> {
    Located { value, offset: 0 }
}

fn edge(group: u32, count: Option<Located<u32>>) -> DesignReferenceFlangeEdge {
    DesignReferenceFlangeEdge {
        group: Some(located(group)),
        wrapper_member_count: count,
        ..DesignReferenceFlangeEdge::default()
    }
}

fn document(edges: Vec<DesignReferenceFlangeEdge>, mitered: Option<bool>) -> Document {
    flange_document(DesignScopePayload::EdgeFlange(
        DesignEdgeFlangeScope::ReferenceFramed(DesignReferenceEdgeFlange {
            edges,
            mitered: mitered.map(|value| Located { value, offset: 21 }),
            ..DesignReferenceEdgeFlange::default()
        }),
    ))
}

#[test]
fn a_flange_whose_edges_have_full_edge_wrappers_states_the_full_width() {
    let stated = |edges, mitered| document(edges, mitered).stated();
    let key = cadmpeg_ir::codec_name!("f3d:mitered_corners");
    let one = stated(vec![edge(100, Some(located(1)))], Some(true));
    assert_eq!(flange(&one).width, Some(FlangeWidth::Full));
    assert!(!one.lost("the width") && !one.lost(MITER));
    assert!(!sheet(&one).native_options.contains_key(&key));
    for mitered in [false, true] {
        let edges = vec![edge(100, Some(located(1))), edge(110, Some(located(1)))];
        let two = stated(edges, Some(mitered));
        assert_eq!(flange(&two).width, Some(FlangeWidth::Full));
        assert_eq!(two.lost(MITER), mitered);
        assert_eq!(
            sheet(&two).native_options[&key],
            NativeOption::Bool(Dimension::Literal(mitered))
        );
    }
    for edges in [
        vec![edge(100, Some(located(1))), edge(110, None)],
        Vec::new(),
    ] {
        let unread = stated(edges, None);
        assert_eq!(flange(&unread).width, None);
        assert!(unread.lost("the width"));
    }
}

#[test]
fn a_scope_that_owns_an_edge_width_does_not_state_the_full_width() {
    for (role, full) in [
        ("EdgeWidth", false),
        ("EdgeWidth_1", false),
        ("EdgeWidth_2", false),
        ("FlangeHeight", true),
    ] {
        let stated = document(vec![edge(100, Some(located(1)))], None)
            .parameter(
                role,
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(20.0)),
            )
            .stated();
        assert_eq!(flange(&stated).width, full.then_some(FlangeWidth::Full));
        assert_eq!(stated.lost("the width"), !full, "{role}");
    }
}

/// `document` with the edges of its groups at these places of their lines.
fn with_ends(mut document: Document, ends: &[[f64; 2]]) -> Document {
    let point = |x: f64| FinitePoint3::new(Point3::new(x, 20.0, 30.0)).unwrap();
    let edges = (7_i64..).zip(ends).map(|(slot, ends)| {
        let mut edge = edge_at(slot, point(ends[0]));
        edge.witness.endpoints = Some(ends.map(point));
        edge
    });
    document.records.design_parameter_scopes[0].input_states = vec![state(4, edges.collect())];
    let groups = &mut document.records.design_construction_operand_groups;
    for (slot, group) in (7_i64..).zip(groups).take(ends.len()) {
        group.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 4,
            member_slots: vec![Some(slot)],
            slots: vec![slot],
            inferred: false,
            member_evidence: Vec::new(),
        });
    }
    document
}

fn sided(mode: &str, edges: u32, owners: &[u32], ends: &[[f64; 2]]) -> Stated {
    let document = flange_document(flange_scope(flange_operation(mode, edges, owners)))
        .owners([(45, -0.15), (46, -0.1)]);
    with_ends(document, ends).stated()
}

/// f3d.md: the wall runs from the first distance towards the start of the edge
/// to the second distance towards its end, both from the middle of the edge.
#[test]
fn a_two_sided_flange_states_its_distances_from_the_middle_of_its_edge() {
    for (owners, offset, width, reversed) in [
        ([40, 50], -1.0, 3.0, false),
        ([45, 50], 1.5, 0.5, false),
        ([40, 45], -1.0, 0.5, true),
    ] {
        let stated = sided("two_sides", 1, &owners, &[[50.0, 10.0]]);
        assert!(stated.complete());
        assert!(stated.noted(F3dLossCode::EdgeWidthFromMiddleAssumed));
        let Some(FlangeWidth::FromReference {
            from,
            offset: stated_offset,
            width: stated_width,
            reversed: stated_reversed,
        }) = &flange(&stated).width
        else {
            panic!("expected a width from the middle of the edge")
        };
        assert_eq!(
            from.resolved,
            FinitePoint3::new(Point3::new(30.0, 20.0, 30.0))
        );
        let [input] = from.inputs.as_slice() else {
            panic!("expected one input")
        };
        assert_eq!(input.role.as_ref().unwrap().relation, Relation::AtParameter);
        assert_eq!(
            input.value,
            Some(ScalarDimension::Ratio(Dimension::Literal(FiniteReal::HALF)))
        );
        let Some(InputReference::Picks(edge)) = &input.reference else {
            panic!("expected the edge")
        };
        assert_eq!(names(edge), [101]);
        assert_eq!(*stated_offset, mm(offset, Length::new));
        assert_eq!(*stated_width, length_mm(width));
        assert_eq!(*stated_reversed, Some(reversed));
    }
    let empty = sided("two_sides", 1, &[40, 46], &[[50.0, 10.0]]);
    assert_eq!(flange(&empty).width, None);
    assert!(empty.lost("the width") && empty.marked);
}

#[test]
fn a_two_sided_flange_keeps_the_parameters_of_its_distances() {
    let document = flange_document(flange_scope(flange_operation("two_sides", 1, &[40, 50])))
        .parameter(
            "EdgeWidth_1",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(1.0)),
        );
    let document = place_last_parameter(document, 40, 0.1);
    let parameter = document.parameters[0].id.clone();
    let stated = document.stated();
    let Some(FlangeWidth::FromReference { offset, .. }) = &flange(&stated).width else {
        panic!("expected a width from the middle of the edge")
    };
    assert_eq!(*offset, Some(Dimension::Negated(parameter.clone())));
    let key = cadmpeg_ir::codec_name!("f3d:flange_distances_from_middle");
    assert_eq!(
        sheet(&stated).native_options[&key],
        NativeOption::List(vec![
            NativeOption::Length(Dimension::Parameter(parameter)),
            NativeOption::Length(mm(2.0, Length::new).unwrap()),
        ])
    );
}

#[test]
fn two_sided_flanges_on_several_edges_state_setbacks_where_the_ends_are_known() {
    let owners = [40, 50, 60, 70];
    let stated = sided(
        "two_sides_per_edge",
        2,
        &owners,
        &[[10.0, 50.0], [20.0, 0.0]],
    );
    assert!(stated.complete());
    assert_eq!(
        flange(&stated).width,
        Some(FlangeWidth::PerEdge(vec![
            [length_mm(19.0), length_mm(18.0)],
            [length_mm(7.0), length_mm(6.0)],
        ]))
    );
    for ends in [&[][..], &[[10.0, 50.0], [6.0, 0.0]]] {
        let stated = sided("two_sides_per_edge", 2, &owners, ends);
        assert_eq!(flange(&stated).width, None);
        assert!(stated.lost("the width") && stated.marked);
        assert!(!stated.noted(F3dLossCode::EdgeWidthFromMiddleAssumed));
    }
}

#[test]
fn the_wrapper_of_an_edge_states_the_distances_of_the_wall() {
    let sided = |count, first, second| DesignReferenceFlangeEdge {
        first_owner: first,
        second_owner: second,
        ..edge(100, Some(located(count)))
    };
    let symmetric = sided(2, Some(located(40)), None);
    let two_sides = sided(3, Some(located(40)), Some(located(50)));
    let stated = document(vec![symmetric.clone()], None).stated();
    assert_eq!(
        flange(&stated).width,
        Some(FlangeWidth::Centered {
            width: length_mm(2.0)
        })
    );
    let stated = document(vec![two_sides.clone()], None).stated();
    assert!(matches!(
        &flange(&stated).width,
        Some(FlangeWidth::FromReference { width, .. }) if *width == length_mm(3.0)
    ));
    let stated = document(vec![symmetric, two_sides], None).stated();
    assert_eq!(flange(&stated).width, None);
    let key = cadmpeg_ir::codec_name!("f3d:flange_boundary_offsets");
    assert!(!sheet(&stated).native_options.contains_key(&key));
}

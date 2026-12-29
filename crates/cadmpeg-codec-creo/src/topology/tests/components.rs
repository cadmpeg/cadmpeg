// SPDX-License-Identifier: Apache-2.0
use super::row;

#[test]
fn scoped_nonvisible_successors_join_only_closing_same_face_cycles() {
    let mut visible = row(1, 2);
    visible.faces = [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(20)];
    visible.next_edges = [2, 0];
    let mut closing = row(2, 1);
    closing.faces = [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(30)];
    closing.next_edges = [1, 0];
    let mut unrelated = row(3, 4);
    unrelated.faces = [std::num::NonZeroU32::new(40), std::num::NonZeroU32::new(50)];
    unrelated.next_edges = [4, 0];
    let selected = super::super::scoped_nonvisible_successors(
        &[visible.clone()],
        &[closing.clone(), unrelated],
        &[],
        &[],
    );
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, 2);
    let mut components = super::super::face_components(&[visible]).expect("face components");
    super::super::extend_component_curves(&mut components, &[closing]);
    assert!(components[0].curve_ids().contains(&2));
}

fn parameter_record(curve_id: u32, endpoints: [[f64; 2]; 2]) -> crate::curve::CurveParameterRecord {
    let values = [
        endpoints[0][0],
        endpoints[0][1],
        0.0,
        0.0,
        endpoints[1][0],
        endpoints[1][1],
        0.0,
        0.0,
    ];
    crate::curve::CurveParameterRecord {
        curve_id,
        type_byte: 0,
        body: Vec::new(),
        scalar_tokens: values
            .map(|value| crate::curve::CurveParameterScalar {
                value,
                raw: Vec::new(),
                offset: 0,
            })
            .into_iter()
            .collect(),
        references: Vec::new(),
        opaque_spans: Vec::new(),
        reference_geometry: [Some(0); 2],
        offset: 0,
        body_offset: 0,
        suffix_offset: 0,
        count_framed: false,
    }
}

#[test]
fn scoped_nonvisible_successors_complete_open_chain_from_parameter_endpoints() {
    let face = std::num::NonZeroU32::new(10);
    let mut start = row(1, 0);
    start.faces = [face, std::num::NonZeroU32::new(20)];
    start.next_edges = [2, 0];
    let mut next = row(2, 0);
    next.faces = [face, std::num::NonZeroU32::new(30)];
    next.next_edges = [3, 0];
    let mut corner = row(3, 0);
    corner.faces = [face, std::num::NonZeroU32::new(40)];
    corner.next_edges = [0, 0];
    let mut closing = row(4, 0);
    closing.faces = [face, std::num::NonZeroU32::new(50)];
    closing.next_edges = [0, 0];
    let parameters = [
        parameter_record(1, [[0.0, 0.0], [1.0, 0.0]]),
        parameter_record(2, [[1.0, 0.0], [1.0, 1.0]]),
        parameter_record(3, [[1.0, 1.0], [0.0, 1.0]]),
        parameter_record(4, [[0.0, 1.0], [0.0, 0.0]]),
    ];
    let selected = super::super::scoped_nonvisible_successors(
        &[start.clone()],
        &[next, corner, closing],
        &parameters,
        &[],
    );
    assert_eq!(
        selected.iter().map(|row| row.id).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    let row_override = |id: u32| {
        selected
            .iter()
            .find(|row| row.id == id)
            .expect("selected row")
            .next_edges
    };
    assert_eq!(row_override(2), [3, 0]);
    assert_eq!(row_override(3), [4, 0]);
    assert_eq!(row_override(4), [1, 0]);
    let mut rows = vec![start];
    rows.extend(selected);
    let (_, loops) = super::super::build(&rows);
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].half_edges().len(), 4);
    assert_eq!(loops[0].face_id().map(std::num::NonZero::get), Some(10));
}

#[test]
fn scoped_nonvisible_successors_stop_when_returns_to_path_is_ambiguous() {
    let face = std::num::NonZeroU32::new(10);
    let mut start = row(1, 0);
    start.faces = [face, std::num::NonZeroU32::new(20)];
    start.next_edges = [2, 0];
    let mut current = row(2, 0);
    current.faces = [face, std::num::NonZeroU32::new(30)];
    current.next_edges = [0, 0];
    let mut return_a = row(3, 0);
    return_a.faces = [face, std::num::NonZeroU32::new(40)];
    return_a.next_edges = [1, 0];
    let mut return_b = row(4, 0);
    return_b.faces = [face, std::num::NonZeroU32::new(50)];
    return_b.next_edges = [1, 0];
    let mut open_closing = row(5, 0);
    open_closing.faces = [face, std::num::NonZeroU32::new(60)];
    open_closing.next_edges = [0, 0];
    let parameters = [
        parameter_record(1, [[0.0, 0.0], [1.0, 0.0]]),
        parameter_record(2, [[1.0, 0.0], [1.0, 1.0]]),
        parameter_record(3, [[1.0, 1.0], [0.0, 0.0]]),
        parameter_record(4, [[1.0, 1.0], [0.0, 0.0]]),
        parameter_record(5, [[1.0, 1.0], [0.0, 0.0]]),
    ];
    let selected = super::super::scoped_nonvisible_successors(
        &[start],
        &[current, return_a, return_b, open_closing],
        &parameters,
        &[],
    );
    assert!(
        selected.is_empty(),
        "ambiguous returns_to_path must not fall through to open_ended: {selected:?}"
    );
}

#[test]
fn scoped_nonvisible_successors_scale_endpoint_tolerance_with_coordinate_magnitude() {
    let run = |base: f64, du: f64, dv: f64| {
        let face = std::num::NonZeroU32::new(10);
        let mut start = row(1, 0);
        start.faces = [face, std::num::NonZeroU32::new(20)];
        start.next_edges = [2, 0];
        let mut middle = row(2, 0);
        middle.faces = [face, std::num::NonZeroU32::new(30)];
        middle.next_edges = [0, 0];
        let mut closing = row(3, 0);
        closing.faces = [face, std::num::NonZeroU32::new(40)];
        closing.next_edges = [0, 0];
        let parameters = [
            parameter_record(1, [[0.0, base], [1.0, base]]),
            parameter_record(2, [[1.0 + du, base + dv], [0.5, base + 1.0]]),
            parameter_record(3, [[0.5, base + 1.0], [0.0, base]]),
        ];
        super::super::scoped_nonvisible_successors(&[start], &[middle, closing], &parameters, &[])
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(run(10_000.0, 0.0, 2.0e-5), [2, 3]);
    assert_eq!(run(100_000.0, 0.0, 2.0e-4), [2, 3]);
    assert!(run(10_000.0, 0.0, 2.0e-4).is_empty());
    assert!(run(100_000.0, 0.0, 2.0e-3).is_empty());
    assert!(run(10_000.0, 2.0e-5, 0.0).is_empty());
    assert!(run(100_000.0, 2.0e-5, 0.0).is_empty());
}

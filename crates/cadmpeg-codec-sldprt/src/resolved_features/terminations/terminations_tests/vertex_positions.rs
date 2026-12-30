//! The vertex position of an up-to-vertex end spec, and its agreement across
//! lanes.

#[test]
fn lanes_agree_on_a_vertex_by_its_reference_or_by_their_stored_positions() {
    use super::super::{consensus_termination_vote as vote, Termination};
    let vertex = |lane: &str, point: Option<[f64; 3]>| {
        Some(Termination::ToVertex {
            reference: format!("sldprt:feature-input:point-ref:{lane}:30"),
            point,
            entity: None,
            foreign: None,
        })
    };
    let point = Some([0.01, 0.01, 0.022]);
    let near = Some([0.01, 0.01, 0.022 + 1.0e-12]);
    let other = Some([0.01, 0.01, 0.01]);
    assert!(matches!(
        vote(&[vertex("a", point), vertex("b", near)]),
        Some(Termination::ToVertex { point: kept, .. }) if kept == point
    ));
    assert!(vote(&[vertex("a", None), vertex("a", None)]).is_some());
    assert!(vote(&[vertex("a", None), vertex("b", point)]).is_none());
    assert!(vote(&[vertex("a", None), vertex("b", None)]).is_none());
    assert!(vote(&[vertex("a", point), vertex("b", other)]).is_none());
}

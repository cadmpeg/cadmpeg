use super::{nested_axis_markers, planar_fixture, project_relation_bindings};
use crate::test_support::sketch_records::framed_line_sketch;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Whether a horizontal relation marker at `offset`, linked to a horizontal
/// marker over two point markers, projects a constraint from a lane whose
/// payload holds one framed `sgSketch` object with a line record.
fn relation_at_projects(offset: impl FnOnce(&[u64]) -> u64) -> bool {
    let (sketch, feature, mut lane) = planar_fixture();
    let (payload, _, lines) = framed_line_sketch(&[[0.0, 0.0], [0.002, 0.0]], &[(0, 1, 4)]);
    lane.native_payload = payload.into();
    let entities = nested_axis_markers(&mut lane, &sketch, offset(&lines));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("fixture fits service policy");
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &entities,
        &[],
        &[lane],
    )
    .expect("fixture fits service policy");
    constraints
        .iter()
        .any(|constraint| constraint.native_ref.as_deref() == Some("axis-root"))
}

/// A marker whose record is a curve record of an `sgSketch` object is a
/// curve, whatever relation code its u32 at +17 holds, and projects no
/// constraint; the same marker off the record projects one.
#[test]
fn a_marker_on_a_curve_record_projects_no_constraint() {
    assert!(relation_at_projects(|_| 0));
    assert!(!relation_at_projects(|lines| lines[0]));
}

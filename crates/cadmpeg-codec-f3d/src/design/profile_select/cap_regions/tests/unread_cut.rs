// SPDX-License-Identifier: Apache-2.0
//! Cuts that change a face with an outline that is not read.

use super::*;
use crate::design::profile_select::cap_regions::removed_regions;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::sketches::SketchEntityUse;
use crate::loss::F3dLossCode;

type Ring = Vec<(f64, f64)>;

const LOWER: f64 = -5.0;
const RAISED: f64 = 3.0;

fn rectangle(low: (f64, f64), high: (f64, f64)) -> Ring {
    vec![low, (high.0, low.1), high, (low.0, high.1)]
}

fn plate() -> Ring {
    rectangle((-20.0, -20.0), (20.0, 20.0))
}

fn outline() -> Ring {
    rectangle((0.0, 0.0), (12.0, 10.0))
}

/// Inside `outline`, with one side on its upper side.
fn notch() -> Ring {
    rectangle((4.0, 4.0), (8.0, 10.0))
}

/// Inside `outline`, clear of its sides.
fn island() -> Ring {
    rectangle((4.0, 4.0), (8.0, 7.0))
}

/// The faces of a state. The first face stays through the step, and one of its
/// edges has no carrier: the face plane at `unread` is not read.
fn state(unread: f64, first: i64, faces: &[(f64, Vec<Ring>)]) -> AsmHistoricalTopology {
    let apart = rectangle((40.0, 40.0), (44.0, 44.0));
    let rows = std::iter::once((first, unread, vec![apart]))
        .chain(
            faces
                .iter()
                .zip(first + 1..)
                .map(|((height, loops), face)| (face, *height, loops.clone())),
        )
        .collect::<Vec<_>>();
    let mut topology = plane_faces(&rows);
    topology.curve_axes.remove(1);
    topology
}

/// How many regions a cut states, and whether it charges the unread face. The profile picks `outline`, and
/// the Sketch also holds the curves of `inner`.
fn cut(
    scope: RemovedScope,
    inner: &[(f64, f64)],
    unread: f64,
    [before, after]: [&[(f64, Vec<Ring>)]; 2],
) -> Option<(usize, bool)> {
    let mut sketch = xy_sketch();
    let mut entities = polygon("outline", &outline());
    sketch.profiles = vec![entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect()];
    entities.extend(polygon("inner", inner));
    let history = cut_history(state(unread, 1, before), state(unread, 11, after));
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let selection = removed_regions(
        &sketch,
        resolution,
        (2, 1),
        Some(&ResolvedProfileSelection::Loops(vec![0])),
        scope,
    )
    .unwrap()?;
    let ResolvedProfileSelection::Regions(regions) = selection else {
        panic!("a cut states regions");
    };
    work.finish_selection();
    let code = F3dLossCode::FeatureProfileCutFaceUnread.kind();
    let is_charged = work.losses().iter().any(|loss| loss.code == code);
    Some((regions.len(), is_charged))
}

#[test]
fn an_older_pocket_beside_the_removed_region_stays_out_of_the_profile() {
    let before = vec![plate(), notch()];
    let after = vec![plate(), outline()];
    assert_eq!(
        cut(
            RemovedScope::BeyondProfile,
            &notch(),
            0.0,
            [
                &[(0.0, before.clone()), (LOWER, before)],
                &[(0.0, after.clone()), (LOWER, after)],
            ],
        ),
        Some((1, true))
    );
}

#[test]
fn an_unread_face_that_loses_material_beside_the_regions_refuses_them() {
    let after = vec![plate(), outline()];
    assert_eq!(
        cut(
            RemovedScope::BeyondProfile,
            &notch(),
            0.0,
            [
                &[(0.0, vec![plate()]), (LOWER, vec![plate(), notch()])],
                &[(0.0, after.clone()), (LOWER, after)],
            ],
        ),
        None
    );
}

/// The step deletes a face on the unread plane, over `inner`.
fn cut_with_a_deleted_face(inner: &Ring) -> Option<(usize, bool)> {
    cut(
        RemovedScope::BeyondProfile,
        inner,
        RAISED,
        [
            &[
                (RAISED, vec![inner.clone()]),
                (LOWER, vec![plate(), inner.clone()]),
            ],
            &[(LOWER, vec![plate(), outline()])],
        ],
    )
}

#[test]
fn an_unread_plane_that_loses_a_face_beside_the_regions_refuses_them() {
    assert_eq!(cut_with_a_deleted_face(&notch()), None);
}

#[test]
fn an_unread_plane_that_loses_a_face_inside_the_regions_refuses_them() {
    assert_eq!(cut_with_a_deleted_face(&island()), None);
}

#[test]
fn a_removed_region_that_other_curves_bound_refuses_the_stored_profile() {
    assert_eq!(
        cut(
            RemovedScope::StoredProfile,
            &island(),
            0.0,
            [
                &[(0.0, vec![plate()]), (LOWER, vec![plate()])],
                &[
                    (0.0, vec![plate(), outline()]),
                    (LOWER, vec![plate(), outline()]),
                ],
            ],
        ),
        None
    );
}

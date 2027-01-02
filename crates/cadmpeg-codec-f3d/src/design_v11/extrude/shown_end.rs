// SPDX-License-Identifier: Apache-2.0
//! The end of an Extrude whose target face is lost, where the end face that it
//! makes or moves shows it (f3d.md §3.1).

use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, PlaneValue};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::Exactness;

use super::super::body::Source;
use super::super::read::ProfileFrame;
use super::{cap_sketch, Group};
use crate::loss::F3dLossCode;

/// The plane parallel to the profile plane in which the end face lies that
/// shows the target of `group`. The stored states and the Sketch have one frame
/// where the component of the Extrude holds its Sketch. A profile plane that the
/// states show has their frame.
pub(super) fn plane(group: &Group, source: &Source<'_>) -> Option<PlaneValue> {
    let (read, scope) = (source.read, source.scope);
    let end = scope
        .extrude_shown_end()
        .filter(|end| end.group_record_index == group.record_index)?;
    if scope.extrude_opposed_normal().is_some() {
        return None;
    }
    let profile = if let Some(shown) = cap_sketch::plane(scope) {
        shown
    } else {
        if read.profile_frame(scope) != ProfileFrame::Shared
            || !read.profile_in_own_component(scope)
        {
            return None;
        }
        read.profile_plane_value(scope)?
    };
    let normal = Vector3::from(profile.normal);
    Some(PlaneValue {
        origin: FinitePoint3::new(profile.origin.get().translated(normal, end.height.get()))?,
        ..profile
    })
}

/// State `plane` as the plane through the lost target of `group`.
pub(super) fn state(
    group: &Group,
    plane: PlaneValue,
    operand: &'static str,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Construction<kinds::Plane> {
    losses.push(
        F3dLossCode::FeatureExtrudeEndFromStoredFaceAssumed
            .note(format!(
                "Extrude {} ends at a target that no face of the design resolves; the plane of the one end face that its stored step makes across its travel, with the area of its profile, is assumed to be the plane of the target (DR-6586).",
                source.feature
            ))
            .with_entity(source.feature.as_str()),
    );
    source.mark("value.span.end.value.resolved", Exactness::Inferred);
    Construction::new(
        vec![ConstructionInput::coincident(
            source.members(Some(group), operand),
        )],
        Some(plane),
    )
}

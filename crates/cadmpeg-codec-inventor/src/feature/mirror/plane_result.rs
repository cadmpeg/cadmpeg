// SPDX-License-Identifier: Apache-2.0
//! Work planes that a feature-mode Mirror repeats.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{MirrorIndex, MirrorPlane, Property};
use crate::feature::{
    work_plane, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcPatternFeature, PmDcWorkPlane,
};
use crate::label::PmDcFeatureLabel;
use crate::pmdc::PmDcReference;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

const EPS_PLANE_POSITION: f64 = 1.0e-9;
const EPS_PLANE_DIRECTION: f64 = 1.0e-10;

/// The participant work plane whose reflection about `mirror_plane` is the
/// plane record that `map` states as its result.
pub(super) fn source<'a>(
    index: &MirrorIndex<'a>,
    mirror: &PmDcPatternFeature,
    label: &PmDcFeatureLabel,
    map: &PmDcFeatureProperty,
    mirror_plane: &MirrorPlane,
) -> Option<&'a PmDcWorkPlane> {
    let PmDcFeaturePropertyKind::Mirror {
        definition:
            Property::PlaneMap {
                source_index,
                result,
                owner,
            },
    } = &map.kind
    else {
        return None;
    };
    if map.save_version_major != mirror.save_version_major
        || *owner != PmDcReference::new(mirror.identity.record_ordinal.checked_add(1)?, true)?
        || label.participants.references() != [*result]
    {
        return None;
    }
    let token = mirror.identity.segment_token.as_str();
    let record = |reference: &PmDcReference| {
        index
            .planes
            .get(&(token, reference.record_ordinal()?))
            .copied()
            .flatten()
    };
    let mut participants = mirror.participants.references().iter().filter_map(record);
    let source = participants.next()?;
    if participants.next().is_some() || source.header.source_index != *source_index {
        return None;
    }
    let source_plane = work_plane::plane(source)?;
    let result_plane = work_plane::plane(record(result)?)?;
    let normal = *mirror_plane.normal.as_raw();
    let reflect = |vector: Vector3| {
        let scaled = normal.scale(2.0 * vector.dot(normal));
        Vector3::new(
            vector.x - scaled.x,
            vector.y - scaled.y,
            vector.z - scaled.z,
        )
    };
    let base = mirror_plane.origin.get();
    let origin: Point3 = base.translated(reflect(source_plane.origin.get().vector_from(base)), 1.0);
    let direction = reflect(*source_plane.normal.as_raw());
    parallel::planes(
        (origin, UnitVector3::normalized(direction)?),
        (result_plane.origin.get(), result_plane.normal),
        EPS_PLANE_DIRECTION,
    )
    .is_some_and(|(_, offset)| offset.abs() <= EPS_PLANE_POSITION)
    .then_some(source)
}

#[cfg(test)]
mod tests;

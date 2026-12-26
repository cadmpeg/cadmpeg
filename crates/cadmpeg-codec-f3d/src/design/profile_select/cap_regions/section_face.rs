// SPDX-License-Identifier: Apache-2.0
//! Read a section of a Loft from the faces that the Loft adds in the plane of
//! the section's Sketch.
//!
//! A solid Loft ends at its first and at its last section, and the end face
//! repeats the section. The regions come from the curves that the Sketch has
//! as profile geometry now, so a curve that became construction geometry after
//! the pick bounds none of them.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::body_index::inserted_bodies_kind;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::topology::BodyKind;

use super::new_body::{keep_assumptions, states_whole_pieces};
use super::{cap_profile_selection, CapPlane, Step};
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::Sketch;

/// The regions that the inserted faces in the plane of `sketch` show, when each
/// of the curves `named` bounds one of them and each region has such a curve.
/// The body that a Join meets can hide a part of the section, so a Join also
/// needs each boundary curve to be named. The bodies that another Loft adds are
/// solid, because the faces of a sheet do not repeat its sections.
pub(in crate::design::profile_select) fn section_face_regions(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    named: &HashSet<SketchEntityId>,
    joined: bool,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    if named.is_empty() || !(joined || adds_solid(resolution, state_ids)) {
        return Ok(None);
    }
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let shown = cap_profile_selection(sketch, isolated, state_ids, None, CapPlane::At(0.0))?;
    resolution.profile_work.note_skips_of(&work);
    let Some(ResolvedProfileSelection::Regions(regions)) = shown else {
        return Ok(None);
    };
    let mut met = HashSet::new();
    for region in &regions {
        let bounds = region
            .trimmed_uses()
            .map(|use_| &use_.entity)
            .filter(|curve| named.contains(*curve))
            .collect::<HashSet<_>>();
        let hidden = joined
            && region
                .trimmed_uses()
                .any(|use_| !named.contains(&use_.entity));
        if bounds.is_empty() || hidden || !states_whole_pieces(region, sketch, resolution) {
            return Ok(None);
        }
        met.extend(bounds);
    }
    if met.len() != named.len() {
        return Ok(None);
    }
    keep_assumptions(&work, resolution.profile_work);
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

fn adds_solid(resolution: ScopedExtrudeProfileResolution<'_>, state_ids: (i64, i64)) -> bool {
    let Some(step) = Step::of(resolution.histories, state_ids) else {
        return false;
    };
    step.before()
        .is_some_and(|before| inserted_bodies_kind(&before, &step.after) == Some(BodyKind::Solid))
}

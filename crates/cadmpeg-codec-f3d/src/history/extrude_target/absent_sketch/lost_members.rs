// SPDX-License-Identifier: Apache-2.0
//! The regions of the profile members whose reference the design lost
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
//!
//! The Sketch no longer holds the curves of such a member. The stored step shows
//! the regions of the whole profile group, and the regions beside those of the
//! other members are the ones of the lost members.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::DesignExtrudeLostMembers;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveSelection, DesignProfileRegionGroup,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::report::loss::LossNote;

use super::{frame, record, Inputs, Region, Shown, ORIGIN};
use crate::design::decode::operands::limit_places::selects_profile;
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::around_regions;
use crate::design::profile_select::{selection_in_group, ExtrudeProfileResolution};
use crate::design::sketches::{Sketch, SketchFrame};
use crate::loss::F3dLossCode;

pub(crate) struct Sources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) selections: &'a [DesignProfileCurveSelection],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) resolution: ExtrudeProfileResolution<'a>,
}

/// The regions of the lost members of one Extrude.
pub(crate) struct LostMembers {
    scope_id: String,
    feature: FeatureId,
    stored: DesignExtrudeLostMembers,
    /// Whether the regions of two members can be exchanged.
    order_assumed: bool,
}

pub(crate) fn read(
    extrusions: &[Extrusion<'_>],
    inputs: &Inputs<'_>,
    sources: &Sources<'_>,
) -> Vec<LostMembers> {
    let lost = sources
        .selections
        .iter()
        .filter(|selection| selection.reference_lost())
        .collect::<Vec<_>>();
    extrusions
        .iter()
        .filter(|extrusion| {
            lost.iter().any(|selection| {
                selection.scope_record_index == extrusion.scope.record_index
                    && native_stream(&selection.id) == native_stream(&extrusion.scope.id)
            })
        })
        .filter_map(|extrusion| inputs.lost_members(extrusion, sources))
        .collect()
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], found: Vec<LostMembers>) {
    for read in found {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == read.scope_id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_lost_members = Some(Box::new(read.stored));
        }
    }
}

impl LostMembers {
    /// Whether `loss` says that the profile lacks the regions of these members.
    pub(crate) fn settles(&self, loss: &LossNote) -> bool {
        loss.code == F3dLossCode::FeatureProfileMemberReferenceLost.kind()
            && loss.is_about(&self.feature)
    }

    pub(crate) fn losses(&self) -> impl Iterator<Item = LossNote> + '_ {
        let mut records = self.stored.record_indices.clone();
        records.dedup();
        let order = if self.order_assumed {
            "; which of these regions belongs to which of these members is assumed"
        } else {
            ""
        };
        let assumed = F3dLossCode::FeatureExtrudeProfileCapAssumed
            .note(format!(
                "Feature {}: the design lost the reference of the profile members {records:?}; the regions that its stored step shows beside the regions of the other members are read as their regions{order}.",
                self.feature
            ))
            .with_entity(self.feature.as_str());
        records
            .into_iter()
            .map(move |record| {
                F3dLossCode::FeatureProfileMemberReferenceLost
                    .note(format!(
                        "Feature {} profile member record {record}: its status record references a lost profile-reference record.",
                        self.feature
                    ))
                    .with_entity(self.feature.as_str())
                    .with_fields([record.to_string()])
            })
            .chain([assumed])
    }
}

impl Inputs<'_> {
    /// The regions of the lost members of the sole profile group of
    /// `extrusion`. The step has to show one region for each stored one, and
    /// each region of the profile has to be one of them.
    fn lost_members(
        &self,
        extrusion: &Extrusion<'_>,
        sources: &Sources<'_>,
    ) -> Option<LostMembers> {
        let scope = extrusion.scope;
        if extrusion.profile_places.is_some() {
            return None;
        }
        let members = sources.members(scope)?;
        let (lost, held): (Vec<_>, Vec<_>) = members
            .iter()
            .copied()
            .partition(|member| member.reference_lost());
        let profile = extrusion.profile.planar()?;
        let of = profile.sketch()?;
        let sketch = sole(sources.sketches.iter().filter(|sketch| sketch.id == *of))?;
        let plane = sketch.frame.unit()?;
        if held.is_empty()
            || !lost
                .iter()
                .all(|member| self.lies_in(plane, member, sources))
        {
            return None;
        }
        let selection = SketchlessProfile {
            scope_id: scope.id.clone(),
            asset_guid: String::new(),
            is_foreign: false,
            owner_text: String::new(),
            normal: plane.normal.get(),
            groups: members
                .iter()
                .flat_map(|member| member.groups.iter().cloned())
                .collect(),
            cached_faces: None,
            is_turned: false,
        };
        let step = self.step(scope)?;
        let shown = self
            .end_faces(&selection, extrusion, &step)
            .or_else(|| self.mouths(&selection, extrusion, &step))
            .or_else(|| self.feet(&selection, extrusion, &step))?;
        let mut open = shown.regions;
        for region in around_regions(profile, sketch, sources.resolution)? {
            let region = region
                .iter()
                .map(|piece| onto(piece, &plane, &shown.frame))
                .collect::<Vec<_>>();
            let at = open.iter().position(|held| self.is_around(&region, held))?;
            open.remove(at);
        }
        let mut regions = Vec::new();
        let mut record_indices = Vec::new();
        for member in &lost {
            for group in &member.groups {
                let at = open.iter().position(|region| fits(region, group))?;
                regions.push(open.remove(at));
                record_indices.push(member.record_index);
            }
        }
        if !open.is_empty() {
            return None;
        }
        let order_assumed = lost.iter().enumerate().any(|(at, member)| {
            lost.iter().take(at).any(|other| {
                member.groups.iter().any(|group| {
                    let sizes = ring_sizes(group);
                    other.groups.iter().any(|held| ring_sizes(held) == sizes)
                })
            })
        });
        let normal = plane.normal.get();
        let height = plane.origin.get().vector_from(ORIGIN).dot(normal);
        let shown = record(&Shown {
            frame: frame(normal, height)?,
            regions,
            met: false,
        })?;
        Some(LostMembers {
            scope_id: scope.id.clone(),
            feature: extrusion.feature.clone(),
            stored: DesignExtrudeLostMembers {
                shown,
                record_indices,
            },
            order_assumed,
        })
    }

    /// Whether the Sketch that `member` names, where the design holds it, lies
    /// in the plane of `plane`.
    fn lies_in(
        &self,
        plane: SketchFrame,
        member: &DesignProfileCurveSelection,
        sources: &Sources<'_>,
    ) -> bool {
        let placements = sources.placements.iter().filter(|placement| {
            native_stream(&placement.id) == native_stream(&member.id)
                && placement.entity_id.suffix().to_string() == member.owner_text
        });
        let normal = plane.normal.get();
        placements
            .map(crate::record_ids::neutral_sketch_id)
            .filter_map(|id| sources.sketches.iter().find(|sketch| sketch.id == id))
            .all(|sketch| {
                sketch.frame.unit().is_some_and(|other| {
                    let offset = other.origin.get().vector_from(plane.origin.get());
                    super::super::aligned(other.normal.get(), normal, self.angular_tolerance)
                        && self.level(offset.dot(normal), 0.0)
                })
            })
    }

    fn is_around(&self, pieces: &[PlanarSegment], region: &Region) -> bool {
        let held = region.iter().flatten().copied().collect::<Vec<_>>();
        let covers = |these: &[PlanarSegment], those: &[PlanarSegment]| {
            these
                .iter()
                .all(|piece| piece.covered_by(those, self.linear_tolerance))
        };
        covers(pieces, &held) && covers(&held, pieces)
    }
}

impl<'a> Sources<'a> {
    /// The members of the sole profile group of `scope`, where each one selects
    /// curves of a Sketch.
    fn members(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<Vec<&'a DesignProfileCurveSelection>> {
        let group = sole(self.groups.iter().filter(|group| {
            selects_profile(group)
                && group.scope_record_index == scope.record_index
                && native_stream(&group.id) == native_stream(&scope.id)
        }))?;
        group
            .members()
            .iter()
            .map(|member| {
                sole(self.selections.iter().filter(|selection| {
                    selection_in_group(selection, group) && selection.record_index == member.value
                }))
            })
            .collect()
    }
}

/// `piece` in the coordinates of `to`, whose normal is the one of `from`.
fn onto(piece: &PlanarSegment, from: &SketchFrame, to: &SketchFrame) -> PlanarSegment {
    let place = |point: Point2| to.project(from.place(point));
    match *piece {
        PlanarSegment::Line { start, end } => PlanarSegment::Line {
            start: place(start),
            end: place(end),
        },
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let axis = from.u_axis.get();
            let turn = axis.dot(to.v_axis()).atan2(axis.dot(to.u_axis.get()));
            PlanarSegment::Arc {
                center: place(center),
                radius,
                start_angle: start_angle + turn,
                end_angle: end_angle + turn,
            }
        }
    }
}

/// Whether `region` has the loops of the one region of `group`, and each loop as
/// many pieces as its stored ring has entries.
fn fits(region: &Region, group: &DesignProfileRegionGroup) -> bool {
    let Some((outer, holes)) = region.split_first() else {
        return false;
    };
    let mut holes = holes.iter().map(Vec::len).collect::<Vec<_>>();
    holes.sort_unstable();
    group.further.is_empty() && ring_sizes(group) == (vec![outer.len()], holes)
}

/// The numbers of entries of the exterior rings and of the hole rings.
fn ring_sizes(group: &DesignProfileRegionGroup) -> (Vec<usize>, Vec<usize>) {
    let sizes = |outer: bool| {
        let rings = group.region.iter().filter(|ring| ring.outer == outer);
        let mut sizes = rings.map(|ring| ring.entries.len()).collect::<Vec<_>>();
        sizes.sort_unstable();
        sizes
    };
    (sizes(true), sizes(false))
}

#[cfg(test)]
mod tests;

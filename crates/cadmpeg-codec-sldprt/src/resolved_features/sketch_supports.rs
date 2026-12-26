// SPDX-License-Identifier: Apache-2.0
//! The reference plane each sketch's profile names: the principal plane that
//! its own principal-plane component records name, else the compact
//! `moCompRefPlane_c` record of `docs/formats/sldprt.md`.

use std::collections::HashMap;

use crate::carchive::reader::SketchPlanePointer;
use crate::classification::{classify, FeatureClass, PrincipalPlane};
use crate::design_read::nodes::Node;
use crate::records::{FeatureHistory, FeatureInputLane};

use super::compact_reference_planes::{CompactReferencePlaneIndex, PlaneSource, SourceRoute};
use super::curves::{lane_sketch_plane_frames, SketchPlaneFrame};
use super::holes::{pointed_plane, principal_profile_frame, profile_interval};
use super::lane_cache::LaneScanCache;
use super::profiles::ExactProfiles;

/// The plane record of each sketch, by the record of the sketch.
pub(crate) fn sketch_supports(
    nodes: &[Node],
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    cache: &LaneScanCache<'_>,
    exact: &ExactProfiles,
) -> HashMap<String, String> {
    let mut candidates = HashMap::<&str, Option<&str>>::new();
    for lane in lanes {
        let Some(cached) = cache.get(lane) else {
            continue;
        };
        let objects = cached.profile_objects();
        let plane_frames = lane_sketch_plane_frames(nodes, histories, lane);
        let mut by_object = HashMap::<u32, Option<&str>>::new();
        for feature in histories.iter().flat_map(|history| &history.features) {
            let Some(object) = objects
                .names()
                .of(feature)
                .and_then(|name| name.object_id)
                .and_then(crate::records::ObjectId::value)
            else {
                continue;
            };
            by_object
                .entry(object)
                .and_modify(|found| *found = None)
                .or_insert(Some(feature.id.as_str()));
        }
        for sketch in histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| classify(feature) == Some(FeatureClass::Sketch))
        {
            let Some(interval) = profile_interval(objects, sketch) else {
                continue;
            };
            let pointers = exact.planes(&lane.id);
            let plane = match named_plane(cached.plane_index(), &plane_frames, pointers, interval) {
                Some(NamedPlane::Principal(plane)) => {
                    principal_plane_feature(&plane_frames, &by_object, plane)
                }
                Some(NamedPlane::Object(object)) => by_object.get(&object).copied().flatten(),
                None => None,
            };
            let Some(plane) = plane else {
                continue;
            };
            candidates
                .entry(sketch.id.as_str())
                .and_modify(|found| {
                    if *found != Some(plane) {
                        *found = None;
                    }
                })
                .or_insert(Some(plane));
        }
    }
    candidates
        .into_iter()
        .filter_map(|(sketch, plane)| Some((sketch.to_owned(), plane?.to_owned())))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum NamedPlane {
    Principal(PrincipalPlane),
    Object(u32),
}

/// The plane that the profile `[start, end)` names: its own records decide,
/// then the object that its `sgSketch` plane pointer names (§2.3), then the
/// plane reference before the profile or of the lane.
pub(super) fn named_plane(
    index: &CompactReferencePlaneIndex,
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    pointers: &[SketchPlanePointer],
    [context, start, end]: [usize; 3],
) -> Option<NamedPlane> {
    let principal = |[context, start, end]: [usize; 3]| {
        principal_profile_frame(plane_frames, index, context, start, end)
            .map(|placement| NamedPlane::Principal(placement.plane))
    };
    let object = |source: PlaneSource| source.feature(plane_frames).map(NamedPlane::Object);
    let source = index.profile_source_route([context, start, end], plane_frames);
    let pointed = || {
        let plane = pointed_plane(pointers, start, end)?;
        principal([plane.start, plane.start, plane.end]).or_else(|| {
            index
                .reference_source(plane.start, plane.end, plane_frames)
                .or(plane.feature.map(PlaneSource::Feature))
                .and_then(object)
        })
    };
    principal([context, start, end])
        .or_else(|| match source? {
            (source, SourceRoute::Profile) => object(source),
            _ => None,
        })
        .or_else(pointed)
        .or_else(|| object(source?.0))
}

fn principal_plane_feature<'a>(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    by_object: &HashMap<u32, Option<&'a str>>,
    plane: PrincipalPlane,
) -> Option<&'a str> {
    let mut features = plane_frames
        .iter()
        .filter(|(_, frame)| frame.principal == Some(plane))
        .filter_map(|(object, _)| by_object.get(object).copied().flatten());
    let feature = features.next()?;
    features.all(|other| other == feature).then_some(feature)
}

#[cfg(test)]
mod tests {
    use super::principal_plane_feature;
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::curves::SketchPlaneFrame;
    use std::collections::HashMap;

    #[test]
    fn a_principal_binding_names_the_lane_datum_of_its_plane() {
        let frames = HashMap::from([
            (2, SketchPlaneFrame::principal(PrincipalPlane::Front)),
            (4, SketchPlaneFrame::principal(PrincipalPlane::Top)),
            (5, SketchPlaneFrame::principal(PrincipalPlane::Right)),
        ]);
        let by_object = HashMap::from([(2, Some("front")), (4, Some("top")), (5, Some("right"))]);
        assert_eq!(
            principal_plane_feature(&frames, &by_object, PrincipalPlane::Top),
            Some("top")
        );
        assert_eq!(
            principal_plane_feature(&frames, &by_object, PrincipalPlane::Right),
            Some("right")
        );
        let mut twice = frames.clone();
        twice.insert(9, SketchPlaneFrame::principal(PrincipalPlane::Top));
        let mut two_datums = by_object.clone();
        two_datums.insert(9, Some("other top"));
        assert_eq!(
            principal_plane_feature(&twice, &two_datums, PrincipalPlane::Top),
            None
        );
        two_datums.insert(9, Some("top"));
        assert_eq!(
            principal_plane_feature(&twice, &two_datums, PrincipalPlane::Top),
            Some("top")
        );
    }
}

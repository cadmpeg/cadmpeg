// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::ops::Range;

use super::Read;
use crate::carchive::lofts;
use crate::carchive::reader::{WalkedEntity, WalkedSelection, WalkedSweepSection};
use crate::carchive::PatternSeeds;
use crate::container::{configuration_index, is_configuration, ContainerScan};
use crate::declaration::schema_one_declarations;
use crate::loss::SldprtLossCode;
use crate::records::{
    self, FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane,
    FeatureInputSurfaceSelection,
};
use crate::resolved_features::component_paths::{
    compact_edge_path_value, compact_edge_selection_set_value, component_path_terminal_feature,
};
use crate::resolved_features::holes::catalog;
use crate::resolved_features::hops::selection_hops_with;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::projections::{
    chamfer_record_edges, operand_selections, variable_fillet_radius_groups, RadiusStation,
};
use crate::resolved_features::scalars::FeatureObjects;
use crate::resolved_features::selections::{component_vector_at, component_vector_markers};
use crate::resolved_features::setbacks::{self, DraftPoints, MeasuredLength};
use crate::resolved_features::side_generators::LaneTagClasses;
use crate::resolved_features::terminations::{compact_surface_selection_value, WalkedFace};
use crate::sole;
use crate::stored::NATIVE_TO_IR;
use crate::word::{class_tag_at, class_tag_before};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::design::ops::dressup::StandardSize;
use cadmpeg_ir::report::loss::LossNote;

use super::super::names::Persistent;

const UNTRIM_PERCENTAGES: std::ops::RangeInclusive<f64> = 1.0..=100.0;

#[derive(Default)]
pub(in crate::design_v11) struct Hops {
    active: Option<usize>,
    by_vector: HashMap<String, Vec<Vec<u32>>>,
    by_offset: HashMap<(String, u64), Vec<Vec<u32>>>,
    tag_classes: LaneTagClasses,
}

impl Hops {
    pub(in crate::design_v11) fn read(
        lanes: &[FeatureInputLane],
        histories: &[records::FeatureHistory],
        exact_profiles: &crate::resolved_features::profiles::ExactProfiles,
        scan: Option<&ContainerScan<'_>>,
        persistent: Persistent<'_>,
        active: Option<usize>,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let mut by_vector = HashMap::new();
        let mut by_offset = HashMap::new();
        let mut tag_classes = LaneTagClasses::new();
        for lane in lanes {
            let known = exact_profiles.known_tags(&lane.id);
            let extra_markers = collect_lane_sketch_plane_markers(lane, histories, known);
            if lane.edge_selections.is_empty()
                && lane.surface_selections.is_empty()
                && extra_markers.is_empty()
            {
                continue;
            }
            let declared = scan
                .into_iter()
                .flat_map(ContainerScan::sections)
                .filter(|section| {
                    section.name().is_some_and(|name| {
                        is_configuration(name) && lane.is_of(configuration_index(name))
                    })
                })
                .flat_map(|section| schema_one_declarations(section.payload()))
                .map(|declaration| declaration.name);
            let faces = persistent
                .faces
                .iter()
                .map(|identity| identity.values.as_slice());
            let read = selection_hops_with(lane, declared, faces, &extra_markers);
            let (mut hops, contradicted) = (read.hops, read.contradicted);
            tag_classes.insert(
                lane.id.clone(),
                read.classes
                    .into_iter()
                    .map(|(tag, class)| (tag, class.to_owned()))
                    .collect(),
            );
            if !contradicted.is_empty() {
                losses.push(SldprtLossCode::DesignHopClassJoinContradicted.note(format!(
                    "Lane {} uses declaration-order classes for tags {contradicted:?} that contradict the face-list join.", lane.id
                )));
            }
            for vector in &lane.edge_selections {
                let hops = hops
                    .remove(&vector.offset)
                    .or_else(|| exact_profiles.edge_ref(&lane.id, vector.offset).cloned());
                if let Some(hops) = hops {
                    by_vector.insert(vector.id.clone(), hops);
                }
            }
            let faces = exact_profiles
                .face_refs(&lane.id)
                .iter()
                .map(|face| (u64_from_index(face.marker), face))
                .collect::<HashMap<_, _>>();
            for vector in &lane.surface_selections {
                let hops = hops.remove(&vector.offset).or_else(|| {
                    let face = faces.get(&vector.offset)?;
                    Some(vec![face.hops.first()?.list()?])
                });
                if let Some(hops) = hops {
                    by_vector.insert(vector.id.clone(), hops);
                }
            }
            for offset in extra_markers {
                if let Some(hops) = hops.remove(&offset) {
                    by_offset.insert((lane.id.clone(), offset), hops);
                }
            }
        }
        Self {
            active,
            by_vector,
            by_offset,
            tag_classes,
        }
    }

    pub(in crate::design_v11) fn active_slot(&self) -> Option<usize> {
        self.active
    }

    pub(in crate::design_v11) fn tag_classes(&self) -> &LaneTagClasses {
        &self.tag_classes
    }
}

pub(in crate::design_v11) struct StoredEdges<'a> {
    pub(in crate::design_v11) edges: Vec<Stored<'a>>,
    pub(in crate::design_v11) native: String,
    pub(in crate::design_v11) radii: Vec<RadiusGroup>,
}

pub(in crate::design_v11) struct RadiusGroup {
    pub(in crate::design_v11) edges: Vec<usize>,
    pub(in crate::design_v11) stations: Vec<RadiusStation>,
    pub(in crate::design_v11) start: Option<[Vec<u32>; 3]>,
}

/// One edge or face that a record stores (`sldprt.md` §2).
pub(in crate::design_v11) struct Stored<'a> {
    pub(in crate::design_v11) hops: &'a [Vec<u32>],
    pub(in crate::design_v11) path: String,
    pub(in crate::design_v11) owner: Option<&'a str>,
    pub(in crate::design_v11) producers: &'a [String],
}

impl Read<'_> {
    pub(in crate::design_v11) fn active_slot(&self) -> Option<usize> {
        self.hops.active
    }

    fn lane(&self, stored: impl Fn(&FeatureInputLane) -> bool) -> Option<&FeatureInputLane> {
        let active = self.lanes.iter().find(|lane| lane.is_of(self.hops.active));
        active
            .filter(|lane| stored(lane))
            .or_else(|| self.lanes.iter().find(|lane| stored(lane)))
    }

    /// What the object of the flex `record` holds.
    pub(in crate::design_v11) fn flex(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::flex::WalkedFlex> {
        self.held(record, ExactProfiles::flex)
    }

    pub(in crate::design_v11) fn body_retention(
        &self,
        record: &records::Feature,
    ) -> Option<records::BodyRetention> {
        let modes = |lane: &FeatureInputLane| {
            let selections = lane.body_selections.iter();
            let own = selections.filter(|selection| selection.feature_ref == record.id);
            let modes = own.filter_map(|selection| selection.mode);
            let stated = modes.filter(|mode| *mode != records::BodyRetention::Unresolved);
            stated.collect::<Vec<_>>()
        };
        let of_lane = |lane| modes(lane).into_iter().map(move |mode| (lane, Some(mode)));
        let all: Vec<_> = self.lanes.iter().flat_map(of_lane).collect();
        all.first()?;
        let mode = self.votes.decided(&all).copied();
        Some(mode.unwrap_or(records::BodyRetention::Unresolved))
    }

    pub(in crate::design_v11) fn seeds(
        &self,
        record: &records::Feature,
    ) -> Option<(&FeatureInputLane, &PatternSeeds)> {
        let lists = |lane: &FeatureInputLane| {
            let lists = self
                .objects
                .witnessed
                .patterns
                .get(&lane.id)
                .into_iter()
                .flatten();
            lists.filter(|list| list.pattern.as_deref() == Some(record.name.as_str()))
        };
        let lane = self.lane(|lane| lists(lane).next().is_some())?;
        sole::sole(lists(lane)).map(|list| (lane, list))
    }

    pub(in crate::design_v11) fn walked_sweep(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedSweep> {
        self.named(record, ExactProfiles::sweep)
    }

    pub(in crate::design_v11) fn sweep_sources(
        &self,
        record: &records::Feature,
    ) -> [Option<&'_ records::Feature>; 2] {
        let Some(sweep) = self.walked_sweep(record) else {
            return [None, None];
        };
        let section = match sweep.section {
            WalkedSweepSection::Source(source) => Some(source),
            WalkedSweepSection::Unread | WalkedSweepSection::Face(_) => None,
        };
        [section, sweep.path].map(|source| self.record_beside(record, source?))
    }

    pub(in crate::design_v11) fn repeated(
        &self,
        record: &records::Feature,
    ) -> Option<&records::Feature> {
        let base = crate::history::bind::sketch_alias_base_name(&record.name)?;
        sole::sole(
            self.histories
                .iter()
                .flat_map(|history| &history.features)
                .filter(|record| record.name == base),
        )
    }

    /// [`chain_curves`] of `lane`, or, where it holds no record of the sketch, of the one other lane
    /// of its configuration that names all curves.
    fn chain_curves<'s>(
        &'s self,
        lane: &'s FeatureInputLane,
        chain: &[u32],
        sketch: &records::Feature,
    ) -> Option<Vec<&'s str>> {
        let holds = |marker: &records::SketchInputEntity| {
            marker.feature_ref.as_deref() == Some(sketch.id.as_str())
        };
        if lane.sketch_entities.iter().any(holds) {
            return chain_curves(lane, chain, sketch);
        }
        let others = self.lanes.iter().filter(|other| {
            other.configuration == lane.configuration && other.sketch_entities.iter().any(holds)
        });
        chain_curves(crate::sole::sole(others)?, chain, sketch)
    }

    pub(in crate::design_v11) fn sweep_chain(
        &self,
        record: &records::Feature,
        sketch: &records::Feature,
    ) -> Option<Vec<&str>> {
        let exact = self.objects.witnessed.exact_profiles;
        let walked = |lane: &FeatureInputLane| exact.sweep(&lane.id, &record.name);
        let lane = self.lane(|lane| walked(lane).is_some())?;
        self.chain_curves(lane, walked(lane)?.chain.as_ref()?, sketch)
    }

    /// The parts of its sketch that the profile feature `record` takes, with the
    /// chain identifier and the record of each curve of the sketch `base`.
    pub(in crate::design_v11) fn taken_parts(
        &self,
        record: &records::Feature,
        base: &records::Feature,
    ) -> Option<(&WalkedSelection, Vec<(u32, &str)>)> {
        let exact = self.objects.witnessed.exact_profiles;
        let selection = |lane: &FeatureInputLane| exact.selection(&lane.id, &record.name);
        let lane = self
            .lane(|lane| holds_sketch(lane, &base.id) && selection(lane).is_some())
            .or_else(|| self.lane(|lane| selection(lane).is_some()))?;
        Some((selection(lane)?, owned_curves(lane, self.lanes, &base.id)))
    }

    /// The guide curves of the loft `record`, each where it is one contour of a
    /// sketch, by the record of that sketch and the records of its curves in the
    /// order of the contour.
    pub(in crate::design_v11) fn guide_contours(
        &self,
        record: &records::Feature,
    ) -> Vec<Option<(&records::Feature, Vec<&str>)>> {
        let exact = self.objects.witnessed.exact_profiles;
        let walked = |lane: &FeatureInputLane| exact.guides(&lane.id, &record.name);
        let lane = self.lane(|lane| walked(lane).is_some());
        let Some((lane, guides)) = lane.and_then(|lane| Some((lane, walked(lane)?))) else {
            return Vec::new();
        };
        let guides = guides.iter().map(|guide| {
            let guide = guide.as_ref()?;
            let sketch = self.record_of_source(guide.sketch)?;
            Some((sketch, self.chain_curves(lane, &guide.curves, sketch)?))
        });
        guides.collect()
    }

    /// The point and curve records of the sketch `record` that its lane holds, in
    /// stream order.
    pub(in crate::design_v11) fn sketch_records(&self, record: &records::Feature) -> Vec<&str> {
        let own = |marker: &&records::SketchInputEntity| {
            marker.feature_ref.as_deref() == Some(record.id.as_str())
        };
        let lane = self.lane(|lane| lane.sketch_entities.iter().any(|marker| own(&marker)));
        let markers = lane.into_iter().flat_map(|lane| &lane.sketch_entities);
        markers
            .filter(own)
            .map(records::SketchInputEntity::id)
            .collect()
    }

    pub(in crate::design_v11) fn thread_pitch(&self, record: &records::Feature) -> Option<f64> {
        let values = self.held(record, ExactProfiles::thread_values)?;
        let on_axis = || {
            let per_mm = values.per_mm?;
            (per_mm.to_bits() != 1.0_f64.to_bits()).then(|| per_mm.recip())
        };
        let stored = values.pitch.map(|pitch| pitch * NATIVE_TO_IR);
        stored.or_else(on_axis)
    }

    /// The standard that the thread's own record states.
    pub(in crate::design_v11) fn thread_standard(
        &self,
        record: &records::Feature,
    ) -> Option<StandardSize> {
        catalog::standard_size(self.held(record, ExactProfiles::thread_values)?.names)
    }

    pub(in crate::design_v11) fn turn_end(&self, record: &records::Feature) -> Option<u32> {
        self.held(record, ExactProfiles::turn_end)
    }

    /// The number of points at which the references of the lanes of the active
    /// configuration name a face of the Hole Wizard feature `record`.
    pub(in crate::design_v11) fn drilled_points(&self, record: &records::Feature) -> usize {
        let Some(source) = record.source_value() else {
            return 0;
        };
        let exact = self.objects.witnessed.exact_profiles;
        let lanes = self
            .lanes
            .iter()
            .filter(|lane| lane.is_of(self.active_slot()));
        let points = lanes.map(|lane| exact.drilled_points(&lane.id, source).len());
        points.max().unwrap_or(0)
    }

    pub(in crate::design_v11) fn thin_wall(&self, record: &records::Feature) -> Option<u32> {
        self.held(record, ExactProfiles::thin_wall)
    }

    /// Whether the thin specification of `record` holds the dimension display
    /// of its cap ends.
    pub(in crate::design_v11) fn wall_caps(&self, record: &records::Feature) -> bool {
        self.held(record, |exact, lane, span| {
            exact.wall_caps(lane, span).then_some(())
        })
        .is_some()
    }

    /// The turn words of the helix `record`.
    pub(in crate::design_v11) fn helix_words(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::reader::HelixWords> {
        self.by_source(record, ExactProfiles::helix)
    }

    /// The references of the plane `record` that constraints place, as the
    /// archive walk read them.
    pub(in crate::design_v11) fn plane_references(
        &self,
        record: &records::Feature,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        self.named(record, ExactProfiles::plane_references)
    }

    /// The reference that places the point `record`.
    pub(in crate::design_v11) fn point_reference(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedPoint> {
        self.held(record, ExactProfiles::point_reference)
    }

    /// What the object of the fill pattern `record` holds.
    pub(in crate::design_v11) fn fill(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedFill> {
        self.held(record, ExactProfiles::fill)
    }

    /// The references that place the plane object that the mirror `record` names.
    pub(in crate::design_v11) fn mirror_plane_references(
        &self,
        record: &records::Feature,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        let crate::carchive::reader::WalkedEntity::Datum(number) =
            &self.named(record, ExactProfiles::mirror)?.plane
        else {
            return None;
        };
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.mirror(&lane.id, &record.name).is_some())?;
        exact.numbered_plane(&lane.id, *number)
    }

    pub(in crate::design_v11) fn mesh_source(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::reader::MeshSource> {
        self.exact_in_span(record, |exact, lane, _| {
            exact.mesh_source(lane, record.source_value()?)
        })
    }

    /// The sides and the path that the object of the weld bead `record` holds.
    pub(in crate::design_v11) fn weld_beads(
        &self,
        record: &records::Feature,
    ) -> &[(usize, Option<crate::carchive::references::WalkedBead>)] {
        self.listed(record, ExactProfiles::weld_beads)
    }

    /// What the object of the mold feature `record` names, where it is one.
    pub(in crate::design_v11) fn mold(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::molds::WalkedMold> {
        let molds = self.listed(record, ExactProfiles::molds);
        match molds {
            [(_, mold)] => mold.as_ref(),
            _ => None,
        }
    }

    /// The parts that the object of the structural member `record` holds.
    pub(in crate::design_v11) fn member_parts(
        &self,
        record: &records::Feature,
    ) -> &[(usize, crate::carchive::reader::MemberPart)] {
        self.listed(record, ExactProfiles::member_parts)
    }

    /// What the object of the macro feature `record` holds, where it has one part.
    pub(in crate::design_v11) fn macro_part(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedMacro> {
        self.exact_in_span(record, |exact, lane, _| {
            exact.macro_part(lane, record.source_value()?)
        })
    }

    pub(in crate::design_v11) fn combine_word(&self, record: &records::Feature) -> Option<u32> {
        self.held(record, ExactProfiles::combine_word)
    }

    /// The operands of the draft `record` that the archive walk read.
    pub(in crate::design_v11) fn draft(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedDraft> {
        self.by_source(record, ExactProfiles::draft)
    }

    /// Whether the closing option bytes of the dome `record` are zero in the lane that holds its
    /// object.
    pub(in crate::design_v11) fn plain_dome(&self, record: &records::Feature) -> bool {
        let Some(feature) = record.source_value() else {
            return false;
        };
        self.object_span(record).is_some_and(|(lane, _)| {
            let exact = self.objects.witnessed.exact_profiles;
            exact.plain_dome(&lane.id, feature)
        })
    }

    /// The closing words of the object of the surface feature `record`.
    pub(in crate::design_v11) fn surface_words(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::surface_words::SurfaceWords> {
        self.held(record, ExactProfiles::surface_words)
    }

    /// What the object of the face move `record` holds.
    pub(in crate::design_v11) fn face_move(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::face_moves::FaceMove> {
        self.held(record, ExactProfiles::face_move)
    }

    /// The sections of the boundary feature `record`, by direction. `None`
    /// where its counts do not cover them.
    pub(in crate::design_v11) fn boundary_directions(
        &self,
        record: &records::Feature,
    ) -> Option<[&[crate::carchive::boundary::BoundarySection]; 2]> {
        let sections = self.listed(record, ExactProfiles::boundary_sections);
        let first = usize::from(sections.first()?.lead);
        let (first, second) = sections.split_at_checked(first)?;
        let counted = |sections: &[crate::carchive::boundary::BoundarySection]| {
            let Some((first, others)) = sections.split_first() else {
                return true;
            };
            usize::from(first.lead) == sections.len()
                && others.iter().all(|section| section.lead == 0)
        };
        (counted(first) && counted(second)).then_some([first, second])
    }

    /// The sketch and the curves of it that `contour`, which the object of
    /// `record` names, takes, in their order.
    pub(in crate::design_v11) fn contour(
        &self,
        record: &records::Feature,
        contour: &crate::carchive::reader::GuideContour,
    ) -> Option<(&records::Feature, Vec<&str>)> {
        let (lane, _) = self.object_span(record)?;
        let sketch = self.record_of_source(contour.sketch)?;
        let sketch = self.repeated(sketch).unwrap_or(sketch);
        Some((sketch, self.chain_curves(lane, &contour.curves, sketch)?))
    }

    /// The boxes of the pieces that the body split `record` names, which stand
    /// between the list of the bodies that it cuts and its last list. `None`
    /// where the walk read fewer pieces than the list counts.
    pub(in crate::design_v11) fn split_pieces(
        &self,
        record: &records::Feature,
    ) -> Option<&[crate::carchive::surface_words::PieceBox]> {
        self.held(record, |exact, lane, span| {
            let [_, targets, bodies] = exact.reference_lists(lane, span) else {
                return None;
            };
            let boxes = exact.piece_boxes(lane, &(targets.at..bodies.at));
            let count = boxes.first()?.count?;
            (usize::from(count) == boxes.len()).then_some(boxes)
        })
    }

    /// What each guide of the loft `record` names, where its counts cover all its references.
    pub(in crate::design_v11) fn loft_guides(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<Option<&WalkedEntity>>> {
        self.held(record, |exact, lane, span| {
            lofts::guides(exact.loft_parts(lane, span))
        })
    }

    /// Whether each reference of the boundary feature `record` is part of a section or of a
    /// connector.
    pub(in crate::design_v11) fn covers_boundary(&self, record: &records::Feature) -> bool {
        let covers = |exact: &ExactProfiles, lane: &str, span: &Range<usize>| {
            lofts::covers_boundary(exact.loft_parts(lane, span)).then_some(())
        };
        self.held(record, covers).is_some()
    }

    /// The boxes of the pieces that the object of `record` holds after its
    /// lists of references, in stream order.
    pub(in crate::design_v11) fn kept_pieces(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::surface_words::PieceBox] {
        let Some(from) = self
            .listed(record, ExactProfiles::reference_lists)
            .last()
            .map(|list| list.at)
        else {
            return &[];
        };
        self.listed(record, |exact, lane, span| {
            let after = from.clamp(span.start, span.end)..span.end;
            exact.piece_boxes(lane, &after)
        })
    }

    /// The groups of entities that the object of `record` names.
    pub(in crate::design_v11) fn walked_groups(
        &self,
        record: &records::Feature,
    ) -> Vec<&[crate::carchive::reader::WalkedEntity]> {
        let Some((lane, span)) = self.object_span(record) else {
            return Vec::new();
        };
        let exact = self.objects.witnessed.exact_profiles;
        exact.groups_in(&lane.id, &span)
    }

    /// The one feature whose object lists the body `id` among those that it leaves, in the lane
    /// that holds the object of `record`.
    pub(in crate::design_v11) fn body_maker(
        &self,
        record: &records::Feature,
        id: u32,
    ) -> Option<&records::Feature> {
        let (lane, _) = self.object_span(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        let name = exact.maker_of(&lane.id, id)?;
        let records = self.histories.iter().flat_map(|history| &history.features);
        crate::sole::sole(records.filter(|record| record.name == name))
    }

    pub(in crate::design_v11) fn walked_children(&self, record: &records::Feature) -> Vec<u32> {
        let exact = self.objects.witnessed.exact_profiles;
        let Some(number) = record.source_value() else {
            return Vec::new();
        };
        self.settled(record, |lane| {
            let children = exact.children(&lane.id, number);
            (!children.is_empty()).then(|| children.to_vec())
        })
        .unwrap_or_default()
    }

    /// What the components of the object of `record` name, in stream order. `None` where the walk
    /// did not read one of them.
    pub(in crate::design_v11) fn walked_components(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let (lane, spans) = self.object_spans(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        let read = spans.iter().map(|span| exact.entities_in(&lane.id, span));
        Some(read.collect::<Option<Vec<_>>>()?.concat())
    }

    /// What the components of the object of `record` name, in stream order.
    pub(in crate::design_v11) fn walked_entities(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        self.held_list(record, ExactProfiles::entities_in)
    }

    pub(in crate::design_v11) fn walked_faces(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let faces = self.held_list(record, ExactProfiles::entities_in)?;
        faces.iter().all(|face| face.names_face()).then_some(faces)
    }

    /// The faces that the object of the deform or freeform `record` names. It
    /// names curves and points too.
    pub(in crate::design_v11) fn deformed_faces(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        self.exact_in_span(record, ExactProfiles::faces_among)
    }

    /// What the components of the object of `record` name, in stream order. `None`
    /// where it has none, or one that the walk did not read.
    pub(in crate::design_v11) fn components(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let components = self.held_list(record, ExactProfiles::entities_in)?;
        (!components.is_empty()).then_some(components)
    }

    pub(in crate::design_v11) fn untrim_percentage(
        &self,
        record: &records::Feature,
    ) -> Option<f64> {
        let (lane, span) = self.object_span(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        let (walked, _) = exact.extension(&lane.id, &span)?;
        let at = walked.at.checked_sub(size_of::<f64>())?;
        let [value] = cadmpeg_core::decode::View::finite_f64s_le_at::<1>(&lane.native_payload, at)?;
        (UNTRIM_PERCENTAGES.contains(&value)).then_some(value)
    }

    pub(in crate::design_v11) fn object_face(&self, record: &records::Feature) -> Option<Vec<u32>> {
        self.held(record, ExactProfiles::sole_face)
    }

    pub(in crate::design_v11) fn plane_foreign_face(
        &self,
        record: &records::Feature,
    ) -> Option<WalkedFace> {
        self.held(record, ExactProfiles::sole_foreign_face)
    }

    fn hops(&self, vector: &str) -> &[Vec<u32>] {
        self.hops.by_vector.get(vector).map_or(&[], Vec::as_slice)
    }

    pub(in crate::design_v11) fn edges(
        &self,
        record: &records::Feature,
    ) -> Option<StoredEdges<'_>> {
        let (lane, owned) = self.owned_edges(record)?;
        Some(self.stored_edges(record, lane, operand_selections(&owned)))
    }

    pub(in crate::design_v11) fn chamfer_edges(
        &self,
        record: &records::Feature,
    ) -> Option<(StoredEdges<'_>, bool)> {
        let (lane, owned) = self.owned_edges(record)?;
        let record_edges = chamfer_record_edges(&owned, |vector: &FeatureInputEdgeSelection| {
            self.hops(&vector.id)
        });
        let assumed = record_edges.is_some();
        let operands = record_edges.unwrap_or_else(|| operand_selections(&owned));
        Some((self.stored_edges(record, lane, operands), assumed))
    }

    pub(in crate::design_v11) fn measured(
        &self,
        record: &records::Feature,
        name: &str,
    ) -> Vec<&MeasuredLength> {
        let exact = self.objects.witnessed.exact_profiles;
        let before = self.source_before(record);
        let readings = self.lanes.iter().filter_map(|lane| {
            let lengths = exact.measured_lengths(&lane.id);
            let objects = self.parameter_objects(record, name, lane);
            let length = setbacks::of_objects(lengths, name, &objects).or_else(|| {
                let (before, feature) = before?;
                setbacks::of_feature(lengths, name, before, feature)
            })?;
            Some((lane, length))
        });
        self.of_active(readings.collect())
    }

    pub(in crate::design_v11) fn draft_points(
        &self,
        record: &records::Feature,
        name: &str,
    ) -> Vec<&DraftPoints> {
        let exact = self.objects.witnessed.exact_profiles;
        let readings = self.lanes.iter().filter_map(|lane| {
            let objects = self.parameter_objects(record, name, lane);
            let points = setbacks::of_objects(exact.draft_points(&lane.id), name, &objects)?;
            Some((lane, points))
        });
        self.of_active(readings.collect())
    }

    /// The numbers of the parameter objects that the input stream `lane` holds for `record` under
    /// `name`.
    fn parameter_objects(
        &self,
        record: &records::Feature,
        name: &str,
        lane: &FeatureInputLane,
    ) -> Vec<u32> {
        let owned = self.named_scalars().get(&(record.id.as_str(), name));
        owned
            .into_iter()
            .flatten()
            .filter(|scalar| scalar.lane.id == lane.id)
            .filter_map(|scalar| scalar.object)
            .collect()
    }

    /// The source identifier of `record` and the one that comes before it.
    fn source_before(&self, record: &records::Feature) -> Option<(u32, u32)> {
        let feature = record.source_value()?;
        let sources = self
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(records::Feature::source_value);
        let before = sources.filter(|source| *source < feature).max();
        Some((before.unwrap_or(0), feature))
    }

    pub(in crate::design_v11) fn stored_length(
        &self,
        record: &records::Feature,
        name: &str,
    ) -> Option<f64> {
        let entries = self.named_scalars().get(&(record.id.as_str(), name))?;
        let readings: Vec<_> = entries
            .iter()
            .filter_map(|scalar| Some((scalar.lane, Some(scalar.length?))))
            .collect();
        self.votes
            .settle(record.id.clone(), &readings)
            .map(f64::from_bits)
    }

    fn owned_edges(
        &self,
        record: &records::Feature,
    ) -> Option<(&FeatureInputLane, Vec<&FeatureInputEdgeSelection>)> {
        let owns = |vector: &&FeatureInputEdgeSelection| vector.feature_ref == record.id;
        let lane = self.lane(|lane| lane.edge_selections.iter().any(|vector| owns(&vector)))?;
        Some((lane, lane.edge_selections.iter().filter(owns).collect()))
    }

    fn stored_edges<'s>(
        &'s self,
        record: &records::Feature,
        lane: &'s FeatureInputLane,
        operands: Vec<&'s FeatureInputEdgeSelection>,
    ) -> StoredEdges<'s> {
        let radii = variable_fillet_radius_groups(&record.id, &self.fillets, &operands, Some(lane))
            .into_iter()
            .flatten()
            .map(|group| {
                let edges = (0..operands.len())
                    .filter(|&edge| {
                        let id = &operands[edge].id;
                        group.selections.iter().any(|selection| &selection.id == id)
                    })
                    .collect();
                let vertex = group
                    .stations
                    .first()
                    .and_then(|station| station.vertex.as_ref());
                let start = vertex.and_then(|vertex| {
                    let mut selections = group.selections.iter();
                    selections.find_map(|selection| {
                        meeting_faces(self.hops(&selection.id), &selection.references, vertex)
                    })
                });
                RadiusGroup {
                    edges,
                    stations: group.stations,
                    start,
                }
            })
            .collect();
        StoredEdges {
            native: compact_edge_selection_set_value(&operands),
            radii,
            edges: operands
                .into_iter()
                .map(|vector| Stored {
                    hops: self.hops(&vector.id),
                    path: compact_edge_path_value(vector),
                    owner: vector.terminal_feature_ref.as_deref(),
                    producers: &vector.producer_feature_refs,
                })
                .collect(),
        }
    }

    pub(in crate::design_v11) fn paths(
        &self,
        paths: &[Vec<FeatureInputComponentPathEntry>],
    ) -> Vec<Stored<'_>> {
        paths
            .iter()
            .map(|path| {
                let owner = component_path_terminal_feature(path, &self.features);
                let lane = self.lane(|lane| {
                    lane.surface_selections
                        .iter()
                        .any(|face| face.components == *path)
                });
                let hops = lane.map_or(&[][..], |lane| {
                    matching_path_hops(
                        path,
                        lane.surface_selections
                            .iter()
                            .map(|face| (face.components.as_slice(), self.hops(&face.id))),
                    )
                });
                Stored {
                    hops,
                    path: compact_surface_selection_value(path),
                    owner: owner.and_then(|owner| Some(self.records.get(&owner)?.id.as_str())),
                    producers: &[],
                }
            })
            .collect()
    }

    pub(in crate::design_v11) fn face(&self, id: &str) -> Option<Stored<'_>> {
        let mut vectors = self.lanes.iter().flat_map(|lane| &lane.surface_selections);
        let vector = vectors.find(|vector| vector.id == id)?;
        Some(self.stored(vector))
    }

    fn stored<'s>(&'s self, vector: &'s FeatureInputSurfaceSelection) -> Stored<'s> {
        Stored {
            hops: self.hops(&vector.id),
            path: compact_surface_selection_value(&vector.components),
            owner: vector.terminal_feature_ref.as_deref(),
            producers: &vector.producer_feature_refs,
        }
    }

    pub(in crate::design_v11) fn faces(&self, record: &records::Feature) -> Vec<Stored<'_>> {
        let owns = |vector: &&FeatureInputSurfaceSelection| vector.feature_ref == record.id;
        let Some(lane) =
            self.lane(|lane| lane.surface_selections.iter().any(|vector| owns(&vector)))
        else {
            return Vec::new();
        };
        let mut owned = lane
            .surface_selections
            .iter()
            .filter(owns)
            .collect::<Vec<_>>();
        owned.sort_by_key(|vector| vector.offset);
        owned
            .into_iter()
            .map(|vector| self.stored(vector))
            .collect()
    }

    pub(in crate::design_v11) fn hole_start_on_sketch(
        &self,
        position: &records::Feature,
    ) -> Option<HoleStartCandidate> {
        let (lane, span) = self.object_span(position)?;
        let exact = self.objects.witnessed.exact_profiles;
        let stopped_inside = exact
            .walk_stop(&lane.id)
            .is_some_and(|stop| span.contains(&stop.at));

        if let Some(plane) = crate::resolved_features::holes::pointed_plane(
            exact.planes(&lane.id),
            span.start,
            span.end,
        ) {
            let face_refs = exact.face_refs(&lane.id);
            let mut refs = exact
                .plane_face_refs(&lane.id, plane.start)
                .map(|indices| {
                    indices
                        .iter()
                        .filter_map(|&idx| face_refs.get(idx))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for fr in face_refs {
                if fr.start >= plane.start
                    && fr.end <= plane.end
                    && !refs.iter().any(|existing| existing.marker == fr.marker)
                {
                    refs.push(fr);
                }
            }
            if !refs.is_empty() {
                if let Some(candidate) = unique_walked_face_candidate(self.histories, &refs) {
                    return Some(candidate);
                }
            } else if let Some(datum) = plane
                .feature
                .and_then(|fid| self.record_of_source(fid))
                .filter(|record| is_datum_plane_record(record))
            {
                return Some(HoleStartCandidate::Datum(datum.id.clone()));
            }
        }

        let walked_in_range = exact
            .face_refs(&lane.id)
            .iter()
            .filter(|fr| fr.start >= span.start && fr.end <= span.end)
            .collect::<Vec<_>>();
        if !walked_in_range.is_empty() {
            if let Some(HoleStartCandidate::Face { hops, owner, .. }) =
                unique_walked_face_candidate(self.histories, &walked_in_range)
            {
                return Some(HoleStartCandidate::Face {
                    hops,
                    owner,
                    stopped_inside,
                });
            }
        }
        self.plane_face_marker_start(position, lane, span)
    }

    pub(in crate::design_v11) fn hole_start_plane_marker(
        &self,
        position: &records::Feature,
    ) -> Option<HoleStartCandidate> {
        let (lane, span) = self.object_span(position)?;
        self.plane_face_marker_start(position, lane, span)
    }

    /// The bytes from the name of the object of `record` to the start of the
    /// next object, which can be one that stands in place in it, and the lane
    /// that holds them.
    fn object_span(&self, record: &records::Feature) -> Option<(&FeatureInputLane, Range<usize>)> {
        let lane = self.lane(|lane| {
            self.lane_objects(lane)
                .is_some_and(|objects| objects.names().of(record).is_some())
        })?;
        let span = self.lane_objects(lane)?.span(record)?;
        Some((lane, span))
    }

    /// The bytes of the object of `record` itself, before, between and after
    /// the features that stand in place in it, and the lane that holds them.
    fn object_spans(
        &self,
        record: &records::Feature,
    ) -> Option<(&FeatureInputLane, Vec<Range<usize>>)> {
        let (lane, span) = self.object_span(record)?;
        let objects = self.lane_objects(lane)?;
        let next = |at| objects.next_start(at).unwrap_or(lane.native_payload.len());
        let exact = self.objects.witnessed.exact_profiles;
        let own = |source| exact.own_spans(&lane.id, source, span.clone(), next);
        let spans = record.source_value().map(own);
        Some((lane, spans.unwrap_or_else(|| vec![span])))
    }

    /// What `read` gives for the first span of the object of `record` that
    /// holds it.
    pub(in crate::design_v11) fn held<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &str, &Range<usize>) -> Option<T>,
    ) -> Option<T> {
        let (lane, spans) = self.object_spans(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        spans.iter().find_map(|span| read(exact, &lane.id, span))
    }

    /// The first list with a member that `read` gives for the spans of the
    /// object of `record`, else what it gives for the first span.
    pub(in crate::design_v11) fn held_list<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &str, &Range<usize>) -> Option<Vec<T>>,
    ) -> Option<Vec<T>> {
        let (lane, spans) = self.object_spans(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        let lists = spans.iter().map(|span| read(exact, &lane.id, span));
        let mut lists = lists.collect::<Vec<_>>();
        let filled = |list: &Option<Vec<T>>| list.as_ref().is_some_and(|list| !list.is_empty());
        let place = lists.iter().position(filled).unwrap_or(0);
        lists.swap_remove(place)
    }

    /// The first list that `read` gives for the spans of the object of
    /// `record` and that has a member.
    pub(in crate::design_v11) fn listed<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &str, &Range<usize>) -> &'s [T],
    ) -> &'s [T] {
        let read = |exact: &'s ExactProfiles, lane: &str, span: &Range<usize>| {
            Some(read(exact, lane, span)).filter(|list| !list.is_empty())
        };
        self.held(record, read).unwrap_or_default()
    }

    pub(in crate::design_v11) fn named<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &str, &str) -> Option<T>,
    ) -> Option<T> {
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| read(exact, &lane.id, &record.name).is_some())?;
        read(exact, &lane.id, &record.name)
    }

    pub(in crate::design_v11) fn by_source<'s, T: Clone + PartialEq>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &str, u32) -> Option<T>,
    ) -> Option<T> {
        let exact = self.objects.witnessed.exact_profiles;
        let feature = record.source_value()?;
        self.settled(record, |lane| read(exact, &lane.id, feature))
    }

    /// What `record` holds in the streams that `read` finds it in, as their vote settles it.
    fn settled<T: Clone + PartialEq>(
        &self,
        record: &records::Feature,
        read: impl Fn(&FeatureInputLane) -> Option<T>,
    ) -> Option<T> {
        let readings: Vec<_> = self
            .lanes
            .iter()
            .filter_map(|lane| Some((lane, Some(read(lane)?))))
            .collect();
        self.votes.settle(record.id.clone(), &readings)
    }

    /// The readings of the stream of the active configuration, where it has one, else all.
    fn of_active<'s, T>(&self, readings: Vec<(&'s FeatureInputLane, &'s T)>) -> Vec<&'s T> {
        let active = readings.iter().any(|(lane, _)| self.votes.is_active(lane));
        readings
            .into_iter()
            .filter(|(lane, _)| !active || self.votes.is_active(lane))
            .map(|(_, reading)| reading)
            .collect()
    }

    pub(in crate::design_v11) fn exact_in_span<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl FnOnce(&'s ExactProfiles, &str, &Range<usize>) -> Option<T>,
    ) -> Option<T> {
        let (lane, span) = self.object_span(record)?;
        read(self.objects.witnessed.exact_profiles, &lane.id, &span)
    }

    fn plane_face_marker_start(
        &self,
        position: &records::Feature,
        lane: &FeatureInputLane,
        span: Range<usize>,
    ) -> Option<HoleStartCandidate> {
        let is_3d_sketch = position.input_class.as_deref() == Some("mo3DProfileFeature_c")
            || position.xml_tag == "3DSketch";
        if is_3d_sketch {
            return None;
        }
        let exact = self.objects.witnessed.exact_profiles;
        let known = exact.known_tags(&lane.id);
        let markers = post_stop_plane_face_markers(lane, span.start, span.end, known);
        if !markers.is_empty() {
            let [marker] = markers.as_slice() else {
                return None;
            };
            let offset = u64::try_from(*marker).ok()?;
            let hops = self.hops.by_offset.get(&(lane.id.clone(), offset))?.clone();
            let first = hops.first()?.clone();
            let owner = first
                .get(1)
                .and_then(|&fid| self.record_of_source(fid))
                .map(|record| record.id.clone());
            return Some(HoleStartCandidate::Face {
                hops: vec![first],
                owner,
                stopped_inside: false,
            });
        }
        let no_planes = HashMap::new();
        let plane_frames = self
            .objects
            .plane_frames
            .get(&lane.id)
            .unwrap_or(&no_planes);
        let datum =
            crate::resolved_features::compact_reference_planes::CompactReferencePlaneIndex::new(
                &lane.native_payload,
            )
            .profile_declared_source([span.start, span.start, span.end], plane_frames)
            .and_then(|source| source.feature(plane_frames))
            .and_then(|feature| self.record_of_source(feature))?;
        is_datum_plane_record(datum).then(|| HoleStartCandidate::Datum(datum.id.clone()))
    }
}

pub(in crate::design_v11) enum HoleStartCandidate {
    Face {
        hops: Vec<Vec<u32>>,
        owner: Option<String>,
        stopped_inside: bool,
    },
    Datum(String),
}

fn is_datum_plane_record(record: &records::Feature) -> bool {
    record.input_class.as_deref() == Some("moRefPlane_c") || record.xml_tag == "RefPlane"
}

fn unique_walked_face_candidate(
    histories: &[records::FeatureHistory],
    refs: &[&crate::carchive::reader::WalkedFaceReference],
) -> Option<HoleStartCandidate> {
    let mut unique: Option<Vec<u32>> = None;
    for fr in refs {
        let first = fr
            .hops
            .first()
            .and_then(crate::carchive::reader::WalkedFaceHop::list)?;
        match &unique {
            Some(prev) if prev != &first => return None,
            Some(_) => {}
            None => unique = Some(first),
        }
    }
    let list = unique?;
    let owner = list
        .get(1)
        .and_then(|&fid| super::record_of_source(histories, fid))
        .map(|record| record.id.clone());
    Some(HoleStartCandidate::Face {
        hops: vec![list],
        owner,
        stopped_inside: false,
    })
}

fn collect_lane_sketch_plane_markers(
    lane: &FeatureInputLane,
    histories: &[records::FeatureHistory],
    known: Option<&HashMap<u16, String>>,
) -> Vec<u64> {
    let objects = FeatureObjects::new(histories, lane);
    let mut markers = Vec::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        if feature.xml_tag != "Sketch" {
            continue;
        }
        if lane
            .surface_selections
            .iter()
            .any(|s| s.feature_ref == feature.id)
        {
            continue;
        }
        let Some(span) = objects.span(feature) else {
            continue;
        };
        for marker in post_stop_plane_face_markers(lane, span.start, span.end, known) {
            if let Ok(offset) = u64::try_from(marker) {
                markers.push(offset);
            }
        }
    }
    markers.sort_unstable();
    markers.dedup();
    markers
}

fn post_stop_plane_face_markers(
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Vec<usize> {
    const PLANE_LOOKBACK: usize = 450;
    const INLINE_FACE_REF: &[u8] = b"\xff\xff\x01\x00\x0b\x00moFaceRef_c";
    const REFPLN_TRAILER: &[u8] = &[1, 0, 0, 0, 0, 0, 0, 0];
    let payload = &lane.native_payload;
    let slice_end = end.min(payload.len());
    let mut markers = Vec::new();
    for marker in component_vector_markers(payload, start..slice_end) {
        let Some(h) = marker.checked_sub(20) else {
            continue;
        };
        if h < start
            || h.checked_add(8).and_then(|end_h| payload.get(h..end_h))
                != Some(&[1, 0, 0, 0, 0, 0, 0, 0])
            || component_vector_at(payload, marker).is_none()
        {
            continue;
        }
        let inline_face_ref = h
            .checked_sub(INLINE_FACE_REF.len())
            .filter(|&from| from >= start)
            .and_then(|from| payload.get(from..h))
            == Some(INLINE_FACE_REF);
        let tag_before = class_tag_before(payload, h)
            .filter(|&(_, at)| at >= start)
            .map(|(index, _)| index);
        if !inline_face_ref && tag_before.is_none() {
            continue;
        }
        if let (Some(classes), Some(tag)) = (classes, tag_before) {
            if let Some(known_name) = u16::try_from(tag).ok().and_then(|tag| classes.get(&tag)) {
                if known_name != "moFaceRef_c" {
                    continue;
                }
            }
        }
        let lookback_start = marker
            .checked_sub(PLANE_LOOKBACK)
            .map_or(start, |lb| lb.max(start));
        let tag_end = h.checked_sub(1).unwrap_or(lookback_start);
        let has_known_plane_context = lane.classes.iter().any(|c| {
            usize::try_from(c.offset).is_ok_and(|off| (lookback_start..h).contains(&off))
                && matches!(
                    c.name.as_str(),
                    "moCompRefPlane_c" | "moFaceRefPlnData_c" | "moCompFace_c"
                )
        }) || classes.is_some_and(|classes| {
            (lookback_start..tag_end).any(|pos| {
                class_tag_at(payload, pos)
                    .and_then(|(index, _)| classes.get(&u16::try_from(index).ok()?))
                    .is_some_and(|name| {
                        matches!(name.as_str(), "moCompRefPlane_c" | "moFaceRefPlnData_c")
                    })
            })
        });
        let body_before_tag = if inline_face_ref {
            h.checked_sub(INLINE_FACE_REF.len()).unwrap_or(h)
        } else {
            h.checked_sub(2).unwrap_or(h)
        };
        let has_room_24 = start
            .checked_add(24)
            .is_some_and(|min| body_before_tag >= min);
        let compface_in_refplane = has_room_24 && {
            let win_start = body_before_tag
                .checked_sub(96)
                .map_or(start, |w| w.max(start));
            let window = payload.get(win_start..body_before_tag).unwrap_or_default();
            window.ends_with(&[0; 16])
                && window
                    .windows(REFPLN_TRAILER.len())
                    .any(|w| w == REFPLN_TRAILER)
                && window.windows(4).any(|w| w == [2, 0, 0, 0])
        };
        let trailer_in_planetrailer = has_room_24 && {
            let win_start = body_before_tag
                .checked_sub(72)
                .map_or(start, |w| w.max(start));
            let window = payload.get(win_start..body_before_tag).unwrap_or_default();
            window.ends_with(&[0; 16]) && window.windows(12).any(|w| w == [0xff; 12])
        };
        if has_known_plane_context || compface_in_refplane || trailer_in_planetrailer {
            markers.push(marker);
        }
    }
    markers
}

fn matching_path_hops<'a>(
    path: &[FeatureInputComponentPathEntry],
    candidates: impl Iterator<Item = (&'a [FeatureInputComponentPathEntry], &'a [Vec<u32>])>,
) -> &'a [Vec<u32>] {
    let matches = candidates.filter(|(candidate, hops)| *candidate == path && !hops.is_empty());
    sole::unanimous(matches.map(|(_, hops)| hops)).unwrap_or_default()
}

fn meeting_faces(
    hops: &[Vec<u32>],
    references: &[Vec<FeatureInputComponentPathEntry>],
    vertex: &[FeatureInputComponentPathEntry],
) -> Option<[Vec<u32>; 3]> {
    let [first, second, ends @ ..] = hops else {
        return None;
    };
    let [_, _, end_references @ ..] = references else {
        return None;
    };
    if ends.len() != end_references.len() {
        return None;
    }
    let (end, _) = sole::sole(
        ends.iter()
            .zip(end_references)
            .filter(|(_, reference)| reference.as_slice() == vertex),
    )?;
    Some([first.clone(), second.clone(), end.clone()])
}

/// The curve records of `sketch` in `lane` that the chain identifiers `chain`
/// name, in the order of the chain. `None` where an identifier names no curve or
/// several.
fn chain_curves<'l>(
    lane: &'l FeatureInputLane,
    chain: &[u32],
    sketch: &records::Feature,
) -> Option<Vec<&'l str>> {
    let curves = chain.iter().map(|identifier| {
        sole::sole(lane.sketch_entities.iter().filter(|marker| {
            marker.feature_ref.as_deref() == Some(sketch.id.as_str())
                && crate::resolved_features::sketch_lists::chain_identifier(
                    &lane.native_payload,
                    marker.offset(),
                ) == Some(*identifier)
        }))
    });
    curves
        .map(|marker| marker.map(crate::records::SketchInputEntity::id))
        .collect()
}

/// Whether the sketch feature `owner` owns a marker of `lane`.
fn holds_sketch(lane: &FeatureInputLane, owner: &str) -> bool {
    let mut markers = lane.sketch_entities.iter();
    markers.any(|marker| marker.feature_ref.as_deref() == Some(owner))
}

/// The chain identifier and the record of each curve of the sketch feature `owner`. Where the
/// stream of `lane` names a sketch object that another one of `lanes` holds, the curves stand
/// there.
fn owned_curves<'a>(
    lane: &'a FeatureInputLane,
    lanes: &'a [FeatureInputLane],
    owner: &str,
) -> Vec<(u32, &'a str)> {
    let lanes = if holds_sketch(lane, owner) {
        std::slice::from_ref(lane)
    } else {
        lanes
    };
    let curves = lanes.iter().flat_map(|lane| {
        let owned = lane.sketch_entities.iter();
        let owned = owned.filter(|marker| marker.feature_ref.as_deref() == Some(owner));
        owned.filter_map(|marker| {
            let payload = &lane.native_payload;
            let offset = marker.offset();
            let identifier =
                crate::resolved_features::sketch_lists::chain_identifier(payload, offset)?;
            Some((identifier, marker.id()))
        })
    });
    curves.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolved_features::stream_votes::StreamVotes;
    use cadmpeg_test_support::bytes::push_fields;

    /// `docs/formats/sldprt.md`, "Sketch objects": a profile feature can name a sketch object that
    /// stands in the `Config-N` stream.
    #[test]
    fn the_curves_of_a_sketch_in_another_stream_keep_their_identifiers() {
        use crate::records::SketchInputKind;
        use crate::test_support::records::feature_lane;
        use crate::test_support::sketch_records::{framed_line_sketch, lane_marker};

        let points = [[0.0, 0.0], [0.01, 0.0], [0.0, 0.01]];
        let (mut payload, _, lines) = framed_line_sketch(&points, &[(0, 1, 4), (1, 2, 4)]);
        let line = usize::try_from(lines[1]).unwrap();
        payload[line - 8..line - 4].copy_from_slice(&24_u32.to_le_bytes());
        let mut holder = feature_lane("config", payload);
        let kind = SketchInputKind::LineOrCircle;
        holder.sketch_entities = vec![lane_marker("line", "sketch", 0, lines[1], kind, None)];
        let lanes = [feature_lane("resolved", Vec::new()), holder];
        assert_eq!(owned_curves(&lanes[0], &lanes, "sketch"), [(24, "line")]);
        assert_eq!(owned_curves(&lanes[1], &lanes, "sketch"), [(24, "line")]);
        assert_eq!(owned_curves(&lanes[0], &lanes, "other"), []);
    }

    #[test]
    fn a_sketch_plane_face_of_more_than_64_cells_is_marked() {
        let mut payload = vec![0; 24];
        push_fields(&mut payload, "ff*12 00*16 u16:0x8032 u64:1");
        for value in [70u32, 0x0200, 0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        let marker = payload.len();
        payload.extend(crate::layout::identity_reference_header::MARKER_VALUE);
        payload.resize(marker + 18 + 70 * 20, 0);
        let lane = crate::test_support::records::feature_lane("lane", payload);
        let end = lane.native_payload.len();
        assert_eq!(post_stop_plane_face_markers(&lane, 0, end, None), [marker]);
    }

    #[test]
    fn path_hops_require_matching_components_and_consistent_faces() {
        let path = |local| {
            vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }]
        };
        let neutral = path(3);
        let drafted = path(8);
        let bottom = vec![vec![74, 9, 100, 0, 3]];
        let side = vec![vec![74, 9, 100, 0, 8]];
        let candidates = [
            (neutral.as_slice(), bottom.as_slice()),
            (drafted.as_slice(), side.as_slice()),
        ];
        assert_eq!(matching_path_hops(&neutral, candidates.into_iter()), bottom);
        assert_eq!(matching_path_hops(&drafted, candidates.into_iter()), side);
        assert!(matching_path_hops(&path(9), candidates.into_iter()).is_empty());
        let mut other_instance = neutral.clone();
        other_instance[0].instance = Some(2);
        assert!(matching_path_hops(&other_instance, candidates.into_iter()).is_empty());
        let mut other_type = neutral.clone();
        other_type[0].type_signature = [1; 12].into();
        assert!(matching_path_hops(&other_type, candidates.into_iter()).is_empty());
        assert!(matching_path_hops(
            &neutral,
            [
                (neutral.as_slice(), bottom.as_slice()),
                (neutral.as_slice(), side.as_slice())
            ]
            .into_iter()
        )
        .is_empty());
        assert_eq!(
            matching_path_hops(&neutral, [candidates[0], candidates[0]].into_iter()),
            bottom
        );
    }

    #[test]
    fn an_endpoint_reference_names_the_face_at_its_end_of_the_edge() {
        let path = |local| {
            vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }]
        };
        let list = |local| vec![74, 9, 100, 0, local];
        let hops = [3, 2, 4, 6].map(list);
        let references = [3, 2, 4, 6].map(path);
        let meeting = |vertex| meeting_faces(&hops, &references, &path(vertex));
        assert_eq!(meeting(4), Some([3, 2, 4].map(list)));
        assert_eq!(meeting(6), Some([3, 2, 6].map(list)));
        assert_eq!(meeting(3), None);
        assert_eq!(meeting(9), None);
        assert_eq!(meeting_faces(&hops[..3], &references, &path(4)), None);
        assert_eq!(meeting_faces(&[], &references, &path(4)), None);
        let looped = [3, 2, 4, 4].map(path);
        assert_eq!(meeting_faces(&hops, &looped, &path(4)), None);
    }

    #[test]
    fn walked_face_candidate_skips_document_node_sharing_source_id() {
        let mut node = crate::test_support::records::history_feature(
            "node-5",
            "Comments",
            "CommentsFolder",
            Some("moCommentsFolder_c"),
        );
        node.source_id = Some(crate::records::FeatureSource::try_from("5").unwrap());
        let mut feature = crate::test_support::records::history_feature(
            "feat-5",
            "Boss-Extrude1",
            "Extrusion",
            Some("moExtrusion_c"),
        );
        feature.source_id = Some(crate::records::FeatureSource::try_from("5").unwrap());
        let histories = vec![crate::records::FeatureHistory {
            id: "parent".to_owned(),
            part_name: None,
            properties: std::collections::BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![node, feature],
        }];
        let fr = crate::carchive::reader::WalkedFaceReference {
            marker: 0,
            start: 0,
            end: 0,
            hops: vec![crate::carchive::reader::WalkedFaceHop {
                class: "moFromSktEntSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: vec![3, 0, 0, 0],
                wraps: None,
            }],
        };
        let Some(HoleStartCandidate::Face { owner, .. }) =
            unique_walked_face_candidate(&histories, &[&fr])
        else {
            panic!("expected face candidate");
        };
        assert_eq!(owner.as_deref(), Some("feat-5"));
    }

    /// Reads `record` 5 over two streams, the second one of the active configuration.
    fn with_active_second<T>(
        exact: &ExactProfiles,
        read: impl FnOnce(&crate::design_v11::read::Read<'_>, &records::Feature) -> T,
    ) -> T {
        let lanes = [("a", "0"), ("b", "1")].map(|(id, slot)| records::FeatureInputLane {
            configuration: Some(slot.to_owned()),
            ..crate::test_support::history::bare_lane(id)
        });
        let histories = [crate::test_support::history::history(vec![
            crate::test_support::history::classed_feature("before", 2, None),
            crate::test_support::history::classed_feature("record", 5, None),
        ])];
        let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let objects = crate::design_v11::read::objects::Objects::read(
            &ctx,
            &[],
            &histories,
            &lanes,
            (None, None, None),
            crate::design_v11::Witnessed {
                patterns: &patterns,
                exact_profiles: exact,
            },
            &mut StreamVotes::default(),
        )
        .expect("the objects");
        let datums = crate::resolved_features::datums::Datums::default();
        let hops = Hops {
            active: Some(1),
            ..Hops::default()
        };
        let reading = crate::design_v11::read::Read::new(
            &histories,
            &lanes,
            &datums,
            &datums,
            hops,
            objects,
            cadmpeg_ir::units::Tolerances::default(),
        );
        read(&reading, &histories[0].features[1])
    }

    #[test]
    fn the_stream_of_the_active_configuration_gives_the_children_of_a_feature() {
        let mut exact = ExactProfiles::default();
        for (lane, child) in [("a", 1), ("b", 2)] {
            crate::test_support::carchive::walk_of(&mut exact, lane).feature_children =
                vec![(5, vec![child])];
        }
        with_active_second(&exact, |read, record| {
            assert_eq!(read.walked_children(record), [2]);
        });
    }

    #[test]
    fn the_stream_of_the_active_configuration_gives_the_measured_points() {
        let mut exact = ExactProfiles::default();
        for (lane, value) in [("a", 1.0), ("b", 2.0)] {
            exact.set_measured_lengths(
                lane,
                vec![crate::resolved_features::setbacks::MeasuredLength {
                    name: "D1".to_owned(),
                    object: 3,
                    start: [0.0; 3],
                    end: [value, 0.0, 0.0],
                    value,
                }],
            );
        }
        with_active_second(&exact, |read, record| {
            let values = read.measured(record, "D1");
            assert_eq!(
                values.iter().map(|length| length.value).collect::<Vec<_>>(),
                [2.0]
            );
        });
    }
}

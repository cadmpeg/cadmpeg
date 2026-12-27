// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores.

use std::collections::HashMap;
use std::ops::Range;

use super::Read;
use crate::carchive::reader::WalkedSelection;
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
use crate::resolved_features::hops::selection_hops_with;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::projections::{
    chamfer_record_edges, operand_selections, variable_fillet_radius_groups, RadiusStation,
};
use crate::resolved_features::scalars::FeatureObjects;
use crate::resolved_features::selections::{component_vector_at, component_vector_markers};
use crate::resolved_features::side_generators::LaneTagClasses;
use crate::resolved_features::stream_votes::StreamVotes;
use crate::resolved_features::terminations::{compact_surface_selection_value, WalkedFace};
use crate::sole;
use crate::word::{is_class_token, CLASS_TAG_BIT};
use cadmpeg_core::decode::u64_from_index;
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
        self.held(record, |exact, lane, span| exact.flex(&lane.id, span))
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
        let votes = StreamVotes::new(self.hops.active);
        let mode = votes.decided(&all).copied();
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
        let exact = self.objects.witnessed.exact_profiles;
        let walked = |lane: &FeatureInputLane| exact.sweep(&lane.id, &record.name);
        self.lane(|lane| walked(lane).is_some()).and_then(walked)
    }

    pub(in crate::design_v11) fn sweep_sources(
        &self,
        record: &records::Feature,
    ) -> [Option<&'_ records::Feature>; 2] {
        let Some(sweep) = self.walked_sweep(record) else {
            return [None, None];
        };
        [sweep.section, sweep.path].map(|source| self.record_beside(record, source?))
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

    pub(in crate::design_v11) fn sweep_chain(
        &self,
        record: &records::Feature,
        sketch: &records::Feature,
    ) -> Option<Vec<&str>> {
        let exact = self.objects.witnessed.exact_profiles;
        let walked = |lane: &FeatureInputLane| exact.sweep(&lane.id, &record.name);
        let lane = self.lane(|lane| walked(lane).is_some())?;
        chain_curves(lane, walked(lane)?.chain.as_ref()?, sketch)
    }

    /// The parts of its sketch that the profile feature `record` takes, with the
    /// chain identifier and the record of each curve of the sketch `base`.
    pub(in crate::design_v11) fn taken_parts(
        &self,
        record: &records::Feature,
        base: &records::Feature,
    ) -> Option<(&WalkedSelection, Vec<(u32, &str)>)> {
        let exact = self.objects.witnessed.exact_profiles;
        let own = |marker: &&records::SketchInputEntity| {
            marker.feature_ref.as_deref() == Some(base.id.as_str())
        };
        let selection = |lane: &FeatureInputLane| exact.selection(&lane.id, &record.name);
        let holds =
            |lane: &FeatureInputLane| lane.sketch_entities.iter().any(|marker| own(&marker));
        let lane = self
            .lane(|lane| holds(lane) && selection(lane).is_some())
            .or_else(|| self.lane(|lane| selection(lane).is_some()))?;
        let curves = lane
            .sketch_entities
            .iter()
            .filter(own)
            .filter_map(|marker| {
                let identifier = crate::resolved_features::sketch_lists::chain_identifier(
                    &lane.native_payload,
                    marker.offset(),
                )?;
                Some((identifier, marker.id()))
            });
        Some((selection(lane)?, curves.collect()))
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
            Some((sketch, chain_curves(lane, &guide.curves, sketch)?))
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

    pub(in crate::design_v11) fn thread(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedThread> {
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.thread(&lane.id, &record.name).is_some())?;
        exact.thread(&lane.id, &record.name)
    }

    pub(in crate::design_v11) fn thread_pitch(&self, record: &records::Feature) -> Option<f64> {
        let values = self.held(record, |exact, lane, span| {
            exact.thread_values(&lane.id, span)
        })?;
        (values.per_mm.to_bits() != 1.0_f64.to_bits()).then(|| values.per_mm.recip())
    }

    /// The face at which the turn of the revolution `record` ends.
    pub(in crate::design_v11) fn turn_face(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedEntity> {
        self.held(record, |exact, lane, span| exact.turn_face(&lane.id, span))
    }

    pub(in crate::design_v11) fn turn_end(&self, record: &records::Feature) -> Option<u32> {
        self.held(record, |exact, lane, span| exact.turn_end(&lane.id, span))
    }

    /// The motion that the object of `record`, a move or copy of bodies, states.
    pub(in crate::design_v11) fn body_motion(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::BodyMotion> {
        self.held(record, |exact, lane, span| {
            exact.body_motion(&lane.id, span)
        })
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
        self.held(record, |exact, lane, span| exact.thin_wall(&lane.id, span))
    }

    pub(in crate::design_v11) fn walked_chamfer(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedChamfer> {
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.chamfer(&lane.id, &record.name).is_some())?;
        exact.chamfer(&lane.id, &record.name)
    }

    /// The turn words of the helix `record`.
    pub(in crate::design_v11) fn helix_words(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::reader::HelixWords> {
        let exact = self.objects.witnessed.exact_profiles;
        let feature = record.source_value()?;
        let words = |lane: &records::FeatureInputLane| exact.helix(&lane.id, feature);
        words(self.lane(|lane| words(lane).is_some())?)
    }

    pub(in crate::design_v11) fn loft_merge(&self, record: &records::Feature) -> Option<u32> {
        let exact = self.objects.witnessed.exact_profiles;
        let merge = |lane: &records::FeatureInputLane| exact.loft_merge(&lane.id, &record.name);
        merge(self.lane(|lane| merge(lane).is_some())?)
    }

    /// The references of the plane `record` that constraints place, as the
    /// archive walk read them.
    pub(in crate::design_v11) fn plane_references(
        &self,
        record: &records::Feature,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        let exact = self.objects.witnessed.exact_profiles;
        let held = |lane: &records::FeatureInputLane| {
            exact.plane_references(&lane.id, &record.name).is_some()
        };
        exact.plane_references(&self.lane(held)?.id, &record.name)
    }

    /// The reference that places the point `record`.
    pub(in crate::design_v11) fn point_reference(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedPoint> {
        self.held(record, |exact, lane, span| {
            exact.point_reference(&lane.id, span)
        })
    }

    /// What the object of the fill pattern `record` holds.
    pub(in crate::design_v11) fn fill(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedFill> {
        self.held(record, |exact, lane, span| exact.fill(&lane.id, span))
    }

    /// The mirror plane that the object of the mirror `record` holds.
    pub(in crate::design_v11) fn mirror(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedMirror> {
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.mirror(&lane.id, &record.name).is_some())?;
        exact.mirror(&lane.id, &record.name)
    }

    /// The references that place the plane object that the mirror `record` names.
    pub(in crate::design_v11) fn mirror_plane_references(
        &self,
        record: &records::Feature,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        let crate::carchive::reader::WalkedEntity::Datum(number) = &self.mirror(record)?.plane
        else {
            return None;
        };
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.mirror(&lane.id, &record.name).is_some())?;
        exact.numbered_plane(&lane.id, *number)
    }

    pub(in crate::design_v11) fn flat_face(&self, record: &records::Feature) -> Option<&Vec<u32>> {
        let exact = self.objects.witnessed.exact_profiles;
        let lane = self.lane(|lane| exact.flat_face(&lane.id, &record.name).is_some())?;
        exact.flat_face(&lane.id, &record.name)
    }

    pub(in crate::design_v11) fn reference_lists(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::references::ReferenceList] {
        self.listed(record, |exact, lane, span| {
            exact.reference_lists(&lane.id, span)
        })
    }

    pub(in crate::design_v11) fn mesh_source(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::reader::MeshSource> {
        let (lane, ..) = self.object_span(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        exact.mesh_source(&lane.id, record.source_value()?)
    }

    pub(in crate::design_v11) fn walked_lines(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::reader::WalkedLine] {
        self.listed(record, |exact, lane, span| exact.lines(&lane.id, span))
    }

    pub(in crate::design_v11) fn combine_word(&self, record: &records::Feature) -> Option<u32> {
        self.held(record, |exact, lane, span| {
            exact.combine_word(&lane.id, span)
        })
    }

    pub(in crate::design_v11) fn curve_contacts(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::reader::WalkedCurveContact] {
        self.listed(record, |exact, lane, span| {
            exact.curve_contacts(&lane.id, span)
        })
    }

    /// The bodies that the object of `record` selects, each by a face of it.
    /// The form, the tools and the faces of the split line `record`.
    pub(in crate::design_v11) fn split_line(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedSplitLine> {
        let exact = self.objects.witnessed.exact_profiles;
        let feature = record.source_value()?;
        let mut lanes = self.lanes.iter();
        lanes.find_map(|lane| exact.split_line(&lane.id, feature))
    }

    /// The operands of the wrap `record` that the archive walk read.
    pub(in crate::design_v11) fn wrap(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedWrap> {
        let exact = self.objects.witnessed.exact_profiles;
        let feature = record.source_value()?;
        let mut lanes = self.lanes.iter();
        lanes.find_map(|lane| exact.wrap(&lane.id, feature))
    }

    /// The operands of the draft `record` that the archive walk read.
    pub(in crate::design_v11) fn draft(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::reader::WalkedDraft> {
        let exact = self.objects.witnessed.exact_profiles;
        let feature = record.source_value()?;
        let mut lanes = self.lanes.iter();
        lanes.find_map(|lane| exact.draft(&lane.id, feature))
    }

    /// The closing words of the object of the surface feature `record`.
    pub(in crate::design_v11) fn surface_words(
        &self,
        record: &records::Feature,
    ) -> Option<crate::carchive::surface_words::SurfaceWords> {
        self.held(record, |exact, lane, span| {
            exact.surface_words(&lane.id, span)
        })
    }

    /// What the object of the face move `record` holds.
    pub(in crate::design_v11) fn face_move(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::face_moves::FaceMove> {
        self.held(record, |exact, lane, span| exact.face_move(&lane.id, span))
    }

    /// What the object of the cut by a surface `record` holds.
    pub(in crate::design_v11) fn surface_cut(
        &self,
        record: &records::Feature,
    ) -> Option<&crate::carchive::surface_cuts::SurfaceCut> {
        self.held(record, |exact, lane, span| {
            exact.surface_cut(&lane.id, span)
        })
    }

    /// The boxes of the pieces that the object of `record` holds after its
    /// lists of references, in stream order.
    pub(in crate::design_v11) fn kept_pieces(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::surface_words::PieceBox] {
        let Some(from) = self.reference_lists(record).last().map(|list| list.at) else {
            return &[];
        };
        self.listed(record, |exact, lane, span| {
            let after = from.clamp(span.start, span.end)..span.end;
            exact.piece_boxes(&lane.id, &after)
        })
    }

    pub(in crate::design_v11) fn walked_bodies(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        self.held_list(record, |exact, lane, span| exact.bodies(&lane.id, span))
    }

    pub(in crate::design_v11) fn walked_children(&self, record: &records::Feature) -> Vec<u32> {
        let exact = self.objects.witnessed.exact_profiles;
        let Some(number) = record.source_value() else {
            return Vec::new();
        };
        let lanes = self.lanes.iter();
        let mut children = lanes.map(|lane| exact.children(&lane.id, number));
        let children = children.find(|children| !children.is_empty());
        children.unwrap_or_default().to_vec()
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

    pub(in crate::design_v11) fn walked_faces(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let faces = self.held_list(record, |exact, lane, span| {
            exact.entities_in(&lane.id, span)
        })?;
        faces.iter().all(|face| face.names_face()).then_some(faces)
    }

    /// The faces that the object of the deform or freeform `record` names. It
    /// names curves and points too.
    pub(in crate::design_v11) fn deformed_faces(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let (lane, span) = self.object_span(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        exact.faces_among(&lane.id, &span)
    }

    /// The faces that the object of the face deletion `record` names. The edges
    /// around them can follow.
    pub(in crate::design_v11) fn deleted_faces(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let (lane, span) = self.object_span(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        exact.first_faces(&lane.id, &span)
    }

    /// What the components of the object of `record` name, in stream order. `None`
    /// where it has none, or one that the walk did not read.
    pub(in crate::design_v11) fn components(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let components = self.held_list(record, |exact, lane, span| {
            exact.entities_in(&lane.id, span)
        })?;
        (!components.is_empty()).then_some(components)
    }

    pub(in crate::design_v11) fn surface_edges(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        self.held_list(record, |exact, lane, span| exact.edges_in(&lane.id, span))
    }

    pub(in crate::design_v11) fn edge_radii(
        &self,
        record: &records::Feature,
    ) -> &[crate::carchive::reader::WalkedRadius] {
        self.listed(record, |exact, lane, span| exact.edge_radii(&lane.id, span))
    }

    pub(in crate::design_v11) fn fillet_lists(
        &self,
        record: &records::Feature,
    ) -> Option<Vec<&[Option<crate::carchive::reader::WalkedEntity>]>> {
        self.held_list(record, |exact, lane, span| {
            exact.fillet_lists(&lane.id, span)
        })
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

    pub(in crate::design_v11) fn extension(
        &self,
        record: &records::Feature,
    ) -> Option<(
        &crate::carchive::reader::WalkedExtension,
        Option<&crate::carchive::reader::WalkedEntity>,
    )> {
        self.held(record, |exact, lane, span| exact.extension(&lane.id, span))
    }

    pub(in crate::design_v11) fn object_face(&self, record: &records::Feature) -> Option<Vec<u32>> {
        self.held(record, |exact, lane, span| exact.sole_face(&lane.id, span))
    }

    pub(in crate::design_v11) fn plane_foreign_face(
        &self,
        record: &records::Feature,
    ) -> Option<WalkedFace> {
        self.held(record, |exact, lane, span| {
            exact.sole_foreign_face(&lane.id, span)
        })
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
    ) -> Vec<([f64; 3], [f64; 3])> {
        let Some(feature) = record.source_value() else {
            return Vec::new();
        };
        let sources = self
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(records::Feature::source_value);
        let before = sources
            .filter(|source| *source < feature)
            .max()
            .unwrap_or(0);
        let exact = self.objects.witnessed.exact_profiles;
        self.lanes
            .iter()
            .filter_map(|lane| {
                let lengths = exact.measured_lengths(&lane.id);
                crate::resolved_features::setbacks::of_feature(lengths, name, before, feature)
            })
            .map(|length| (length.start, length.end))
            .collect()
    }

    pub(in crate::design_v11) fn stored_length(
        &self,
        record: &records::Feature,
        name: &str,
    ) -> Option<f64> {
        let entries = self.named_lengths().get(&(record.id.as_str(), name))?;
        let readings: Vec<_> = entries
            .iter()
            .map(|&(lane, bits)| (lane, Some(bits)))
            .collect();
        StreamVotes::new(self.hops.active)
            .decided(&readings)
            .map(|bits| f64::from_bits(*bits))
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
    fn held<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &'s FeatureInputLane, &Range<usize>) -> Option<T>,
    ) -> Option<T> {
        let (lane, spans) = self.object_spans(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        spans.iter().find_map(|span| read(exact, lane, span))
    }

    /// The first list with a member that `read` gives for the spans of the
    /// object of `record`, else what it gives for the first span.
    fn held_list<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &'s FeatureInputLane, &Range<usize>) -> Option<Vec<T>>,
    ) -> Option<Vec<T>> {
        let (lane, spans) = self.object_spans(record)?;
        let exact = self.objects.witnessed.exact_profiles;
        let lists = spans.iter().map(|span| read(exact, lane, span));
        let mut lists = lists.collect::<Vec<_>>();
        let filled = |list: &Option<Vec<T>>| list.as_ref().is_some_and(|list| !list.is_empty());
        let place = lists.iter().position(filled).unwrap_or(0);
        lists.swap_remove(place)
    }

    /// The first list that `read` gives for the spans of the object of
    /// `record` and that has a member.
    fn listed<'s, T>(
        &'s self,
        record: &records::Feature,
        read: impl Fn(&'s ExactProfiles, &'s FeatureInputLane, &Range<usize>) -> &'s [T],
    ) -> &'s [T] {
        let read = |exact: &'s ExactProfiles, lane: &'s FeatureInputLane, span: &Range<usize>| {
            Some(read(exact, lane, span)).filter(|list| !list.is_empty())
        };
        self.held(record, read).unwrap_or_default()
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
    let owner = list.get(1).and_then(|&fid| {
        crate::sole::sole(
            histories
                .iter()
                .flat_map(|history| &history.features)
                .filter(|record| record.source_value() == Some(fid)),
        )
        .map(|record| record.id.clone())
    });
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
            || payload.get(h..h + 8) != Some(&[1, 0, 0, 0, 0, 0, 0, 0])
            || component_vector_at(payload, marker).is_none()
        {
            continue;
        }
        let inline_face_ref = h >= start + INLINE_FACE_REF.len()
            && &payload[h - INLINE_FACE_REF.len()..h] == INLINE_FACE_REF;
        let tag_before = (h >= start + 2)
            .then(|| cadmpeg_core::decode::View::u16_le_at(payload, h - 2))
            .flatten()
            .filter(|&tag| is_class_token(tag));
        if !inline_face_ref && tag_before.is_none() {
            continue;
        }
        if let (Some(classes), Some(tag)) = (classes, tag_before) {
            if let Some(known_name) = classes.get(&(tag & !CLASS_TAG_BIT)) {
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
                cadmpeg_core::decode::View::u16_le_at(payload, pos)
                    .filter(|&tag| is_class_token(tag))
                    .and_then(|tag| classes.get(&(tag & !CLASS_TAG_BIT)))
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
        let compface_in_refplane = body_before_tag >= start + 24 && {
            let win_start = body_before_tag
                .checked_sub(96)
                .map_or(start, |w| w.max(start));
            let window = &payload[win_start..body_before_tag];
            window.ends_with(&[0; 16])
                && window
                    .windows(REFPLN_TRAILER.len())
                    .any(|w| w == REFPLN_TRAILER)
                && window.windows(4).any(|w| w == [2, 0, 0, 0])
        };
        let trailer_in_planetrailer = body_before_tag >= start + 24 && {
            let win_start = body_before_tag
                .checked_sub(72)
                .map_or(start, |w| w.max(start));
            let window = &payload[win_start..body_before_tag];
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::bytes::push_fields;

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
}

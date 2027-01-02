//! Extrusion terminations, combine selections and sweep paths.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::component_paths::{
    component_feature_precedes, component_path_input_features, component_path_terminal_feature,
    is_profile_feature_object, same_component_path_semantics,
};
use super::feature_sources::FeatureIndex;
use super::is_class_token;
use super::parameters::value_only_scalar_offset;
use super::scalars::{named_lanes, FeatureObjectNames, FeatureObjects};
use super::selections::{
    compact_heterogeneous_component_path, compact_mixed_component_at, compact_mixed_component_path,
    component_profile_source_at, component_reference_curve_path_at, component_vector_at,
    component_vector_markers, is_component_vector_selector, is_component_vector_selector_for_role,
};
use super::stream_votes::{Reading, StreamVotes};
use super::sweeps::section;
use crate::carchive::reader::{
    ForeignEntity, ForeignVertex, WalkedEndSpec, WalkedEndTarget, WalkedEntity,
};
use crate::carchive::rules::endspec::{up_to_vertex_handle_tail, POINT_BYTES};
use crate::carchive::rules::feature::is_version;
use crate::classification::{native_object_class, NativeClassKind};
use crate::design_read::WalkedStartTags;
use crate::layout::{extrusion_end_spec_header as end_spec, mfc_new_class_header};
use crate::loss::SldprtLossCode;
use crate::records::is_dissected_profile_feature;
use crate::records::{indexed_features, FeatureInputComponentPathEntry, FeatureInputLane};
use crate::sole::{sole, unanimous, unanimous_by};
use crate::stored::{finite_f64, triple, NATIVE_TO_IR};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::Vector3;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const EPS_TERMINATIONS_ENRICH_HISTORY_EXTRUSION_TERMINATIONS_E9: f64 = 1.0e-9;
const EPS_DEPTH_DIMENSION_TRAVEL: f64 = 1.0e-9;

#[derive(Clone)]
pub(crate) enum Termination {
    Blind {
        depth_m: Option<f64>,
    },
    BlindTwoDirections {
        depth_m: Option<f64>,
        second: SecondDirection,
    },
    Symmetric,
    ThroughAllBoth,
    ThroughAll,
    ThroughNext,
    ToVertex {
        reference: String,
        point: Option<[f64; 3]>,
        entity: Option<WalkedEntity>,
        foreign: Option<ForeignVertex>,
    },
    Plane {
        condition: FaceCondition,
        feature: u32,
    },
    Body {
        condition: FaceCondition,
        body: Box<WalkedEntity>,
    },
    Face {
        condition: FaceCondition,
        reference: FaceReference,
        selection: Option<String>,
        walked: Option<WalkedFace>,
        identity: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedFace {
    pub(crate) list: Vec<u32>,
    pub(crate) foreign: Option<ForeignEntity>,
    /// The plane of a flat face of another document, in the coordinates of the
    /// part, from the copy that the end of an extrude stores.
    pub(crate) plane: Option<Box<PlaneSurface>>,
}

#[derive(Clone)]
pub(crate) enum FaceReference {
    Lane {
        reference: String,
        canonical: Option<String>,
    },
    Canonical(String),
    Unresolved,
}

impl FaceReference {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Lane { reference, .. } | Self::Canonical(reference) => Some(reference),
            Self::Unresolved => None,
        }
    }

    fn canonical(&self) -> Self {
        match self {
            Self::Lane {
                canonical: Some(reference),
                ..
            }
            | Self::Canonical(reference) => Self::Canonical(reference.clone()),
            Self::Lane {
                canonical: None, ..
            }
            | Self::Unresolved => Self::Unresolved,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceCondition {
    OffsetFromFace,
    ToFace,
}

#[derive(Clone, Copy)]
pub(crate) enum SecondDirection {
    Blind { depth_m: Option<f64> },
    ThroughAll,
    Unresolved,
}

impl SecondDirection {
    fn from_code(code: u32, depth_m: Option<f64>) -> Self {
        match code {
            0 => Self::Blind { depth_m },
            1 => Self::ThroughAll,
            _ => Self::Unresolved,
        }
    }

    fn condition(self) -> &'static str {
        match self {
            Self::Blind { .. } => "Blind",
            Self::ThroughAll => "ThroughAll",
            Self::Unresolved => "Unresolved",
        }
    }

    fn agrees_with(self, other: Self) -> bool {
        match (self, other) {
            (Self::Blind { depth_m: a }, Self::Blind { depth_m: b }) => {
                a.map(f64::to_bits) == b.map(f64::to_bits)
            }
            (Self::ThroughAll, Self::ThroughAll) | (Self::Unresolved, Self::Unresolved) => true,
            _ => false,
        }
    }
}

impl Termination {
    fn condition(&self) -> &'static str {
        match self {
            Self::Blind { .. } | Self::BlindTwoDirections { .. } => "Blind",
            Self::Symmetric => "Symmetric",
            Self::ThroughAllBoth => "ThroughAllBoth",
            Self::ThroughAll => "ThroughAll",
            Self::ThroughNext => "ThroughNext",
            Self::ToVertex { .. } => "ToVertex",
            Self::Face {
                condition: FaceCondition::OffsetFromFace,
                ..
            }
            | Self::Plane {
                condition: FaceCondition::OffsetFromFace,
                ..
            }
            | Self::Body {
                condition: FaceCondition::OffsetFromFace,
                ..
            } => "OffsetFromFace",
            Self::Face {
                condition: FaceCondition::ToFace,
                ..
            }
            | Self::Plane {
                condition: FaceCondition::ToFace,
                ..
            }
            | Self::Body {
                condition: FaceCondition::ToFace,
                ..
            } => "ToFace",
        }
    }

    fn reference(&self) -> Option<&str> {
        match self {
            Self::ToVertex { reference, .. } => Some(reference),
            Self::Face { reference, .. } => reference.as_str(),
            _ => None,
        }
    }

    /// The offset of the marker of its face's reference, in the payload of the
    /// lane with the key `lane_key`.
    fn face_marker(&self, lane_key: &str) -> Option<usize> {
        let Self::Face {
            reference: FaceReference::Lane { reference, .. },
            ..
        } = self
        else {
            return None;
        };
        scanned_marker(reference, lane_key)
    }

    /// The plane of the face of another document that it names.
    fn plane(&self) -> Option<&PlaneSurface> {
        match self {
            Self::Face {
                walked: Some(face), ..
            } => face.plane.as_deref(),
            _ => None,
        }
    }

    fn set_plane(&mut self, plane: Option<PlaneSurface>) {
        if let Self::Face {
            walked: Some(face), ..
        } = self
        {
            face.plane = plane.map(Box::new);
        }
    }

    fn agrees_with(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Blind { depth_m: a }, Self::Blind { depth_m: b }) => {
                a.map(f64::to_bits) == b.map(f64::to_bits)
            }
            (
                Self::BlindTwoDirections {
                    depth_m: a,
                    second: a_second,
                },
                Self::BlindTwoDirections {
                    depth_m: b,
                    second: b_second,
                },
            ) => a.map(f64::to_bits) == b.map(f64::to_bits) && a_second.agrees_with(*b_second),
            (Self::Symmetric, Self::Symmetric)
            | (Self::ThroughAllBoth, Self::ThroughAllBoth)
            | (Self::ThroughAll, Self::ThroughAll)
            | (Self::ThroughNext, Self::ThroughNext) => true,
            (
                Self::ToVertex {
                    reference: a,
                    point: a_point,
                    ..
                },
                Self::ToVertex {
                    reference: b,
                    point: b_point,
                    ..
                },
            ) => match (a_point, b_point) {
                (Some(a_point), Some(b_point)) => a_point
                    .iter()
                    .zip(b_point)
                    .all(|(a, b)| (a - b).abs() <= EPS_DEPTH_DIMENSION_TRAVEL),
                _ => a == b,
            },
            (
                Self::Plane {
                    condition: a,
                    feature: a_feature,
                },
                Self::Plane {
                    condition: b,
                    feature: b_feature,
                },
            ) => a == b && a_feature == b_feature,
            (
                Self::Body {
                    condition: a,
                    body: a_body,
                },
                Self::Body {
                    condition: b,
                    body: b_body,
                },
            ) => a == b && a_body == b_body,
            (
                Self::Face {
                    condition: a,
                    identity: a_id,
                    ..
                },
                Self::Face {
                    condition: b,
                    identity: b_id,
                    ..
                },
            ) => a == b && a_id == b_id,
            _ => false,
        }
    }
}

/// One extrusion end spec in a feature-input lane: the lane's index, the
/// anchor's offset in its payload, whether the reversal word at anchor +12
/// is `1`, whether the Boolean word at anchor +8 is `1`, and the unit vector
/// of the face or line that the end spec names as its direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EndSpecAnchor {
    pub(crate) lane: usize,
    pub(crate) offset: usize,
    pub(crate) reversed: bool,
    pub(crate) outside: bool,
    pub(crate) direction: Option<[f64; 3]>,
}

struct EndSpecs {
    terminations: HashMap<String, Vec<Option<Termination>>>,
    anchors: HashMap<String, Vec<Option<EndSpecAnchor>>>,
    travels: HashMap<String, Vec<Option<[f64; 3]>>>,
    start_conditions: HashMap<String, Vec<super::extrusion_start::StartCondition>>,
    start_offsets: HashMap<String, Vec<StartOffset>>,
    start_faces: HashMap<String, Vec<Option<WalkedFace>>>,
    start_entities: HashMap<String, Vec<Option<StartEntity>>>,
    seconds: HashMap<String, Vec<Option<SecondEnd>>>,
}

#[derive(Debug, Clone)]
pub(crate) struct StartOffset {
    pub(crate) dimension: String,
    pub(crate) span: Option<[f64; 3]>,
}

pub(crate) fn reversed_end_specs(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
) -> HashMap<String, Vec<EndSpecAnchor>> {
    end_specs(histories, lanes, walked, None)
        .anchors
        .into_iter()
        .map(|(record, anchors)| {
            let reversed = anchors
                .into_iter()
                .flatten()
                .filter(|anchor| anchor.reversed)
                .collect();
            (record, reversed)
        })
        .collect()
}

#[derive(Clone)]
pub(crate) struct EndSpec {
    pub(crate) start: Option<super::extrusion_start::StartCondition>,
    pub(crate) termination: Option<Termination>,
    pub(crate) reversed: Option<bool>,
    pub(crate) outside: bool,
    pub(crate) travel: Option<[f64; 3]>,
    pub(crate) direction: Option<[f64; 3]>,
    pub(crate) start_offset: Option<StartOffset>,
    pub(crate) start_face: Option<WalkedFace>,
    pub(crate) start_entity: Option<StartEntity>,
    pub(crate) second: Option<SecondEnd>,
}

#[derive(Clone)]
pub(crate) enum SecondEnd {
    Read(Termination),
    Unread,
}

impl SecondEnd {
    fn plane(&self) -> Option<&PlaneSurface> {
        match self {
            Self::Read(end) => end.plane(),
            Self::Unread => None,
        }
    }

    fn set_plane(&mut self, plane: Option<PlaneSurface>) {
        if let Self::Read(end) = self {
            end.set_plane(plane);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StartEntity {
    pub(crate) entity: WalkedEntity,
    pub(crate) point: Option<[f64; 3]>,
}

impl EndSpec {
    pub(crate) fn inherit(&mut self, base: &Self) -> bool {
        self.start = self.start.or(base.start);
        if self.start_offset.is_none() {
            self.start_offset.clone_from(&base.start_offset);
        }
        if self.start_face.is_none() {
            self.start_face.clone_from(&base.start_face);
        }
        if self.start_entity.is_none() {
            self.start_entity.clone_from(&base.start_entity);
        }
        let unread = self.termination.is_none() && base.termination.is_some();
        if unread {
            self.termination.clone_from(&base.termination);
            self.second.clone_from(&base.second);
            self.reversed = base.reversed;
            self.outside = base.outside;
            self.travel = base.travel;
            self.direction = base.direction;
        }
        unread
    }
}

pub(crate) fn extrusion_end_specs(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    votes: &StreamVotes,
) -> HashMap<String, EndSpec> {
    let mut specs = agreed_end_specs(histories, lanes, walked, length_unit);
    // The stream of the active configuration decides for each extrusion that it
    // holds.
    if let Some(active) = lanes.iter().find(|lane| votes.is_active(lane)) {
        let active = std::slice::from_ref(active);
        specs.extend(agreed_end_specs(histories, active, walked, length_unit));
    }
    specs
}

/// What all of `lanes` that hold an extrusion state for its ends.
fn agreed_end_specs(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> HashMap<String, EndSpec> {
    let EndSpecs {
        terminations,
        anchors,
        travels,
        start_conditions,
        mut start_offsets,
        mut start_faces,
        mut start_entities,
        seconds,
    } = end_specs(histories, lanes, walked, length_unit);
    terminations
        .into_iter()
        .map(|(record, votes)| {
            let termination = consensus_termination_vote(&votes);
            let second = seconds
                .get(&record)
                .and_then(|seconds| common_second(seconds));
            let (termination, second) = with_second(termination, second);
            let sided = termination.as_ref().is_some_and(|termination| {
                !matches!(
                    termination,
                    Termination::Symmetric | Termination::ThroughAllBoth
                )
            });
            let reversed = anchors.get(&record).filter(|_| sided).and_then(|anchors| {
                let words = anchors
                    .iter()
                    .map(|anchor| anchor.map(|anchor| anchor.reversed));
                unanimous(words).flatten()
            });
            let outside = anchors.get(&record).is_some_and(|anchors| {
                anchors
                    .iter()
                    .all(|anchor| anchor.is_some_and(|anchor| anchor.outside))
            });
            let blind = matches!(
                termination,
                Some(Termination::Blind { .. } | Termination::BlindTwoDirections { .. })
            );
            let travel = travels
                .get(&record)
                .filter(|_| blind)
                .and_then(|travels| common_travel(travels));
            let direction = anchors.get(&record).and_then(|anchors| {
                let directions = anchors
                    .iter()
                    .map(|anchor| anchor.and_then(|at| at.direction));
                common_travel(&directions.collect::<Vec<_>>())
            });
            let start = start_conditions
                .get(&record)
                .map(|conditions| super::extrusion_start::common_condition(conditions));
            let start_offset = start_offsets
                .remove(&record)
                .filter(|_| start == Some(super::extrusion_start::StartCondition::Offset))
                .and_then(|offsets| common_start_offset(&offsets));
            let start_face = start_faces
                .remove(&record)
                .and_then(|faces| unanimous(faces).flatten());
            let start_entity = start_entities
                .remove(&record)
                .and_then(|entities| unanimous(entities).flatten());
            let spec = EndSpec {
                start,
                termination,
                reversed,
                outside,
                travel,
                direction,
                start_offset,
                start_face,
                start_entity,
                second,
            };
            (record, spec)
        })
        .collect()
}

fn end_specs(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> EndSpecs {
    let mut terminations = HashMap::<String, Vec<Option<Termination>>>::new();
    let mut anchors = HashMap::<String, Vec<Option<EndSpecAnchor>>>::new();
    let mut travels = HashMap::<String, Vec<Option<[f64; 3]>>>::new();
    let mut start_conditions =
        HashMap::<String, Vec<super::extrusion_start::StartCondition>>::new();
    let mut start_offsets = HashMap::<String, Vec<StartOffset>>::new();
    let mut start_faces = HashMap::<String, Vec<Option<WalkedFace>>>::new();
    let mut start_entities = HashMap::<String, Vec<Option<StartEntity>>>::new();
    let mut seconds = HashMap::<String, Vec<Option<SecondEnd>>>::new();
    for (lane_index, lane) in lanes.iter().enumerate() {
        let padded = super::scalars::padded_header(&lane.native_payload, &lane.names);
        let mut names_by_id = HashMap::new();
        for name in &lane.names {
            names_by_id.insert(name.id.as_str(), name);
        }
        let mut grouped_blind = HashMap::<String, Option<()>>::new();
        let blind_header_tag: &[u8] = &[0, 0, 1, 0, 0, 0];
        let blind_offsets = lane
            .native_payload
            .len()
            .checked_sub(103_usize)
            .and_then(|scan_end| scan_end.checked_add(7_usize))
            .and_then(|end| lane.native_payload.get(2..end))
            .unwrap_or_default();
        for offset in memchr::memmem::find_iter(blind_offsets, blind_header_tag) {
            if !compact_end_spec_identity_at(&lane.native_payload, offset) {
                continue;
            }
            if !compact_extrusion_blind_at(&lane.native_payload, offset) {
                continue;
            }
            let Some(scalar) = lane
                .scalars
                .iter()
                .filter(|scalar| scalar.offset > u64_from_index(offset))
                .min_by_key(|scalar| scalar.offset)
            else {
                continue;
            };
            let Some(name) = names_by_id.get(scalar.name.as_str()) else {
                continue;
            };
            let Some(scalar_value) = scalar.value else {
                continue;
            };
            let mut owners = Vec::new();
            for feature in histories.iter().flat_map(|history| &history.features) {
                if !is_extrusion_end_spec_owner(feature) || feature.parameters.len() != 1 {
                    continue;
                }
                let Some(value) = feature.parameters.get(name.value.as_str()) else {
                    continue;
                };
                if crate::history::literals::parse_dimension_display_length_in(value, length_unit)
                    .is_some_and(|value| {
                        (value.get() - scalar_value.get() * NATIVE_TO_IR).abs()
                            <= EPS_TERMINATIONS_ENRICH_HISTORY_EXTRUSION_TERMINATIONS_E9
                    })
                {
                    owners.push(feature);
                }
            }
            let [owner] = owners.as_slice() else {
                continue;
            };
            cadmpeg_core::decode::insert_unique(&mut grouped_blind, owner.id.clone(), ());
        }
        let objects = FeatureObjects::new(histories, lane);
        let start_tokens =
            super::extrusion_start::start_tokens(&lane.native_payload, walked.lane(&lane.id));
        for feature in histories.iter().flat_map(|history| &history.features) {
            if !is_extrusion_end_spec_owner(feature) {
                continue;
            }
            let feature_id = &feature.id;
            let has_depth =
                feature.parameters.contains_key("Depth") || feature.parameters.contains_key("D1");
            let thread = |candidate: &crate::records::Feature| {
                native_object_class(candidate.input_class.as_deref().unwrap_or_default())
                    == NativeClassKind::CosmeticThread
            };
            let mut nearest = true;
            let near = objects.span_until(feature, |next| {
                let dissected_child =
                    std::mem::take(&mut nearest) && is_dissected_profile_feature(next);
                !(thread(next) || dissected_child && is_profile_feature_object(next))
            });
            let past_profiles = objects.span_until(feature, |next| {
                !(thread(next) || is_profile_feature_object(next))
            });
            let (Some(near), Some(Range { start, end })) = (near, past_profiles) else {
                continue;
            };
            let mut starts = super::extrusion_start::object_starts(
                &lane.native_payload,
                start..end,
                &start_tokens,
            );
            walked.add_starts(&lane.id, &(start..end), &mut starts);
            if let Some(condition) = super::extrusion_start::object_condition(&starts) {
                start_conditions
                    .entry(feature_id.clone())
                    .or_default()
                    .push(condition);
            }
            for (body, kind) in starts {
                start_faces
                    .entry(feature_id.clone())
                    .or_default()
                    .push(start_face(walked, &lane.id, body));
                start_entities
                    .entry(feature_id.clone())
                    .or_default()
                    .push(start_entity(walked, lane, body));
                if super::extrusion_start::condition(kind)
                    != super::extrusion_start::StartCondition::Offset
                {
                    continue;
                }
                let Some((scalar, name)) = lane
                    .scalars
                    .iter()
                    .filter(|scalar| {
                        scalar.offset > u64_from_index(body) && scalar.offset < u64_from_index(end)
                    })
                    .filter_map(|scalar| Some((scalar, *names_by_id.get(scalar.name.as_str())?)))
                    .min_by_key(|(scalar, _)| scalar.offset)
                else {
                    continue;
                };
                let span = usize::try_from(scalar.offset)
                    .ok()
                    .and_then(|value| dimension_points(&lane.native_payload, value))
                    .map(|(start, end, _)| {
                        [end[0] - start[0], end[1] - start[1], end[2] - start[2]]
                    })
                    .filter(|span| dot(*span, *span) > 0.0);
                start_offsets
                    .entry(feature_id.clone())
                    .or_default()
                    .push(StartOffset {
                        dimension: name.value.clone(),
                        span,
                    });
            }
            let lane_key = lane.key();
            let mut candidates = Vec::new();
            let mut scanned = start;
            for end_spec_end in [near.end, end] {
                if !candidates.is_empty() {
                    break;
                }
                let scan_end = (103..end_spec_end).len();
                let from = scanned;
                scanned = scanned.max(scan_end);
                for offset in from..scan_end {
                    if !compact_end_spec_identity_at(&lane.native_payload, offset)
                        && offset
                            .checked_add(2_usize)
                            .and_then(|two| lane.native_payload.get(offset..two))
                            != Some(&[3, 0])
                    {
                        continue;
                    }
                    let owned_depth = |names: &[&str]| {
                        lane.scalars
                            .iter()
                            .filter(|scalar| {
                                scalar.offset > u64_from_index(offset)
                                    && scalar.offset < u64_from_index(end)
                            })
                            .filter_map(|scalar| {
                                let name = names_by_id.get(scalar.name.as_str())?;
                                names
                                    .contains(&name.value.as_str())
                                    .then_some((scalar, *name))
                            })
                            .filter(|(scalar, name)| {
                                value_only_scalar_offset(&lane.native_payload, name, padded)
                                    == usize::try_from(scalar.offset).ok()
                            })
                            .min_by_key(|(scalar, _)| scalar.offset)
                            .and_then(|(scalar, _)| {
                                scalar.value.map(cadmpeg_ir::scalar::FiniteReal::get)
                            })
                    };
                    let stored_travel = |names: &[&str]| {
                        lane.scalars
                            .iter()
                            .filter(|scalar| {
                                scalar.offset > u64_from_index(offset)
                                    && scalar.offset < u64_from_index(end)
                            })
                            .filter(|scalar| {
                                names_by_id
                                    .get(scalar.name.as_str())
                                    .is_some_and(|name| names.contains(&name.value.as_str()))
                            })
                            .min_by_key(|scalar| scalar.offset)
                            .and_then(|scalar| usize::try_from(scalar.offset).ok())
                            .and_then(|value| depth_dimension_travel(&lane.native_payload, value))
                    };
                    let candidate = (|| -> Option<Termination> {
                        if compact_extrusion_blind_at(&lane.native_payload, offset) {
                            let depth_m = owned_depth(&["D1", "Depth"]);
                            return Some(Termination::Blind { depth_m });
                        }
                        if let Some(code) =
                            compact_extrusion_two_direction_blind_at(&lane.native_payload, offset)
                        {
                            let second = SecondDirection::from_code(code, owned_depth(&["D2"]));
                            return Some(Termination::BlindTwoDirections {
                                depth_m: owned_depth(&["D1", "Depth"]),
                                second,
                            });
                        }
                        if compact_extrusion_mid_plane_at(&lane.native_payload, offset) {
                            return Some(Termination::Symmetric);
                        }
                        if let Some(reference) = compact_extrusion_offset_from_face_at(
                            &lane.native_payload,
                            offset,
                            end_spec_end,
                        ) {
                            return Some(compact_termination_face_vote(
                                FaceCondition::OffsetFromFace,
                                lane,
                                feature_id,
                                lane_key,
                                reference,
                            ));
                        }
                        if compact_extrusion_through_all_both_at(&lane.native_payload, offset) {
                            return Some(Termination::ThroughAllBoth);
                        }
                        if compact_extrusion_through_all_at(&lane.native_payload, offset) {
                            return Some(Termination::ThroughAll);
                        }
                        if compact_extrusion_through_next_at(&lane.native_payload, offset) {
                            return Some(Termination::ThroughNext);
                        }
                        if has_depth {
                            return None;
                        }
                        if let Some((reference, kind, point_m)) = compact_extrusion_to_vertex_at(
                            &lane.native_payload,
                            offset,
                            end_spec_end,
                        ) {
                            let (prefix, point) = match kind {
                                CompactPointReferenceKind::Point => (
                                    "point-ref",
                                    offset.checked_add(30_usize).and_then(|start| {
                                        point_reference_vertex(
                                            &lane.native_payload,
                                            start,
                                            end_spec_end,
                                            point_m,
                                        )
                                    }),
                                ),
                                CompactPointReferenceKind::EdgeEndpoint { .. } => {
                                    ("edge-endpoint-ref", None)
                                }
                            };
                            let reference =
                                format!("sldprt:feature-input:{prefix}:{lane_key}:{reference}");
                            return Some(Termination::ToVertex {
                                reference,
                                point,
                                entity: None,
                                foreign: None,
                            });
                        }
                        compact_extrusion_to_face_at(&lane.native_payload, offset, end_spec_end)
                            .map(|reference| {
                                compact_termination_face_vote(
                                    FaceCondition::ToFace,
                                    lane,
                                    feature_id,
                                    lane_key,
                                    reference,
                                )
                            })
                    })();
                    if let Some(candidate) = candidate {
                        let travel = match &candidate {
                            Termination::Blind { .. } => stored_travel(&["D1", "Depth"]),
                            Termination::BlindTwoDirections { second, .. } => {
                                let first = stored_travel(&["D1", "Depth"]);
                                let second = match second {
                                    SecondDirection::Blind { .. } => stored_travel(&["D2"]),
                                    SecondDirection::ThroughAll | SecondDirection::Unresolved => {
                                        None
                                    }
                                };
                                first.filter(|first| {
                                    second.is_none_or(|second| {
                                        dot(*first, second) <= EPS_DEPTH_DIMENSION_TRAVEL - 1.0
                                    })
                                })
                            }
                            _ => None,
                        };
                        let anchor = EndSpecAnchor {
                            lane: lane_index,
                            offset,
                            reversed: offset
                                .checked_add(end_spec::REVERSAL)
                                .and_then(|at| View::u32_le_at(&lane.native_payload, at))
                                == Some(1),
                            outside: offset
                                .checked_add(end_spec::BOOLEAN_WORD)
                                .and_then(|at| View::u32_le_at(&lane.native_payload, at))
                                == Some(1),
                            direction: None,
                        };
                        candidates.push((candidate, Some(anchor), travel));
                    }
                }
            }
            let mut second = None;
            let ends = walked
                .ends(&lane.id)
                .iter()
                .filter(|walked| (start..end).contains(&walked.kind_at));
            if let Some(walked) = sole(ends) {
                if candidates.is_empty() {
                    if let Some(read) = walked_end(lane, feature_id, lane_key, lane_index, walked) {
                        candidates.push((read.first, Some(read.anchor), None));
                        second = read.second;
                    }
                } else if let [(vote, anchor, _)] = candidates.as_mut_slice() {
                    if let Some(anchor) = anchor {
                        anchor.direction = walked.direction;
                    }
                    if after_end(vote, lane_key, walked) {
                        let read = walked_end(lane, feature_id, lane_key, lane_index, walked);
                        if let Some(read) = read {
                            *vote = read.first;
                        }
                    }
                    walked_target(vote, lane_key, walked);
                    if let Termination::BlindTwoDirections {
                        second: SecondDirection::Unresolved,
                        ..
                    } = vote
                    {
                        let read = walked_end(lane, feature_id, lane_key, lane_index, walked);
                        if let Some(end @ SecondEnd::Read(_)) = read.and_then(|read| read.second) {
                            second = Some(end);
                        }
                    }
                }
            }
            let grouped = (grouped_blind.get(feature_id.as_str()) == Some(&Some(()))).then_some((
                Termination::Blind { depth_m: None },
                None,
                None,
            ));
            let chosen = match candidates.len() {
                1 => candidates.pop(),
                0 => grouped,
                _ => None,
            };
            let (mut vote, anchor, travel) = match chosen {
                Some((vote, anchor, travel)) => (Some(vote), anchor, travel),
                None => (None, None, None),
            };
            let second_end = match &mut second {
                Some(SecondEnd::Read(end)) => Some(end),
                Some(SecondEnd::Unread) | None => None,
            };
            for end in vote.as_mut().into_iter().chain(second_end) {
                let marker = end.face_marker(lane_key);
                end.set_plane(marker.and_then(|marker| walked.plane(&lane.id, marker)));
            }
            terminations
                .entry(feature_id.clone())
                .or_default()
                .push(vote);
            anchors.entry(feature_id.clone()).or_default().push(anchor);
            seconds.entry(feature_id.clone()).or_default().push(second);
            travels.entry(feature_id.clone()).or_default().push(travel);
        }
    }
    EndSpecs {
        terminations,
        anchors,
        travels,
        start_conditions,
        start_offsets,
        start_faces,
        start_entities,
        seconds,
    }
}

fn common_second(seconds: &[Option<SecondEnd>]) -> Option<SecondEnd> {
    let agree = |first: &&Option<SecondEnd>, other: &&Option<SecondEnd>| match (first, other) {
        (None, None) => true,
        (Some(SecondEnd::Read(first)), Some(SecondEnd::Read(other))) => first.agrees_with(other),
        _ => false,
    };
    match unanimous_by(seconds, agree) {
        Some(second) => {
            let planes = seconds
                .iter()
                .map(|second| second.as_ref().and_then(SecondEnd::plane));
            let plane = unanimous(planes).flatten().copied();
            let mut second = second.clone();
            if let Some(second) = &mut second {
                second.set_plane(plane);
            }
            second
        }
        None => (!seconds.is_empty()).then_some(SecondEnd::Unread),
    }
}

fn with_second(
    termination: Option<Termination>,
    second: Option<SecondEnd>,
) -> (Option<Termination>, Option<SecondEnd>) {
    match (termination, second) {
        (
            Some(Termination::BlindTwoDirections {
                depth_m,
                second: SecondDirection::Unresolved,
            }),
            Some(SecondEnd::Read(end)),
        ) => (
            Some(Termination::Blind { depth_m }),
            Some(SecondEnd::Read(end)),
        ),
        (blind @ Some(Termination::BlindTwoDirections { .. }), _) => (blind, None),
        ends => ends,
    }
}

fn start_entity(
    walked: &WalkedStartTags,
    lane: &FeatureInputLane,
    kind_at: usize,
) -> Option<StartEntity> {
    let start = walked.start(&lane.id, kind_at)?;
    Some(match &start.target {
        WalkedEndTarget::Plane(feature) => StartEntity {
            entity: WalkedEntity::Datum(*feature),
            point: None,
        },
        WalkedEndTarget::Vertex { at, entity, .. } => StartEntity {
            entity: entity.clone()?,
            point: stored_vertex_point(&lane.native_payload, *at, start.end),
        },
        WalkedEndTarget::Face { .. } | WalkedEndTarget::Body(_) => return None,
    })
}

fn start_face(walked: &WalkedStartTags, lane: &str, kind_at: usize) -> Option<WalkedFace> {
    let WalkedEndTarget::Face { list, foreign, .. } = &walked.start(lane, kind_at)?.target else {
        return None;
    };
    Some(WalkedFace {
        list: list.clone()?,
        foreign: foreign.clone(),
        plane: None,
    })
}

fn common_start_offset(offsets: &[StartOffset]) -> Option<StartOffset> {
    let dimension = unanimous(offsets.iter().map(|offset| &offset.dimension))?;
    let mut spans = offsets.iter().filter_map(|offset| offset.span);
    let span = spans.next();
    let span = span.filter(|span| spans.all(|other| dot(*span, other) > 0.0));
    Some(StartOffset {
        dimension: dimension.clone(),
        span,
    })
}

fn common_travel(travels: &[Option<[f64; 3]>]) -> Option<[f64; 3]> {
    let mut stored = travels.iter().flatten();
    let first = *stored.next()?;
    stored
        .all(|travel| dot(first, *travel) >= 1.0 - EPS_DEPTH_DIMENSION_TRAVEL)
        .then_some(first)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn depth_dimension_travel(payload: &[u8], value: usize) -> Option<[f64; 3]> {
    [DEPTH_DIMENSION_TRAVEL, DEPTH_DIMENSION_TRAVEL_EXTRA_ZERO]
        .iter()
        .find_map(|layout| layout_depth_dimension_travel(payload, value, layout))
}

struct DepthDimensionTravelLayout {
    value: usize,
    trailer_zero_prefix: usize,
    object_id: usize,
    zero_before_points: usize,
    start_point: usize,
    end_point: usize,
    zero_after_points: usize,
    direction_marker: usize,
    direction_marker_value: u16,
    direction: usize,
}

const DEPTH_DIMENSION_TRAVEL: DepthDimensionTravelLayout = {
    use crate::layout::extrusion_depth_dimension_travel as dimension;
    DepthDimensionTravelLayout {
        value: dimension::VALUE,
        trailer_zero_prefix: dimension::TRAILER_ZERO_PREFIX,
        object_id: dimension::OBJECT_ID,
        zero_before_points: dimension::ZERO_BEFORE_POINTS,
        start_point: dimension::START_POINT,
        end_point: dimension::END_POINT,
        zero_after_points: dimension::ZERO_AFTER_POINTS,
        direction_marker: dimension::DIRECTION_MARKER,
        direction_marker_value: dimension::DIRECTION_MARKER_VALUE,
        direction: dimension::DIRECTION,
    }
};

const DEPTH_DIMENSION_TRAVEL_EXTRA_ZERO: DepthDimensionTravelLayout = {
    use crate::layout::extrusion_depth_dimension_travel_extra_zero as dimension;
    DepthDimensionTravelLayout {
        value: dimension::VALUE,
        trailer_zero_prefix: dimension::TRAILER_ZERO_PREFIX,
        object_id: dimension::OBJECT_ID,
        zero_before_points: dimension::ZERO_BEFORE_POINTS,
        start_point: dimension::START_POINT,
        end_point: dimension::END_POINT,
        zero_after_points: dimension::ZERO_AFTER_POINTS,
        direction_marker: dimension::DIRECTION_MARKER,
        direction_marker_value: dimension::DIRECTION_MARKER_VALUE,
        direction: dimension::DIRECTION,
    }
};

fn layout_depth_dimension_travel(
    payload: &[u8],
    value: usize,
    layout: &DepthDimensionTravelLayout,
) -> Option<[f64; 3]> {
    let (start, end, direction) = layout_dimension_points(payload, value, layout)?;
    let span = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let length = dot(span, span).sqrt();
    let unit = Vector3::from(direction).is_unit_within(EPS_DEPTH_DIMENSION_TRAVEL);
    let along = dot(direction, span) >= (1.0 - EPS_DEPTH_DIMENSION_TRAVEL) * length;
    (length > 0.0 && unit && along).then_some(direction)
}

pub(super) fn dimension_points(
    payload: &[u8],
    value: usize,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    [DEPTH_DIMENSION_TRAVEL, DEPTH_DIMENSION_TRAVEL_EXTRA_ZERO]
        .iter()
        .find_map(|layout| layout_dimension_points(payload, value, layout))
}

fn layout_dimension_points(
    payload: &[u8],
    value: usize,
    layout: &DepthDimensionTravelLayout,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let at = |field: usize| value.checked_add(field);
    let zero = |start: usize, end: usize| {
        let bytes = at(start)
            .zip(at(end))
            .and_then(|(start, end)| payload.get(start..end));
        bytes.is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
    };
    let triple = |field: usize| triple(payload, at(field)?);
    finite_f64(payload, at(layout.value)?)?;
    let framed = zero(layout.trailer_zero_prefix, layout.object_id)
        && zero(layout.zero_before_points, layout.start_point)
        && zero(layout.zero_after_points, layout.direction_marker)
        && View::u16_le_at(payload, at(layout.direction_marker)?)
            == Some(layout.direction_marker_value);
    if !framed {
        return None;
    }
    Some((
        triple(layout.start_point)?,
        triple(layout.end_point)?,
        triple(layout.direction)?,
    ))
}

pub(crate) fn enrich_history_extrusion_terminations(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    votes: &StreamVotes,
) -> Result<(), cadmpeg_core::CodecError> {
    let specs = extrusion_end_specs(histories, lanes, walked, length_unit, votes);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(spec) = specs.get(&feature.id) else {
            continue;
        };
        if let Some(condition) = spec.start {
            if !feature
                .properties
                .contains_key(super::extrusion_start::START_CONDITION)
            {
                super::extrusion_start::insert_condition(&mut feature.properties, condition)?;
            }
        }
        let Some(vote) = spec.termination.clone() else {
            continue;
        };
        let same_termination = feature
            .properties
            .get("EndCondition")
            .is_none_or(|condition| condition == vote.condition());
        if spec.reversed == Some(true) && same_termination {
            insert_termination_field(&mut feature.properties, "Reverse", "true".to_owned())?;
        }
        if feature.states_any(&crate::records::EXTRUSION_TERMINATION_GATE) {
            continue;
        }
        let condition = vote.condition().to_owned();
        insert_termination_field(&mut feature.properties, "EndCondition", condition)?;
        match vote {
            Termination::ToVertex { reference, .. } => {
                if !feature.properties.contains_key("Vertex") {
                    insert_termination_field(&mut feature.properties, "Vertex", reference)?;
                }
            }
            Termination::Face {
                reference:
                    FaceReference::Lane { reference, .. } | FaceReference::Canonical(reference),
                ..
            } => {
                if !feature.properties.contains_key("Face") {
                    insert_termination_field(&mut feature.properties, "Face", reference)?;
                }
            }
            Termination::BlindTwoDirections { depth_m, second } => {
                let value = second.condition().to_owned();
                insert_termination_field(&mut feature.properties, "EndCondition2", value)?;
                insert_missing_depth(&mut feature.parameters, ["D1", "Depth"], depth_m)?;
                if let SecondDirection::Blind { depth_m } = second {
                    insert_missing_depth(&mut feature.parameters, ["D2", "Depth2"], depth_m)?;
                }
            }
            Termination::Blind { depth_m } => {
                insert_missing_depth(&mut feature.parameters, ["D1", "Depth"], depth_m)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn insert_missing_depth(
    parameters: &mut std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    names: [&'static str; 2],
    depth_m: Option<f64>,
) -> Result<(), cadmpeg_core::CodecError> {
    if names.iter().any(|name| parameters.contains_key(*name)) {
        return Ok(());
    }
    let Some(depth) =
        depth_m.and_then(|depth_m| cadmpeg_ir::scalar::Length::new(depth_m * NATIVE_TO_IR))
    else {
        return Ok(());
    };
    let value = format!("{}", crate::history::literals::LengthLiteral(depth));
    insert_termination_field(parameters, names[0], value)
}

fn insert_termination_field(
    fields: &mut std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    name: &'static str,
    value: String,
) -> Result<(), cadmpeg_core::CodecError> {
    let name = cadmpeg_core::text::NonBlankString::new(name.to_owned())
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("blank termination field name"))?;
    fields.insert(name, value);
    Ok(())
}

fn consensus_termination_vote(votes: &[Option<Termination>]) -> Option<Termination> {
    let first = votes.first().and_then(Option::as_ref)?;
    for vote in votes {
        let vote = vote.as_ref()?;
        if !vote.agrees_with(first) {
            return None;
        }
    }
    let mut consensus = first.clone();
    if let Termination::Face { reference, .. } = &mut consensus {
        if !votes
            .iter()
            .filter_map(Option::as_ref)
            .all(|vote| vote.reference() == first.reference())
        {
            *reference = reference.canonical();
        }
    }
    let planes = votes
        .iter()
        .map(|vote| vote.as_ref().and_then(Termination::plane));
    consensus.set_plane(unanimous(planes).flatten().copied());
    Some(consensus)
}

fn compact_termination_face_vote(
    condition: FaceCondition,
    lane: &FeatureInputLane,
    feature_ref: &str,
    lane_key: &str,
    offset: usize,
) -> Termination {
    let reference = single_face_reference(lane_key, offset);
    let selection = lane.surface_selections.iter().find(|selection| {
        selection.feature_ref == feature_ref
            && usize::try_from(selection.offset).ok() == Some(offset)
    });
    let canonical_reference =
        selection.map(|selection| compact_surface_selection_value(&selection.components));
    let identity = match selection {
        Some(selection) => {
            let canonical = canonical_reference.as_deref().unwrap_or_default();
            let terminal = selection
                .terminal_feature_ref
                .as_deref()
                .unwrap_or_default();
            let mut identity = String::new();
            identity.push_str(canonical);
            identity.push('|');
            for (index, producer) in selection.producer_feature_refs.iter().enumerate() {
                if index != 0 {
                    identity.push(',');
                }
                identity.push_str(producer);
            }
            identity.push('|');
            identity.push_str(terminal);
            identity
        }
        None => reference.clone(),
    };
    Termination::Face {
        condition,
        reference: FaceReference::Lane {
            reference,
            canonical: canonical_reference,
        },
        selection: selection.map(|selection| selection.id.clone()),
        walked: None,
        identity,
    }
}

pub(super) fn is_extrusion_end_spec_owner(feature: &crate::records::Feature) -> bool {
    matches!(
        native_object_class(feature.input_class.as_deref().unwrap_or_default()),
        NativeClassKind::Extrusion | NativeClassKind::SurfaceExtrusion
    ) || matches!(feature.xml_tag.as_str(), "Extrusion" | "Cut")
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CombineSelection {
    pub(crate) target: String,
    pub(crate) tools: String,
}

struct CombineVote {
    selection: CombineSelection,
    paths: [Vec<FeatureInputComponentPathEntry>; 2],
}

impl CombineVote {
    fn names_the_bodies_of(&self, other: &Self) -> bool {
        let mut pairs = self.paths.iter().zip(&other.paths);
        pairs.all(|(left, right)| same_component_path_semantics(left, right))
    }
}

pub(crate) fn enrich_history_combine_selections(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Result<usize, cadmpeg_core::CodecError> {
    let (selections, ambiguous) = combine_selections(histories, lanes, votes);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(selection) = selections.get(&feature.id) else {
            continue;
        };
        for (key, value) in [
            ("Target", selection.target.as_str()),
            ("Tools", selection.tools.as_str()),
        ] {
            if feature.properties.contains_key(key) {
                continue;
            }
            let value = value.to_owned();
            insert_termination_field(&mut feature.properties, key, value)?;
        }
    }
    Ok(ambiguous)
}

pub(crate) fn combine_selections(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> (HashMap<String, CombineSelection>, usize) {
    let mut ambiguous_features = HashSet::new();
    let mut selections = HashMap::<String, Vec<Reading<'_, CombineVote>>>::new();
    for lane in lanes {
        let objects = FeatureObjects::new(histories, lane);
        for feature in histories.iter().flat_map(|history| &history.features) {
            if native_object_class(feature.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::Combine
            {
                continue;
            }
            let Some(Range { start, end }) = objects.span(feature) else {
                continue;
            };
            let mut first = None;
            let mut last = None;
            let mut ambiguous = false;
            let Some(marker_start) = start.checked_add(12_usize) else {
                continue;
            };
            for marker in component_vector_markers(&lane.native_payload, marker_start..end) {
                match compact_body_component_path_state_at(&lane.native_payload, marker) {
                    Some(CompactBodyPath::Complete(path)) => {
                        if first.is_none() {
                            first = Some((marker, path));
                        } else {
                            last = Some((marker, path));
                        }
                    }
                    Some(CompactBodyPath::Ambiguous) => {
                        ambiguous = true;
                        ambiguous_features.insert(feature.id.as_str());
                    }
                    None => {}
                }
            }
            let selection = match (first, last) {
                (Some((target, target_path)), Some((tools, tools_path))) if !ambiguous => {
                    let lane_key = lane.key();
                    Some(CombineVote {
                        selection: CombineSelection {
                            target: format!("sldprt:feature-input:body-path:{lane_key}:{target}"),
                            tools: format!("sldprt:feature-input:body-path:{lane_key}:{tools}"),
                        },
                        paths: [target_path, tools_path],
                    })
                }
                _ => None,
            };
            selections
                .entry(feature.id.clone())
                .or_default()
                .push((lane, selection));
        }
    }
    let selections = selections
        .into_iter()
        .filter_map(|(feature, readings)| {
            let vote = votes.decided_by(&readings, CombineVote::names_the_bodies_of)?;
            Some((feature, vote.selection.clone()))
        })
        .collect();
    (selections, ambiguous_features.len())
}

fn is_sweep(feature: &crate::records::Feature) -> bool {
    matches!(
        native_object_class(feature.input_class.as_deref().unwrap_or_default()),
        NativeClassKind::Sweep | NativeClassKind::SweepCut | NativeClassKind::SweepReferenceSurface
    )
}

pub(crate) fn enrich_history_sweep_profiles(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let named = named_lanes(lanes);
    let mut profiles = Vec::new();
    for (key, feature) in indexed_features(histories) {
        if !is_sweep(feature) || feature.properties.contains_key("Profile") {
            continue;
        }
        let mut identified = false;
        let mut preferred = false;
        let readings = named
            .iter()
            .filter(|(_, names)| names.has_candidate(feature))
            .map(|(lane, names)| {
                let mut read = || {
                    let section =
                        section::section(lane, section::reference_span(feature, lane, names)?)?;
                    preferred |= section.preferred;
                    identified |= section.source.is_some_and(|source| source.identified);
                    let producer = section.source.and_then(|source| {
                        sweep_source_feature(source.feature, feature, histories)
                    });
                    let text = producer.map_or_else(
                        || {
                            let lane_key = lane.key();
                            let offset = section.offset;
                            format!("sldprt:feature-input:general-curve-ref:{lane_key}:{offset}")
                        },
                        |producer| producer.id.clone(),
                    );
                    Some((
                        text,
                        producer.is_some(),
                        section.source.map(|source| source.feature),
                    ))
                };
                (*lane, read())
            })
            .collect::<Vec<_>>();
        // A reference without a source has no identity but its offset, which each lane places
        // for itself.
        let same = |other: &(String, bool, Option<u32>), first: &(String, bool, Option<u32>)| match (
            other, first,
        ) {
            ((other, true, _), (first, true, _)) => other == first,
            ((_, false, other), (_, false, first)) => other == first,
            _ => false,
        };
        if let Some((profile, _, _)) = votes.decided_by(&readings, same) {
            profiles.push((key, profile.clone(), identified, preferred));
        }
    }
    let mut notes = Vec::new();
    for ((history, feature), profile, identified, preferred) in profiles {
        let feature = &mut histories[history].features[feature];
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("Profile"), profile);
        if identified {
            notes.push(
                SldprtLossCode::FeatureSweepSectionSourceAssumed
                    .note(format!(
                    "{} reads its cross-section from a component source record whose reference \
                     word holds a feature identifier.",
                    feature.id
                ))
                    .with_entity(feature.id.as_str()),
            );
        }
        if preferred {
            notes.push(
                SldprtLossCode::FeatureSweepSectionDeclarationPreferred
                    .note(format!(
                    "{} reads its cross-section from the reference its object declares where a \
                     section candidate that states no class stands at another offset.",
                    feature.id
                ))
                    .with_entity(feature.id.as_str()),
            );
        }
    }
    notes
}

pub(super) fn sweep_source_feature<'a>(
    source: u32,
    consumer: &crate::records::Feature,
    histories: &'a [crate::records::FeatureHistory],
) -> Option<&'a crate::records::Feature> {
    sole(
        histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| {
                feature.source_value() == Some(source) && feature.parent == consumer.parent
            }),
    )
    .filter(|&producer| component_feature_precedes(producer.into(), consumer.into()))
}

fn component_local_ids(components: &[FeatureInputComponentPathEntry]) -> String {
    let mut local_id = String::new();
    push_component_local_ids(&mut local_id, components);
    local_id
}

fn push_component_local_ids(value: &mut String, components: &[FeatureInputComponentPathEntry]) {
    for (index, component) in components.iter().enumerate() {
        if index != 0 {
            value.push(',');
        }
        match component.local_id {
            Some(local_id) => value.push_str(&local_id.to_string()),
            None => value.push('_'),
        }
    }
}

pub(crate) struct CombinePath {
    pub(crate) producer: String,
    pub(crate) dependencies: Vec<String>,
    pub(crate) local_ids: String,
}

pub(crate) fn combine_path(
    path: &str,
    consumer: &crate::records::Feature,
    features: &FeatureIndex<'_>,
    lanes: &[FeatureInputLane],
) -> Option<CombinePath> {
    let (prefix, offset) = path.rsplit_once(':')?;
    let offset = offset.parse::<usize>().ok()?;
    let (_, lane_key) = prefix.rsplit_once(':')?;
    let lane = lanes.iter().find(|lane| lane.key() == lane_key)?;
    let components = compact_body_component_path_at(&lane.native_payload, offset)?;
    let producer = component_path_terminal_feature(&components, features)?;
    let precedes = |native: &str| {
        features
            .first_by_id(native)
            .is_some_and(|record| component_feature_precedes(record, consumer.into()))
    };
    if !precedes(&producer) {
        return None;
    }
    let mut dependencies =
        component_path_input_features(&components, features, consumer.id.as_str());
    if !dependencies.contains(&producer) {
        dependencies.push(producer.clone());
    }
    Some(CombinePath {
        producer,
        dependencies,
        local_ids: component_local_ids(&components),
    })
}

#[derive(Clone, PartialEq)]
pub(crate) struct SweepReferencePath {
    pub(crate) native: String,
    pub(crate) records: Vec<String>,
    curves: Vec<([u8; 8], Option<u32>)>,
}

struct ReferenceCurveClass {
    offset: usize,
    /// The child prefix of the component that the declaration opens.
    body: usize,
    wrapper: [u8; 2],
}

impl ReferenceCurveClass {
    fn of(lane: &FeatureInputLane) -> Option<Self> {
        let class = sole(
            lane.classes
                .iter()
                .filter(|class| class.name == "moCompReferenceCurve_c"),
        )?;
        let offset = usize::try_from(class.offset).ok()?;
        let wrapper = offset.checked_sub(2)?;
        Some(Self {
            offset,
            body: mfc_new_class_header::LEN
                .checked_add(class.name.len())
                .and_then(|len| offset.checked_add(len))?,
            wrapper: lane.native_payload.get(wrapper..offset)?.try_into().ok()?,
        })
    }
}

pub(crate) fn sweep_reference_paths(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> HashMap<String, SweepReferencePath> {
    let history_features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let features = FeatureIndex::new(history_features.iter().copied());
    let read = lanes
        .iter()
        .map(|lane| {
            let names = FeatureObjectNames::new(&lane.names);
            (lane, names, ReferenceCurveClass::of(lane))
        })
        .collect::<Vec<_>>();
    let mut paths = HashMap::new();
    for feature in history_features {
        if !is_sweep(feature) {
            continue;
        }
        let readings = read
            .iter()
            .filter(|(_, names, _)| names.has_candidate(feature))
            .map(|(lane, names, class)| {
                let path = || {
                    let object = section::reference_span(feature, lane, names)?;
                    reference_path(lane, object, class.as_ref()?, feature, histories, &features)
                };
                (*lane, path())
            })
            .collect::<Vec<_>>();
        let same = |other: &SweepReferencePath, first: &SweepReferencePath| {
            !first.records.is_empty()
                && other.records == first.records
                && other.curves == first.curves
        };
        if let Some(path) = votes.decided_by(&readings, same) {
            paths.insert(feature.id.clone(), path.clone());
        }
    }
    paths
}

fn reference_path(
    lane: &FeatureInputLane,
    object: Range<usize>,
    class: &ReferenceCurveClass,
    sweep: &crate::records::Feature,
    histories: &[crate::records::FeatureHistory],
    features: &FeatureIndex<'_>,
) -> Option<SweepReferencePath> {
    let payload = &lane.native_payload[..object.end];
    let lane_key = lane.key();
    let native =
        |at: usize| format!("sldprt:feature-input:component-reference-curve:{lane_key}:{at}");
    let mut generated = Vec::new();
    for wrapper in object.clone() {
        let Some(after_wrapper) = wrapper.checked_add(2_usize) else {
            continue;
        };
        let Some(marker_start) = wrapper.checked_add(4_usize) else {
            continue;
        };
        let Some(marker_end) = wrapper.checked_add(9_usize) else {
            continue;
        };
        if payload.get(wrapper..after_wrapper) != Some(class.wrapper.as_slice())
            || payload.get(marker_start..marker_end) != Some(&[0x2b, 0x80, 0x02, 0, 0])
            || wrapper
                .checked_sub(2)
                .is_some_and(|prefix| payload.get(prefix..wrapper) == Some(&[1, 0]))
        {
            continue;
        }
        let markers = component_vector_markers(payload, marker_start..object.end);
        let components = component_reference_curve_path_at(payload, sole(markers)?)?;
        let records = component_path_terminal_feature(&components, features)
            .filter(|id| {
                features
                    .first_by_id(id)
                    .is_some_and(|source| component_feature_precedes(source, sweep.into()))
            })
            .map(|_| component_path_input_features(&components, features, sweep.id.as_str()))
            .unwrap_or_default();
        let curves = components
            .iter()
            .filter_map(|curve| {
                Some((*curve.type_signature.as_ref().last_chunk()?, curve.local_id))
            })
            .collect();
        generated.push(SweepReferencePath {
            native: native(wrapper),
            records,
            curves,
        });
    }
    if !object.contains(&class.body) {
        return sole(generated);
    }
    if !generated.is_empty() {
        return None;
    }
    let producer = component_profile_source_at(payload, class.body)
        .and_then(|source| sweep_source_feature(source, sweep, histories));
    Some(SweepReferencePath {
        native: native(class.offset),
        records: producer
            .map(|producer| producer.id.clone())
            .into_iter()
            .collect(),
        curves: Vec::new(),
    })
}

#[cfg(test)]
pub(crate) fn compact_body_path_at(payload: &[u8], marker: usize) -> Option<Vec<u32>> {
    let components = compact_body_component_path_at(payload, marker);
    components.and_then(|components| {
        components
            .into_iter()
            .map(|component| component.local_id)
            .collect()
    })
}

fn compact_body_component_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    match compact_body_component_path_state_at(payload, marker)? {
        CompactBodyPath::Complete(components) => Some(components),
        CompactBodyPath::Ambiguous => None,
    }
}

enum CompactBodyPath {
    Complete(Vec<FeatureInputComponentPathEntry>),
    Ambiguous,
}

fn compact_body_component_path_state_at(payload: &[u8], marker: usize) -> Option<CompactBodyPath> {
    let (count, selector) = component_vector_at(payload, marker)?;
    if !is_component_vector_selector_for_role(&selector, 3) {
        return None;
    }
    compact_body_component_entries_at(payload, marker.checked_add(18_usize)?, count)
}

fn compact_body_component_entries_at(
    payload: &[u8],
    cursor: usize,
    count: usize,
) -> Option<CompactBodyPath> {
    if count == 0 {
        return None;
    }
    let parse = |count| -> Option<_> {
        if let Some(path) = compact_heterogeneous_component_path(payload, cursor, count) {
            return Some(path);
        }
        let (components, end) = compact_mixed_component_path(payload, cursor, count, true)?;
        components
            .iter()
            .any(|component| component.instance.is_none() || component.local_id.is_none())
            .then_some((components, end))
    };
    let unambiguous = |components: &[FeatureInputComponentPathEntry], end: usize| {
        components.last().is_none_or(|component| {
            !(component.local_id.is_some()
                && end
                    .checked_sub(4)
                    .and_then(|offset| compact_mixed_component_at(payload, offset, 1))
                    .is_some_and(|(entry, _)| entry.instance.is_some()))
        })
    };
    if let Some((components, end)) = parse(count) {
        return Some(if unambiguous(&components, end) {
            CompactBodyPath::Complete(components)
        } else {
            CompactBodyPath::Ambiguous
        });
    }
    if count > 1 {
        let (components, end) = parse(count.checked_sub(1_usize)?)?;
        return compact_body_null_slot_at(payload, end).then(|| {
            if unambiguous(&components, end) {
                CompactBodyPath::Complete(components)
            } else {
                CompactBodyPath::Ambiguous
            }
        });
    }
    None
}

fn compact_body_null_slot_at(payload: &[u8], end: usize) -> bool {
    end.checked_add(8_usize)
        .and_then(|stop| payload.get(end..stop))
        == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
        || end
            .checked_add(10_usize)
            .and_then(|stop| payload.get(end..stop))
            == Some(&[0; 10])
}

fn compact_extrusion_through_all_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 1)
        && (compact_extrusion_traversal_tail_at(payload, offset)
            || compact_extrusion_dimensioned_traversal_at(payload, offset)
            || offset
                .checked_add(26_usize)
                .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
                .is_some())
}

fn compact_extrusion_dimensioned_traversal_at(payload: &[u8], offset: usize) -> bool {
    let slice = |start: usize, end: usize| {
        payload.get(offset.checked_add(start)?..offset.checked_add(end)?)
    };
    slice(26, 30) == Some(&[0; 4])
        && slice(30, 34) == Some(&[1, 0, 0, 1])
        && slice(34, 44) == Some(&[0; 10])
        && slice(44, 48) == Some(&1u32.to_le_bytes())
        && slice(48, 68) == Some(&[0; 20])
        && offset
            .checked_add(68_usize)
            .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
            .is_some()
}

fn compact_extrusion_blind_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 0)
        && (offset
            .checked_add(26_usize)
            .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
            .is_some()
            || offset
                .checked_add(22_usize)
                .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
                .is_some())
}

fn compact_extrusion_through_next_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 2)
        && compact_extrusion_traversal_tail_at(payload, offset)
}

fn compact_extrusion_through_all_both_at(payload: &[u8], offset: usize) -> bool {
    let slice = |start: usize, end: usize| {
        payload.get(offset.checked_add(start)?..offset.checked_add(end)?)
    };
    (compact_extrusion_two_direction_header(payload, offset, 1)
        && slice(26, 30) == Some(&[0, 0, 0, 0])
        && compact_extrusion_traversal_body_at(payload, offset))
        || (compact_extrusion_end_spec_directions(payload, offset, 9).is_some()
            && slice(22, 26) == Some(&[1, 0, 0, 0])
            && offset
                .checked_add(26_usize)
                .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
                .is_some())
}

fn compact_extrusion_two_direction_header(payload: &[u8], offset: usize, code: u32) -> bool {
    compact_extrusion_end_spec_directions(payload, offset, code) == Some(EndSpecDirections::Two)
        && offset
            .checked_add(22_usize)
            .zip(offset.checked_add(26_usize))
            .and_then(|(a, b)| payload.get(a..b))
            == Some(&[1, 0, 0, 0])
}

fn compact_extrusion_traversal_tail_at(payload: &[u8], offset: usize) -> bool {
    offset
        .checked_add(26_usize)
        .zip(offset.checked_add(30_usize))
        .and_then(|(a, b)| payload.get(a..b))
        == Some(&[0, 0, 0, 0])
        && offset
            .checked_add(30_usize)
            .is_some_and(|start| compact_extrusion_traversal_body_from(payload, start))
}

/// Shared traversal run from `+30`: the `[1, 0, 0, 1]` marker and the fixed
/// zero fill through the `+90` word.
fn compact_extrusion_traversal_body_at(payload: &[u8], offset: usize) -> bool {
    offset
        .checked_add(30_usize)
        .is_some_and(|start| compact_extrusion_traversal_body_from(payload, start))
}

fn compact_extrusion_traversal_body_from(payload: &[u8], start: usize) -> bool {
    let slice =
        |from: usize, to: usize| payload.get(start.checked_add(from)?..start.checked_add(to)?);
    slice(0, 4) == Some(&[1, 0, 0, 1])
        && slice(4, 60) == Some(&[0; 56])
        && slice(60, 64).is_some_and(|word| word == [0, 0, 1, 0] || word == [1, 0, 0, 0])
        && slice(64, 70) == Some(&[0; 6])
        && start
            .checked_add(70_usize)
            .is_some_and(|follow| compact_extrusion_traversal_follow_on_at(payload, follow))
}

fn compact_extrusion_traversal_follow_on_at(payload: &[u8], offset: usize) -> bool {
    let Some(bytes) = offset
        .checked_add(4_usize)
        .and_then(|end| payload.get(offset..end))
    else {
        return false;
    };
    if bytes == [0, 0, 0, 0]
        || (bytes[1] & 0x80 != 0 && bytes[2..4] == [0, 0])
        || bytes == [0xff, 0xff, 1, 0]
    {
        return true;
    }
    bytes[1] & 0x80 != 0
        && offset
            .checked_add(2_usize)
            .zip(offset.checked_add(6_usize))
            .and_then(|(a, b)| payload.get(a..b))
            == Some(&5u32.to_le_bytes())
        && offset
            .checked_add(6_usize)
            .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
            .is_some()
}

fn compact_extrusion_two_direction_blind_at(payload: &[u8], offset: usize) -> Option<u32> {
    if compact_extrusion_end_spec_directions(payload, offset, 0)? != EndSpecDirections::Two
        || compact_extrusion_dimension_child_at(payload, offset.checked_add(26_usize)?).is_none()
    {
        return None;
    }
    compact_extrusion_second_direction_code(payload, offset)
}

struct WalkedEnds {
    first: Termination,
    second: Option<SecondEnd>,
    anchor: EndSpecAnchor,
}

mod end_code {
    pub(super) const BLIND: u32 = 0;
    pub(super) const THROUGH_ALL: u32 = 1;
    pub(super) const THROUGH_NEXT: u32 = 2;
    pub(super) const TO_VERTEX: u32 = 3;
    pub(super) const TO_SURFACE: u32 = 4;
    pub(super) const OFFSET_FROM_SURFACE: u32 = 5;
    pub(super) const TO_BODY: u32 = 7;
    pub(super) const THROUGH_ALL_BOTH: u32 = 9;
}

fn walked_end(
    lane: &FeatureInputLane,
    feature_id: &str,
    lane_key: &str,
    lane_index: usize,
    walked: &WalkedEndSpec,
) -> Option<WalkedEnds> {
    let payload = &lane.native_payload;
    let offset = walked.header.checked_sub(end_spec::ZERO_AFTER_CLASS)?;
    let word = |at: usize| {
        offset
            .checked_add(at)
            .and_then(|pos| View::u32_le_at(payload, pos))
    };
    let kind = View::u32_le_at(payload, walked.kind_at)?;
    let second_code = View::u32_le_at(payload, walked.kind_at.checked_add(4_usize)?)?;
    let two = word(end_spec::DIRECTION_COUNT)? == 0;
    let sole = [walked.target.clone()];
    let mut targets = walked
        .references
        .as_deref()
        .filter(|references| !references.is_empty())
        .unwrap_or(&sole)
        .iter();
    let mut end = |code: u32| {
        Some(match code {
            end_code::BLIND => Termination::Blind { depth_m: None },
            end_code::THROUGH_ALL => Termination::ThroughAll,
            end_code::THROUGH_NEXT => Termination::ThroughNext,
            end_code::TO_VERTEX => match targets.next()?.as_ref()? {
                WalkedEndTarget::Vertex {
                    at,
                    entity,
                    foreign,
                } => {
                    // The vertex of the second direction stands between this one and the end.
                    let next = targets.clone().flatten().find_map(|target| match target {
                        WalkedEndTarget::Vertex { at: next, .. } => Some(*next),
                        _ => None,
                    });
                    let stop = next.map_or(walked.end, |next| next.min(walked.end));
                    Termination::ToVertex {
                        foreign: foreign.clone(),
                        reference: format!("sldprt:feature-input:point-ref:{lane_key}:{at}"),
                        point: stored_vertex_point(payload, *at, stop),
                        entity: entity.clone(),
                    }
                }
                _ => return None,
            },
            end_code::TO_SURFACE | end_code::OFFSET_FROM_SURFACE | end_code::TO_BODY => {
                let condition = if code == end_code::OFFSET_FROM_SURFACE {
                    FaceCondition::OffsetFromFace
                } else {
                    FaceCondition::ToFace
                };
                match targets.next()?.as_ref()? {
                    WalkedEndTarget::Plane(feature) => Termination::Plane {
                        condition,
                        feature: *feature,
                    },
                    WalkedEndTarget::Face {
                        marker,
                        list,
                        foreign,
                    } => walked_face(
                        compact_termination_face_vote(
                            condition, lane, feature_id, lane_key, *marker,
                        ),
                        list.as_ref(),
                        foreign.as_ref(),
                    ),
                    WalkedEndTarget::Body(body) => Termination::Body {
                        condition,
                        body: body.clone(),
                    },
                    WalkedEndTarget::Vertex { .. } => return None,
                }
            }
            _ => return None,
        })
    };
    let (first, second) = if kind == end_code::THROUGH_ALL_BOTH {
        (Termination::ThroughAllBoth, None)
    } else {
        let first = end(kind)?;
        let second = two.then(|| end(second_code).map_or(SecondEnd::Unread, SecondEnd::Read));
        (first, second)
    };
    let anchor = EndSpecAnchor {
        lane: lane_index,
        offset,
        reversed: word(end_spec::REVERSAL)? == 1,
        outside: word(end_spec::BOOLEAN_WORD)? == 1,
        direction: walked.direction,
    };
    Some(WalkedEnds {
        first,
        second,
        anchor,
    })
}

fn walked_face(
    mut vote: Termination,
    list: Option<&Vec<u32>>,
    foreign: Option<&ForeignEntity>,
) -> Termination {
    if let (
        Termination::Face {
            selection,
            walked,
            identity,
            ..
        },
        Some(list),
    ) = (&mut vote, list)
    {
        if selection.is_some() && foreign.is_none() {
            return vote;
        }
        *identity = format!("{foreign:?}:{list:?}");
        *walked = Some(WalkedFace {
            list: list.clone(),
            foreign: foreign.cloned(),
            plane: None,
        });
    }
    vote
}

fn after_end(vote: &Termination, lane_key: &str, end: &WalkedEndSpec) -> bool {
    vote.face_marker(lane_key).is_some_and(|at| at >= end.end)
}

/// The offset in its lane that a scanned face reference names.
fn scanned_marker(reference: &str, lane_key: &str) -> Option<usize> {
    let prefix = single_face_reference(lane_key, "");
    reference.strip_prefix(&prefix)?.parse().ok()
}

fn walked_target(vote: &mut Termination, lane_key: &str, end: &WalkedEndSpec) {
    match (&end.target, vote) {
        (
            Some(WalkedEndTarget::Face {
                marker,
                list: Some(list),
                foreign,
            }),
            Termination::Face {
                reference: FaceReference::Lane { reference, .. },
                selection,
                walked,
                identity,
                ..
            },
        ) if *reference == single_face_reference(lane_key, *marker)
            || (selection.is_none()
                && scanned_marker(reference, lane_key)
                    .is_some_and(|at| (end.header..*marker).contains(&at))) =>
        {
            if foreign.is_some() {
                *identity = format!("{foreign:?}:{list:?}");
            }
            *walked = Some(WalkedFace {
                list: list.clone(),
                foreign: foreign.clone(),
                plane: None,
            });
        }
        (
            Some(WalkedEndTarget::Vertex {
                entity, foreign, ..
            }),
            Termination::ToVertex {
                entity: own,
                foreign: other,
                ..
            },
        ) => {
            own.clone_from(entity);
            other.clone_from(foreign);
        }
        _ => {}
    }
}

fn single_face_reference(lane_key: &str, marker: impl std::fmt::Display) -> String {
    format!("sldprt:feature-input:single-face-ref:{lane_key}:{marker}")
}

fn compact_extrusion_mid_plane_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_directions(payload, offset, 6).is_some()
        && compact_extrusion_second_direction_code(payload, offset).is_some()
        && offset
            .checked_add(26_usize)
            .and_then(|child| compact_extrusion_dimension_child_at(payload, child))
            .is_some()
}

fn compact_extrusion_second_direction_code(payload: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(payload, offset.checked_add(22_usize)?).filter(|code| matches!(code, 0..=6 | 9))
}

fn compact_extrusion_dimension_child_at(payload: &[u8], child: usize) -> Option<usize> {
    let declaration = b"\xff\xff\x01\x00\x16\x00moDisplayDistanceDim_c";
    let decl_end = child.checked_add(declaration.len())?;
    let block = if payload.get(child..decl_end) == Some(declaration) {
        decl_end
    } else if child
        .checked_add(1_usize)
        .and_then(|at| payload.get(at))
        .is_some_and(|byte| byte & 0x80 != 0 && *byte != 0xff)
    {
        child.checked_add(2_usize)?
    } else {
        return None;
    };
    let slice =
        |from: usize, to: usize| payload.get(block.checked_add(from)?..block.checked_add(to)?);
    (slice(0, 16).is_some_and(|bytes| {
        bytes.iter().enumerate().all(|(index, byte)| match index {
            8 => matches!(*byte, 0 | 0x40),
            9 => byte.trailing_zeros() >= 3,
            _ => *byte == 0,
        })
    }) && slice(16, 20) == Some(&[0xff, 0xff, 0, 0])
        && block
            .checked_add(20_usize)
            .and_then(|at| payload.get(at))
            .is_some_and(|byte| *byte == 1 || *byte == 3)
        && slice(21, 25) == Some(&[0xff, 0xff, 0xff, 0xff])
        && slice(25, 29) == Some(&[0, 0, 0, 0])
        && slice(29, 33).is_some_and(|value| value == (-1.0f32).to_le_bytes() || value == [0; 4]))
    .then_some(block.checked_add(33_usize)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::resolved_features) enum CompactPointReferenceKind {
    Point,
    EdgeEndpoint { selector: u32 },
}

impl CompactPointReferenceKind {
    pub(super) fn endpoint_selector(self) -> Option<u32> {
        match self {
            Self::Point => None,
            Self::EdgeEndpoint { selector } => Some(selector),
        }
    }
}

pub(super) fn compact_extrusion_to_vertex_at(
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Option<CompactVertexEnd> {
    let end = super::DeclaredEnd::of(end, payload.len())?.get();
    let payload = payload.get(..end)?;
    if !compact_extrusion_end_spec_header(payload, offset, 3)
        || compact_extrusion_second_direction_code(payload, offset).is_none()
        || payload.get(offset.checked_add(26_usize)?..offset.checked_add(30_usize)?)
            != Some(&[0, 0, 0, 0])
    {
        return None;
    }
    let child = offset.checked_add(30_usize)?;
    let point_declaration = b"\xff\xff\x01\x00\x0c\x00moPointRef_w";
    let endpoint_declaration = b"\xff\xff\x01\x00\x0f\x00moEndPointRef_w";
    let token_at = |at: usize| {
        at.checked_add(1_usize)
            .and_then(|pos| payload.get(pos))
            .is_some_and(|byte| byte & 0x80 != 0)
    };
    let point_body_at = |body: usize| {
        token_at(body)
            && body
                .checked_add(2_usize)
                .zip(body.checked_add(4_usize))
                .and_then(|(a, b)| payload.get(a..b))
                .is_some_and(|bytes| {
                    bytes == [0xa9, 0x80] || bytes == [0x2b, 0x80] || bytes == [0x2d, 0x80]
                })
            && body
                .checked_add(4_usize)
                .zip(body.checked_add(9_usize))
                .and_then(|(a, b)| payload.get(a..b))
                == Some(&[2, 0, 0, 0, 0])
    };
    let point_m = stored_vertex(payload, child, end);
    let marker = match compact_termination_reference_offsets(payload, child, end, true) {
        ReferenceOffsets::One(marker) => Some(marker),
        ReferenceOffsets::Empty if point_m.is_some() => None,
        ReferenceOffsets::Empty | ReferenceOffsets::Ambiguous => return None,
    };
    let kind = (|| {
        let point_end = child.checked_add(point_declaration.len())?;
        let endpoint_end = child.checked_add(endpoint_declaration.len())?;
        let kind = if (payload.get(child..point_end) == Some(point_declaration)
            && point_body_at(point_end))
            || point_body_at(child)
            || (token_at(child) && point_body_at(child.checked_add(2_usize)?))
        {
            CompactPointReferenceKind::Point
        } else if payload.get(child..endpoint_end) == Some(endpoint_declaration) {
            let edge_declaration = b"\xff\xff\x01\x00\x0c\x00moCompEdge_c";
            let inner = endpoint_end;
            let body = inner.checked_add(edge_declaration.len())?;
            if payload.get(inner..body) != Some(edge_declaration)
                || payload
                    .get(body.checked_add(1_usize)?)
                    .is_none_or(|byte| byte & 0x80 == 0)
                || payload.get(body.checked_add(2_usize)?..body.checked_add(7_usize)?)
                    != Some(&[2, 0, 0, 0, 0x40])
            {
                return None;
            }
            CompactPointReferenceKind::EdgeEndpoint {
                selector: View::u32_le_at(payload, marker?.checked_sub(4)?)?,
            }
        } else {
            return None;
        };
        Some(kind)
    })();
    kind.map(|kind| (marker.unwrap_or(child), kind, point_m))
}

pub(super) type CompactVertexEnd = (usize, CompactPointReferenceKind, Option<[f64; 3]>);

/// The vertex that an up-to-vertex end spec stores between `start` and
/// `end`: after the one handle block there (three i32 `-12345`), u32 `0`, a
/// u32 identifier, and the tail that [`up_to_vertex_handle_tail`] reads,
/// three finite f64, in metres. The copies of the vertex that the tail
/// compares end at the block's lead (an optional u16 `0`, u32 `1`, u32 `0`):
/// that is the last such lead before the block's object pointer. When the
/// ten-byte reading of a twelve-byte tail also equals a copy, the tail is
/// ambiguous and the vertex is not read.
fn stored_vertex(payload: &[u8], start: usize, end: usize) -> Option<[f64; 3]> {
    const HANDLE: [u8; 12] = [
        0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
    ];
    const LEAD: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];
    let window = payload.get(start..end)?;
    let handle =
        sole(memchr::memmem::find_iter(window, &HANDLE).filter_map(|at| start.checked_add(at)))?;
    if payload.get(handle.checked_add(12_usize)?..handle.checked_add(16_usize)?) != Some(&[0; 4]) {
        return None;
    }
    let pointer_end = handle.checked_sub(14).filter(|at| *at >= start);
    let lead = pointer_end
        .and_then(|at| memchr::memmem::rfind(payload.get(start..at.checked_sub(2)?)?, &LEAD))
        .and_then(|at| start.checked_add(at));
    let copy_before = |at: usize| payload.get(at.checked_sub(POINT_BYTES)?..at);
    let copies: Vec<&[u8]> = lead
        .into_iter()
        .flat_map(|lead| {
            let zero_lead = lead
                .checked_sub(2)
                .filter(|at| payload.get(*at..lead) == Some(&[0, 0]));
            [copy_before(lead), zero_lead.and_then(copy_before)]
        })
        .flatten()
        .collect();
    let tail_start = handle.checked_add(20_usize)?;
    let tail = payload.get(tail_start..end)?;
    let tail_len = up_to_vertex_handle_tail(tail, &copies)?;
    if tail_len == 12
        && tail
            .get(10_usize..10_usize.checked_add(POINT_BYTES)?)
            .is_some_and(|point| copies.contains(&point))
    {
        return None;
    }
    let point_at = tail_start.checked_add(tail_len)?;
    if point_at.checked_add(POINT_BYTES)? > end {
        return None;
    }
    triple(payload, point_at)
}

fn point_reference_vertex(
    payload: &[u8],
    child: usize,
    end: usize,
    held: Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    stored_vertex_point(payload, child, end).or(held)
}

/// The i32 `-1` after the zero words of a point reference's handle run.
const POINT_HANDLE_SENTINEL: [u8; 4] = [0xff; 4];

/// The model position, in metres, that the point reference of an up-to-vertex
/// end spec stores between its start at `child` and `end`. The vertex block of
/// the extrusion, followed by its 74-byte block and an object, gives it.
/// Otherwise the first run of two or three i32 `-12345` words at any offset
/// after `child` whose tail is a zero u32, a nonzero schema version, as many
/// zero u32 words as the run holds and three finite f64 gives it. A run whose
/// zero words are followed by i32 `-1` is the handle run of the point
/// reference and gives no position.
fn stored_vertex_point(payload: &[u8], child: usize, end: usize) -> Option<[f64; 3]> {
    use super::extrusion_start::object_pointer_at;
    use crate::carchive::start_blocks::{handle_run_len, handle_run_point, vertex_block};
    use crate::layout::extrusion_vertex_point_tail as tail;
    let end = end.min(payload.len());
    let bounded = payload.get(..end)?;
    let block = (child..end).find_map(|block| {
        vertex_block(bounded, block)
            .filter(|&(_, block_end)| object_pointer_at(bounded, block_end))
            .map(|(point, _)| point)
    });
    if block.is_some() {
        return block;
    }
    (child..end)
        .filter(|&run| {
            run.checked_sub(4)
                .filter(|&before| before >= child)
                .is_none_or(|before| handle_run_len(bounded, before) == 0)
        })
        .filter(|&run| {
            let words = handle_run_len(bounded, run);
            let version_at = words
                .checked_mul(4_usize)
                .and_then(|skip| run.checked_add(skip))
                .and_then(|at| at.checked_add(tail::VERSION));
            let sentinel_at = words
                .checked_mul(8_usize)
                .and_then(|skip| run.checked_add(skip))
                .and_then(|at| at.checked_add(tail::LEN));
            version_at
                .and_then(|at| View::u32_le_at(bounded, at))
                .is_some_and(|version| version != 0)
                && sentinel_at
                    .zip(sentinel_at.and_then(|at| at.checked_add(4_usize)))
                    .and_then(|(a, b)| bounded.get(a..b))
                    != Some(&POINT_HANDLE_SENTINEL)
        })
        .find_map(|run| handle_run_point(bounded, run).map(|(point, _)| point))
}

pub(super) fn compact_extrusion_offset_from_face_at(
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Option<usize> {
    let end = super::DeclaredEnd::of(end, payload.len())?.get();
    let payload = payload.get(..end)?;
    if !compact_extrusion_end_spec_header(payload, offset, 5)
        || payload.get(offset.checked_add(22_usize)?..offset.checked_add(26_usize)?)
            != Some(&[0, 0, 0, 0])
    {
        return None;
    }
    let resume = compact_extrusion_dimension_child_at(payload, offset.checked_add(26_usize)?)?;
    let declaration = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
    let mut candidates = ReferenceOffsets::Empty;
    let scan_end = end.checked_sub(2)?;
    for anchor in resume..scan_end {
        if anchor
            .checked_add(3_usize)
            .and_then(|stop| payload.get(anchor..stop))
            != Some(&[1, 1, 0])
        {
            continue;
        }
        let Some(child) = anchor.checked_add(3_usize) else {
            continue;
        };
        let body = if child
            .checked_add(declaration.len())
            .and_then(|stop| payload.get(child..stop))
            == Some(declaration)
        {
            child.checked_add(declaration.len())?
        } else {
            child
        };
        let open_start = body.checked_add(2)?;
        let open_end = body.checked_add(9).map(|offset| offset.min(end))?;
        for open in (open_start..open_end).filter(|cursor| {
            cursor.checked_add(7).is_some_and(|stop| stop <= end)
                && cursor
                    .checked_sub(1_usize)
                    .and_then(|at| payload.get(at))
                    .is_some_and(|byte| byte & 0x80 != 0)
                && cursor
                    .checked_add(7_usize)
                    .and_then(|stop| payload.get(*cursor..stop))
                    == Some(&[2, 0, 0, 0, 0x40, 0, 0])
        }) {
            match compact_termination_reference_offsets(payload, open, end, true) {
                ReferenceOffsets::Empty => {}
                ReferenceOffsets::One(marker) => candidates.insert(marker),
                ReferenceOffsets::Ambiguous => candidates = ReferenceOffsets::Ambiguous,
            }
        }
    }
    match candidates {
        ReferenceOffsets::One(marker) => Some(marker),
        _ => None,
    }
}

pub(super) fn compact_extrusion_to_face_at(
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Option<usize> {
    let end = super::DeclaredEnd::of(end, payload.len())?.get();
    let payload = payload.get(..end)?;
    // Older end-spec streams encode the `moEndSpec_c` class as the fixed
    // two-byte token `03 00`; their remaining header and child grammar is
    // identical. Keep that token scoped to the to-face form whose required
    // single-face child independently validates the interpretation.
    let slice = |start: usize, end: usize| {
        payload.get(offset.checked_add(start)?..offset.checked_add(end)?)
    };
    let legacy_header = slice(0, 2) == Some(&[3, 0])
        && slice(2, 12) == Some(&[0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
        && View::u32_le_at(payload, offset.checked_add(12_usize)?).is_some_and(|flag| flag <= 1)
        && slice(16, 18) == Some(&[0, 0])
        && slice(18, 22) == Some(&[4, 0, 0, 0]);
    if !(compact_extrusion_end_spec_header(payload, offset, 4) || legacy_header)
        || View::u32_le_at(payload, offset.checked_add(22_usize)?).is_none_or(|flag| flag > 1)
        || slice(26, 30) != Some(&[0, 0, 0, 0])
        || slice(30, 33) != Some(&[1, 1, 0])
    {
        return None;
    }
    let declaration = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
    let child = offset.checked_add(33_usize)?;
    let decl_end = child.checked_add(declaration.len())?;
    let declared = payload.get(child..decl_end) == Some(declaration);
    let body_offset = if declared {
        decl_end
    } else {
        let token_body = child.checked_add(2_usize)?;
        if compact_single_face_child_body_at(payload, token_body) {
            token_body
        } else {
            return None;
        }
    };
    if !declared && !compact_single_face_child_body_at(payload, body_offset) {
        return None;
    }
    let search_start = if declared {
        body_offset.checked_add(11)?
    } else {
        body_offset
    };
    let compact_candidates =
        compact_termination_reference_offsets(payload, search_start, end, declared);
    match compact_candidates {
        ReferenceOffsets::One(candidate) => Some(candidate),
        ReferenceOffsets::Empty
            if declared && compact_tokenized_single_face_child_at(payload, body_offset) =>
        {
            Some(body_offset)
        }
        ReferenceOffsets::Empty | ReferenceOffsets::Ambiguous => None,
    }
}

fn compact_termination_reference_offsets(
    payload: &[u8],
    start: usize,
    end: usize,
    require_path: bool,
) -> ReferenceOffsets {
    let end = super::DeclaredEnd::of(end, payload.len()).map_or(start, super::DeclaredEnd::get);
    let mut candidates = ReferenceOffsets::Empty;
    for marker in start..end {
        let present = if require_path {
            compact_termination_reference_path_at(payload, marker).is_some()
        } else {
            compact_termination_reference_frame_at(payload, marker).is_some()
        };
        if present {
            candidates.insert(marker);
        }
    }
    candidates
}

pub(super) fn declared_single_face_path(
    payload: &[u8],
    body: usize,
    end: usize,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let search_start = body.checked_add(11)?;
    match compact_termination_reference_offsets(payload, search_start, end, true) {
        ReferenceOffsets::One(marker) => {
            compact_termination_reference_path_at(payload, marker).map(|path| (marker, path))
        }
        ReferenceOffsets::Empty | ReferenceOffsets::Ambiguous => None,
    }
}

enum ReferenceOffsets {
    Empty,
    One(usize),
    Ambiguous,
}

impl ReferenceOffsets {
    fn insert(&mut self, offset: usize) {
        match self {
            Self::Empty => *self = Self::One(offset),
            Self::One(first) if *first != offset => *self = Self::Ambiguous,
            Self::One(_) | Self::Ambiguous => {}
        }
    }
}

fn compact_tokenized_single_face_child_at(payload: &[u8], offset: usize) -> bool {
    if compact_tokenized_face_body_at(payload, offset, 2) {
        return true;
    }
    let declaration = b"\xff\xff\x01\x00\x0c\x00moCompFace_c";
    offset.checked_add(declaration.len()).is_some_and(|body| {
        payload.get(offset..body) == Some(declaration)
            && compact_tokenized_face_body_at(payload, body, 1)
    })
}

fn compact_tokenized_face_body_at(
    payload: &[u8],
    offset: usize,
    leading_class_tokens: usize,
) -> bool {
    let Some(word_count) = leading_class_tokens.checked_add(7_usize) else {
        return false;
    };
    let Some(body_len) = word_count.checked_mul(2_usize) else {
        return false;
    };
    let Some(body) = offset
        .checked_add(body_len)
        .and_then(|stop| payload.get(offset..stop))
    else {
        return false;
    };
    let token_at = |index: usize| {
        index
            .checked_mul(2_usize)
            .and_then(|at| View::u16_le_at(body, at))
    };
    let expected = |extra: usize| leading_class_tokens.checked_add(extra).and_then(token_at);
    (1..=2).contains(&leading_class_tokens)
        && (0..leading_class_tokens).all(|index| token_at(index).is_some_and(is_class_token))
        && token_at(leading_class_tokens) == Some(2)
        && expected(1).is_some_and(is_class_token)
        && expected(2) == Some(0)
        && expected(3).is_some_and(is_class_token)
        && expected(4) == Some(1)
        && expected(5) == Some(0)
        && expected(6).is_some_and(is_class_token)
}

fn compact_single_face_child_body_at(payload: &[u8], offset: usize) -> bool {
    let Some(body) = offset
        .checked_add(11_usize)
        .and_then(|stop| payload.get(offset..stop))
    else {
        return false;
    };
    View::u16_le_at(body, 0).is_some_and(is_class_token)
        && View::u16_le_at(body, 2).is_some_and(is_class_token)
        && body[4..8] == 2u32.to_le_bytes()
        && matches!(body[8], 0 | 0x40)
        && body[9..11] == [0, 0]
}

fn compact_end_spec_identity_at(payload: &[u8], offset: usize) -> bool {
    let Some(end) = offset.checked_add(2_usize) else {
        return false;
    };
    payload
        .get(offset..end)
        .and_then(|bytes| View::u16_le_at(bytes, 0))
        .is_some_and(is_class_token)
        || offset
            .checked_sub(15)
            .and_then(|start| payload.get(start..end))
            == Some(b"\xff\xff\x01\x00\x0b\x00moEndSpec_c".as_slice())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndSpecDirections {
    One,
    Two,
}

fn compact_extrusion_end_spec_header(payload: &[u8], offset: usize, code: u32) -> bool {
    compact_extrusion_end_spec_directions(payload, offset, code) == Some(EndSpecDirections::One)
}

fn compact_extrusion_end_spec_directions(
    payload: &[u8],
    offset: usize,
    code: u32,
) -> Option<EndSpecDirections> {
    let identity = compact_end_spec_identity_at(payload, offset)
        || (code == 2
            && offset
                .checked_add(2_usize)
                .and_then(|two| payload.get(offset..two))
                == Some(&[3, 0])
            && compact_extrusion_traversal_tail_at(payload, offset));
    let slice = |start: usize, end: usize| {
        payload.get(offset.checked_add(start)?..offset.checked_add(end)?)
    };
    let header = identity
        && slice(2, 4) == Some(&[0, 0])
        && View::u32_le_at(payload, offset.checked_add(8_usize)?).is_some_and(|word| word <= 1)
        && View::u32_le_at(payload, offset.checked_add(12_usize)?).is_some_and(|flag| flag <= 1)
        && slice(16, 18) == Some(&[0, 0])
        && slice(18, 22) == Some(code.to_le_bytes().as_slice());
    if !header {
        return None;
    }
    match View::u32_le_at(payload, offset.checked_add(4_usize)?)? {
        0 => Some(EndSpecDirections::Two),
        1 => Some(EndSpecDirections::One),
        _ => None,
    }
}

pub(super) fn compact_single_face_reference_record_at(
    payload: &[u8],
    marker: usize,
) -> Option<super::selections::ComponentPathReference> {
    let count = compact_termination_reference_frame_at(payload, marker)?;
    let cursor = marker.checked_add(18_usize)?;
    if let Some((components, _)) = compact_heterogeneous_component_path(payload, cursor, count) {
        return Some(super::selections::ComponentPathReference(components, None));
    }
    for serialized_roots in [1_usize, 2] {
        let Some(entry_count) = count.checked_sub(serialized_roots) else {
            continue;
        };
        let Some((components, end)) =
            compact_heterogeneous_component_path(payload, cursor, entry_count)
        else {
            continue;
        };
        let source = [0_usize, 4, 8].into_iter().find_map(|gap| {
            let filler = match gap {
                0 => true,
                4 => {
                    end.checked_add(4_usize)
                        .and_then(|stop| payload.get(end..stop))
                        == Some(&[0; 4])
                }
                8 => matches!(
                    end.checked_add(8_usize)
                        .and_then(|stop| payload.get(end..stop)),
                    Some(
                        [0, 0, 0, 0, 0, 0, 0, 0]
                            | [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
                            | [0xa0, 0x86, 0x01, 0x00, 0, 0, 0, 0]
                    )
                ),
                _ => false,
            };
            if !filler {
                return None;
            }
            let terminal = end.checked_add(gap)?;
            if terminal
                .checked_add(8_usize)
                .and_then(|stop| payload.get(terminal..stop))
                == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
            {
                return Some(None);
            }
            let source = View::u32_le_at(payload, terminal.checked_add(20_usize)?)?;
            (payload.get(terminal..terminal.checked_add(20_usize)?)? == [0; 20] && source != 0)
                .then_some(Some(source))
        });
        if let Some(source) = source {
            return Some(super::selections::ComponentPathReference(
                components, source,
            ));
        }
    }
    None
}

/// Decode the component path of an up-to-vertex or offset-from-face
/// termination reference. These vectors share the single-face-reference
/// grammar and may additionally carry a leading identifier-less component
/// cell, `a0 86 01 00` filler words, or an `01 00 00 00` slot word between
/// counted entries.
pub(super) fn compact_termination_reference_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    if let Some(super::selections::ComponentPathReference(components, _)) =
        compact_single_face_reference_record_at(payload, marker)
    {
        return Some(components);
    }
    let count = compact_termination_reference_frame_at(payload, marker)?;
    let entry_at = |offset: usize| -> Option<FeatureInputComponentPathEntry> {
        let instance = payload.get(offset..offset.checked_add(4_usize)?)?;
        if instance[0..2] == [0, 0]
            || instance[0..2] == [0xff, 0xff]
            || instance[2..4] != [0, 0]
            || payload.get(offset.checked_add(4_usize)?..offset.checked_add(6_usize)?)? == [0, 0]
        {
            return None;
        }
        Some(FeatureInputComponentPathEntry {
            instance: Some(View::u16_le_at(instance, 0)?),
            type_signature: payload
                .get(offset.checked_add(4_usize)?..offset.checked_add(16_usize)?)?
                .try_into()
                .ok()?,
            local_id: Some(View::u32_le_at(payload, offset.checked_add(16_usize)?)?),
        })
    };
    let mut cursor = marker.checked_add(18_usize)?;
    if entry_at(cursor).is_some()
        && cursor.checked_add(16_usize).and_then(&entry_at).is_some()
        && cursor
            .checked_add(20_usize)
            .zip(cursor.checked_add(32_usize))
            .and_then(|(a, b)| payload.get(a..b))
            == cursor
                .checked_add(4_usize)
                .zip(cursor.checked_add(16_usize))
                .and_then(|(a, b)| payload.get(a..b))
    {
        cursor = cursor.checked_add(16_usize)?;
    }
    let filler_gap = |offset: usize, gap: usize| -> bool {
        let slice = offset
            .checked_add(gap)
            .and_then(|end| payload.get(offset..end));
        matches!(
            (gap, slice),
            (4, Some([0, 0, 0, 0] | [0xa0, 0x86, 0x01, 0x00]))
                | (
                    8,
                    Some(
                        [0, 0, 0, 0, 0, 0, 0, 0]
                            | [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
                            | [0xa0, 0x86, 0x01, 0x00, 0, 0, 0, 0]
                            | [0x01, 0x00, 0x00, 0x00, 0, 0, 0, 0]
                    )
                )
        ) || (gap == 4
            && slice.is_some_and(|bytes| {
                View::u16_le_at(bytes, 0)
                    .is_some_and(|ordinal| ordinal != 0 && ordinal & 0x8000 == 0)
                    && bytes[2..4] == [0, 0]
            }))
    };
    let ends_with_trailer = |offset: usize| -> bool {
        let mut at = offset;
        while payload.get(at) == Some(&0)
            && at.checked_sub(offset).is_some_and(|len| len < 32_usize)
        {
            let Some(next) = at.checked_add(1_usize) else {
                return false;
            };
            at = next;
        }
        at.checked_sub(offset).is_some_and(|len| len >= 6_usize)
            && (at.checked_add(4_usize).and_then(|end| payload.get(at..end)) == Some(&[1, 0, 0, 0])
                || (View::u32_le_at(payload, at).is_some_and(is_version)
                    && at
                        .checked_add(4_usize)
                        .zip(at.checked_add(8_usize))
                        .and_then(|(start, end)| payload.get(start..end))
                        == Some(&[0; 4])))
    };
    let mut entries = Vec::new();
    let mut seen = 0_usize;
    while seen < count {
        if let Some(gap) = [4_usize, 8_usize].into_iter().find(|&gap| {
            filler_gap(cursor, gap) && cursor.checked_add(gap).and_then(&entry_at).is_some()
        }) {
            cursor = cursor.checked_add(gap)?;
            continue;
        }
        let next_seen = seen.checked_add(1_usize)?;
        if let Some(entry) = entry_at(cursor) {
            let short = next_seen < count
                && cursor
                    .checked_add(16_usize)
                    .and_then(|at| View::u16_le_at(payload, at))
                    .is_some_and(is_class_token)
                && cursor.checked_add(16_usize).and_then(&entry_at).is_some();
            if short {
                entries.push(FeatureInputComponentPathEntry {
                    local_id: None,
                    ..entry
                });
                cursor = cursor.checked_add(16_usize)?;
            } else {
                entries.push(entry);
                cursor = cursor.checked_add(20_usize)?;
            }
            seen = next_seen;
            continue;
        }
        let null_at = [8_usize, 4_usize, 0_usize]
            .into_iter()
            .filter(|&gap| gap == 0 || filler_gap(cursor, gap))
            .filter_map(|gap| cursor.checked_add(gap))
            .find(|&at| {
                at.checked_add(2_usize).and_then(|end| payload.get(at..end)) == Some(&[0, 0])
                    && at.checked_add(2_usize).is_some_and(|after| {
                        (next_seen < count && entry_at(after).is_some())
                            || (next_seen == count && ends_with_trailer(after))
                    })
            });
        match null_at {
            Some(at) => {
                seen = next_seen;
                cursor = at.checked_add(2_usize)?;
            }
            None => break,
        }
    }
    (seen == count && !entries.is_empty()).then_some(entries)
}

fn compact_termination_reference_frame_at(payload: &[u8], marker: usize) -> Option<usize> {
    let (count, selector) = component_vector_at(payload, marker)?;
    is_component_vector_selector(&selector).then_some(count)
}

pub(crate) fn compact_surface_selection_value(
    components: &[FeatureInputComponentPathEntry],
) -> String {
    const PREFIX: &str = "sldprt:feature-input:surface-component-ids:";
    let mut value = String::from(PREFIX);
    push_component_local_ids(&mut value, components);
    value
}

#[cfg(test)]
mod terminations_tests;

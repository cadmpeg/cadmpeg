//! Extrusion terminations, combine selections and sweep paths.

use super::component_paths::{
    component_feature_precedes, component_path_features, component_path_terminal_feature,
    is_dissected_profile_feature, is_profile_feature_object,
};
use super::extrusion_start::WalkedStartTags;
use super::feature_sources::FeatureIndex;
use super::is_class_token;
use super::parameters::value_only_scalar_offset;
use super::scalars::FeatureObjectNames;
use super::selections::{
    compact_child_prefix_at, compact_general_curve_ref_at, compact_heterogeneous_component_path,
    compact_mixed_component_at, compact_mixed_component_path, compact_profile_general_curve_ref_at,
    component_profile_source_at, component_reference_curve_path_at,
    declared_general_curve_profile_prefix, identified_section_prefix_at,
    is_component_vector_selector, is_component_vector_selector_for_role, section_profile_source_at,
    sweep_section_source_at, COMPACT_EDGE_VECTOR_MARKER,
};
use crate::carchive::reader::{
    ForeignEntity, ForeignVertex, WalkedEndSpec, WalkedEndTarget, WalkedEntity,
};
use crate::carchive::rules::endspec::{up_to_vertex_handle_tail, POINT_BYTES};
use crate::classification::{native_object_class, NativeClassKind};
use crate::layout::extrusion_end_spec_header as end_spec;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputComponentPathEntry, FeatureInputLane};
use crate::sole::sole;
use cadmpeg_core::decode::View;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use std::collections::{HashMap, HashSet};

const EPS_TERMINATIONS_ENRICH_HISTORY_EXTRUSION_TERMINATIONS_E9: f64 = 1.0e-9;
/// The largest departure from `1` of the length of a stored unit travel and
/// of the cosine between two travels that agree, and the largest difference,
/// in metres, between coordinates of two stored vertex positions that agree.
const EPS_DEPTH_DIMENSION_TRAVEL: f64 = 1.0e-9;

/// Where the end spec of an extrusion ends it.
#[derive(Clone)]
pub(crate) enum Termination {
    Blind {
        depth_m: Option<f64>,
    },
    /// Blind first direction of an end spec whose second direction is enabled.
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
        /// The model position of the vertex in metres, where the point
        /// reference stores it.
        point: Option<[f64; 3]>,
        /// The vertex that the archive walk read, by the faces that meet at it.
        entity: Option<WalkedEntity>,
        /// The vertex of another document that the archive walk read.
        foreign: Option<ForeignVertex>,
    },
    /// The reference plane of a feature, by the feature's number.
    Plane {
        condition: FaceCondition,
        feature: u32,
    },
    Face {
        condition: FaceCondition,
        reference: FaceReference,
        /// The surface selection that holds the face.
        selection: Option<String>,
        /// The face that the archive walk read: a face of another document, or a face that the compact
        /// scan does not reach.
        walked: Option<WalkedFace>,
        identity: String,
    },
}

/// A face by the `FACE_ID_2001` list of its reference: a face of this part, or of `foreign`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedFace {
    pub(crate) list: Vec<u32>,
    pub(crate) foreign: Option<ForeignEntity>,
}

/// A lane reference with its fallback or a resolved consensus reference.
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

/// Second-direction termination of a two-direction blind end spec.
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
            } => "OffsetFromFace",
            Self::Face {
                condition: FaceCondition::ToFace,
                ..
            }
            | Self::Plane {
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
                // Lanes write their point references at offsets of their own;
                // the stored positions name the vertex in every lane.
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
/// is `1`, and whether the Boolean word at anchor +8 is `1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndSpecAnchor {
    pub(crate) lane: usize,
    pub(crate) offset: usize,
    pub(crate) reversed: bool,
    pub(crate) outside: bool,
}

/// What the end specs of every lane say of each extrusion record, by record
/// id: one entry per lane object of the record.
struct EndSpecs {
    terminations: HashMap<String, Vec<Option<Termination>>>,
    anchors: HashMap<String, Vec<Option<EndSpecAnchor>>>,
    travels: HashMap<String, Vec<Option<[f64; 3]>>>,
    start_conditions: HashMap<String, Vec<super::extrusion_start::StartCondition>>,
    start_offsets: HashMap<String, Vec<StartOffset>>,
    start_faces: HashMap<String, Vec<Option<WalkedFace>>>,
    start_entities: HashMap<String, Vec<Option<StartEntity>>>,
    /// The second end that each lane's walk read, none for a lane whose end has one direction or
    /// was read from the bytes.
    seconds: HashMap<String, Vec<Option<SecondEnd>>>,
}

/// The dimension of a start offset from the profile plane: its name, and the
/// vector from its start point to its end point in model coordinates and
/// metres where its point frame is written.
#[derive(Debug, Clone)]
pub(crate) struct StartOffset {
    pub(crate) dimension: String,
    pub(crate) span: Option<[f64; 3]>,
}

/// The end specs whose reversal word is `1`, by extrusion record id. `walked` holds the end specs
/// of the lane walks.
pub(crate) fn reversed_end_specs(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
) -> Result<HashMap<String, Vec<EndSpecAnchor>>, cadmpeg_core::CodecError> {
    Ok(end_specs(ctx, histories, lanes, walked)?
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
        .collect())
}

/// What the end specs of an extrusion state in every lane that holds it.
#[derive(Clone)]
pub(crate) struct EndSpec {
    pub(crate) start: Option<super::extrusion_start::StartCondition>,
    pub(crate) termination: Option<Termination>,
    /// Whether the reversal word is `1`, where the termination has a side
    /// and every lane that holds the record reads the same word.
    pub(crate) reversed: Option<bool>,
    /// Whether the Boolean word is `1` in every lane: a cut then removes
    /// the material outside its profile.
    pub(crate) outside: bool,
    /// The unit travel of the first direction of a blind end spec, in model
    /// coordinates, that its depth dimension stores in every lane that
    /// stores one.
    pub(crate) travel: Option<[f64; 3]>,
    /// The dimension of an offset start, where every lane that holds one
    /// names the same dimension; its span where every lane that writes one
    /// puts it on the same side.
    pub(crate) start_offset: Option<StartOffset>,
    /// The face that the extrusion starts at, where every start object of the
    /// record names it.
    pub(crate) start_face: Option<WalkedFace>,
    /// The plane or the vertex that the extrusion starts at, where every start
    /// object of the record names it.
    pub(crate) start_entity: Option<StartEntity>,
    /// Where the second direction ends, where `termination` is an end that the
    /// archive walk read for the first of two directions.
    pub(crate) second: Option<SecondEnd>,
}

/// Where the second direction of an extrusion ends, where the archive walk read the end.
#[derive(Clone)]
pub(crate) enum SecondEnd {
    Read(Termination),
    Unread,
}

/// The plane or the vertex that an extrusion starts at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StartEntity {
    pub(crate) entity: WalkedEntity,
    /// The model position of the vertex in metres, where the start object
    /// stores it.
    pub(crate) point: Option<[f64; 3]>,
}

impl EndSpec {
    /// State what `base` states where this end spec does not, and return
    /// whether its end is one that `base` states and this spec's lane holds
    /// unread.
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
        }
        unread
    }
}

/// The end spec of each extrusion that a lane holds, by record id. `walked`
/// gives the start class tags of the lane walks.
pub(crate) fn extrusion_end_specs(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
) -> Result<HashMap<String, EndSpec>, cadmpeg_core::CodecError> {
    let EndSpecs {
        terminations,
        anchors,
        travels,
        start_conditions,
        mut start_offsets,
        mut start_faces,
        mut start_entities,
        seconds,
    } = end_specs(ctx, histories, lanes, walked)?;
    Ok(terminations
        .into_iter()
        .map(|(record, votes)| {
            let termination = consensus_termination_vote(&votes);
            let sided = termination.as_ref().is_some_and(|termination| {
                !matches!(
                    termination,
                    Termination::Symmetric | Termination::ThroughAllBoth
                )
            });
            let reversed = anchors.get(&record).filter(|_| sided).and_then(|anchors| {
                let mut words = anchors
                    .iter()
                    .map(|anchor| anchor.map(|anchor| anchor.reversed));
                let first = words.next()??;
                words.all(|word| word == Some(first)).then_some(first)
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
            let start = start_conditions
                .get(&record)
                .map(|conditions| super::extrusion_start::common_condition(conditions));
            let start_offset = start_offsets
                .remove(&record)
                .filter(|_| start == Some(super::extrusion_start::StartCondition::Offset))
                .and_then(|offsets| common_start_offset(&offsets));
            let start_face = start_faces.remove(&record).and_then(common);
            let start_entity = start_entities.remove(&record).and_then(common);
            let spec = EndSpec {
                start,
                termination,
                reversed,
                outside,
                travel,
                start_offset,
                start_face,
                start_entity,
                second: seconds
                    .get(&record)
                    .and_then(|seconds| common_second(seconds)),
            };
            (record, spec)
        })
        .collect())
}

fn end_specs(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
) -> Result<EndSpecs, cadmpeg_core::CodecError> {
    let mut features_by_id = HashMap::<&str, &crate::records::Feature>::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        // Preserve the first feature selected by the history-order lookup.
        features_by_id.entry(feature.id.as_str()).or_insert(feature);
    }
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
        let scan_end = if lane.native_payload.len() >= 103 {
            lane.native_payload.len() - 103
        } else {
            0
        };
        let mut grouped_blind = HashMap::<String, usize>::new();
        // `compact_extrusion_blind_at` requires `offset + 2..offset + 4 == [0, 0]`
        // and `offset + 4..offset + 8 == 1u32.to_le_bytes()` (`EndSpecDirections::One`).
        let blind_header_tag: &[u8] = &[0, 0, 1, 0, 0, 0];
        let blind_offsets = if scan_end > 0 {
            &lane.native_payload[2..scan_end + 7]
        } else {
            &[][..]
        };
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
                if crate::history::literals::parse_dimension_length_mm(value).is_some_and(|value| {
                    (value.get() - scalar_value.get() * 1000.0).abs()
                        <= EPS_TERMINATIONS_ENRICH_HISTORY_EXTRUSION_TERMINATIONS_E9
                }) {
                    owners.push(feature);
                }
            }
            let [owner] = owners.as_slice() else {
                continue;
            };
            *grouped_blind.entry(owner.id.clone()).or_insert(0_usize) += 1;
        }
        let objects = history_object_offsets(histories, lane);
        let start_tokens =
            super::extrusion_start::start_tokens(&lane.native_payload, walked.lane(&lane.id));
        for (index, (start, feature_id)) in objects.iter().enumerate() {
            let Some(&feature) = features_by_id.get(feature_id.as_str()) else {
                continue;
            };
            if !is_extrusion_end_spec_owner(feature) {
                continue;
            }
            let has_depth =
                feature.parameters.contains_key("Depth") || feature.parameters.contains_key("D1");
            let Ok(start) = usize::try_from(*start) else {
                continue;
            };
            // Cosmetic-thread children may be serialized between an extrusion
            // object and its end spec, and the dissected profile child that
            // immediately follows an extrusion holds its end spec. So may the
            // profile sketch its block holds, which the scan passes only where
            // no end spec stands before it. Other following objects still
            // delimit the scan so a later feature cannot supply the
            // termination.
            let bound = |past_profiles: bool| {
                let mut dissected_child = true;
                for (offset, next_id) in &objects[index + 1..] {
                    if next_id == feature_id {
                        continue;
                    }
                    let child = features_by_id
                        .get(next_id.as_str())
                        .is_some_and(|candidate| {
                            native_object_class(
                                candidate.input_class.as_deref().unwrap_or_default(),
                            ) == NativeClassKind::CosmeticThread
                                || (is_profile_feature_object(candidate)
                                    && (past_profiles
                                        || dissected_child
                                            && is_dissected_profile_feature(candidate)))
                        });
                    dissected_child = false;
                    if !child {
                        return usize::try_from(*offset).unwrap_or(lane.native_payload.len());
                    }
                }
                lane.native_payload.len()
            };
            let bounds = [bound(false), bound(true)];
            let mut end_index = index + 1;
            while let Some((_, next_id)) = objects.get(end_index) {
                if next_id == feature_id {
                    end_index += 1;
                    continue;
                }
                let skip = if let Some(candidate) = features_by_id.get(next_id.as_str()) {
                    is_profile_feature_object(candidate)
                        || native_object_class(candidate.input_class.as_deref().unwrap_or_default())
                            == NativeClassKind::CosmeticThread
                } else {
                    false
                };
                if !skip {
                    break;
                }
                end_index += 1;
            }
            let end = objects
                .get(end_index)
                .and_then(|object| usize::try_from(object.0).ok())
                .unwrap_or(lane.native_payload.len());
            if let Some(condition) = super::extrusion_start::object_condition(
                &lane.native_payload,
                start..end,
                &start_tokens,
            ) {
                start_conditions
                    .entry(feature_id.clone())
                    .or_default()
                    .push(condition);
            }
            for (body, kind) in super::extrusion_start::object_starts(
                &lane.native_payload,
                start..end,
                &start_tokens,
            ) {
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
            let lane_key = lane
                .id
                .rsplit_once('#')
                .map_or(lane.id.as_str(), |(_, key)| key);
            let mut candidates = Vec::new();
            let mut scanned = start;
            for end_spec_end in bounds {
                if !candidates.is_empty() {
                    break;
                }
                let scan_end = (103..end_spec_end).len();
                let from = scanned;
                scanned = scanned.max(scan_end);
                for offset in from..scan_end {
                    if !compact_end_spec_identity_at(&lane.native_payload, offset)
                        && lane.native_payload.get(offset..offset + 2) != Some(&[3, 0])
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
                    let candidate =
                        (|| -> Result<Option<Termination>, cadmpeg_core::CodecError> {
                            if compact_extrusion_blind_at(&lane.native_payload, offset) {
                                let depth_m = owned_depth(&["D1", "Depth"]);
                                return Ok(Some(Termination::Blind { depth_m }));
                            }
                            if let Some(code) = compact_extrusion_two_direction_blind_at(
                                &lane.native_payload,
                                offset,
                            ) {
                                let second = SecondDirection::from_code(code, owned_depth(&["D2"]));
                                return Ok(Some(Termination::BlindTwoDirections {
                                    depth_m: owned_depth(&["D1", "Depth"]),
                                    second,
                                }));
                            }
                            if compact_extrusion_mid_plane_at(&lane.native_payload, offset) {
                                return Ok(Some(Termination::Symmetric));
                            }
                            if let Some(reference) = compact_extrusion_offset_from_face_at(
                                ctx,
                                &lane.native_payload,
                                offset,
                                end_spec_end,
                            )? {
                                return Ok(Some(compact_termination_face_vote(
                                    FaceCondition::OffsetFromFace,
                                    lane,
                                    feature_id,
                                    lane_key,
                                    reference,
                                )));
                            }
                            if compact_extrusion_through_all_both_at(&lane.native_payload, offset) {
                                return Ok(Some(Termination::ThroughAllBoth));
                            }
                            if compact_extrusion_through_all_at(&lane.native_payload, offset) {
                                return Ok(Some(Termination::ThroughAll));
                            }
                            if compact_extrusion_through_next_at(&lane.native_payload, offset) {
                                return Ok(Some(Termination::ThroughNext));
                            }
                            if has_depth {
                                return Ok(None);
                            }
                            if let Some((reference, kind, point_m)) =
                                compact_extrusion_to_vertex_at(
                                    ctx,
                                    &lane.native_payload,
                                    offset,
                                    end_spec_end,
                                )?
                            {
                                let (prefix, point) = match kind {
                                    CompactPointReferenceKind::Point => (
                                        "point-ref",
                                        point_reference_vertex(
                                            &lane.native_payload,
                                            offset + 30,
                                            end_spec_end,
                                            point_m,
                                        ),
                                    ),
                                    CompactPointReferenceKind::EdgeEndpoint { .. } => {
                                        ("edge-endpoint-ref", None)
                                    }
                                };
                                let reference =
                                    format!("sldprt:feature-input:{prefix}:{lane_key}:{reference}");
                                return Ok(Some(Termination::ToVertex {
                                    reference,
                                    point,
                                    entity: None,
                                    foreign: None,
                                }));
                            }
                            Ok(compact_extrusion_to_face_at(
                                ctx,
                                &lane.native_payload,
                                offset,
                                end_spec_end,
                            )?
                            .map(|reference| {
                                compact_termination_face_vote(
                                    FaceCondition::ToFace,
                                    lane,
                                    feature_id,
                                    lane_key,
                                    reference,
                                )
                            }))
                        })()?;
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
                            reversed: View::u32_le_at(
                                &lane.native_payload,
                                offset + end_spec::REVERSAL,
                            ) == Some(1),
                            outside: View::u32_le_at(
                                &lane.native_payload,
                                offset + end_spec::BOOLEAN_WORD,
                            ) == Some(1),
                        };
                        candidates.push((candidate, Some(anchor), travel));
                    }
                }
            }
            let mut second = None;
            let mut ends = walked
                .ends(&lane.id)
                .iter()
                .filter(|walked| (start..end).contains(&walked.kind_at));
            if let (Some(walked), None) = (ends.next(), ends.next()) {
                if candidates.is_empty() {
                    if let Some(read) = walked_end(lane, feature_id, lane_key, lane_index, walked) {
                        candidates.push((read.first, Some(read.anchor), None));
                        second = read.second;
                    }
                } else if let [(vote, ..)] = candidates.as_mut_slice() {
                    walked_target(vote, lane_key, walked);
                }
            }
            let grouped = (grouped_blind.get(feature_id.as_str()) == Some(&1)).then_some((
                Termination::Blind { depth_m: None },
                None,
                None,
            ));
            let chosen = if candidates.len() == 1 {
                candidates.pop()
            } else {
                None
            }
            .or(grouped);
            let (vote, anchor, travel) = match chosen {
                Some((vote, anchor, travel)) => (Some(vote), anchor, travel),
                None => (None, None, None),
            };
            terminations
                .entry(feature_id.clone())
                .or_default()
                .push(vote);
            anchors.entry(feature_id.clone()).or_default().push(anchor);
            seconds.entry(feature_id.clone()).or_default().push(second);
            travels.entry(feature_id.clone()).or_default().push(travel);
        }
    }
    Ok(EndSpecs {
        terminations,
        anchors,
        travels,
        start_conditions,
        start_offsets,
        start_faces,
        start_entities,
        seconds,
    })
}

/// The second end that every lane states: none where no lane states one, and unread where they
/// differ.
fn common_second(seconds: &[Option<SecondEnd>]) -> Option<SecondEnd> {
    let (first, rest) = seconds.split_first()?;
    let agree = |other: &Option<SecondEnd>| match (first, other) {
        (None, None) => true,
        (Some(SecondEnd::Read(first)), Some(SecondEnd::Read(other))) => first.agrees_with(other),
        _ => false,
    };
    if rest.iter().all(agree) {
        first.clone()
    } else {
        Some(SecondEnd::Unread)
    }
}

/// The value that every one of `values` states.
fn common<T: PartialEq>(values: Vec<Option<T>>) -> Option<T> {
    let mut values = values.into_iter();
    let first = values.next()??;
    values
        .all(|value| value.as_ref() == Some(&first))
        .then_some(first)
}

/// The plane or the vertex that the start object of the lane `lane` whose type word stands at
/// `kind_at` names.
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
        WalkedEndTarget::Face { .. } => return None,
    })
}

/// The face that the start object of the lane `lane` whose type word stands at `kind_at` names.
fn start_face(walked: &WalkedStartTags, lane: &str, kind_at: usize) -> Option<WalkedFace> {
    let WalkedEndTarget::Face { list, foreign, .. } = &walked.start(lane, kind_at)?.target else {
        return None;
    };
    Some(WalkedFace {
        list: list.clone()?,
        foreign: foreign.clone(),
    })
}

/// The start offset that every lane names: one dimension, with the span of
/// the lanes that write one where they all lie on one side.
fn common_start_offset(offsets: &[StartOffset]) -> Option<StartOffset> {
    let (first, rest) = offsets.split_first()?;
    if rest
        .iter()
        .any(|offset| offset.dimension != first.dimension)
    {
        return None;
    }
    let mut spans = offsets.iter().filter_map(|offset| offset.span);
    let span = spans.next();
    let span = span.filter(|span| spans.all(|other| dot(*span, other) > 0.0));
    Some(StartOffset {
        dimension: first.dimension.clone(),
        span,
    })
}

/// The travel that every lane which stores one states, or none where two
/// lanes disagree.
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

/// The unit travel that an extrusion depth dimension stores after its value
/// at `value`: the direction from its start point to its end point. An edit
/// of the value leaves the points of the earlier value.
pub(super) fn depth_dimension_travel(payload: &[u8], value: usize) -> Option<[f64; 3]> {
    [DEPTH_DIMENSION_TRAVEL, DEPTH_DIMENSION_TRAVEL_EXTRA_ZERO]
        .iter()
        .find_map(|layout| layout_depth_dimension_travel(payload, value, layout))
}

/// The field offsets of one layout of an extrusion depth dimension.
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

/// The unit travel that one layout of an extrusion depth dimension stores.
fn layout_depth_dimension_travel(
    payload: &[u8],
    value: usize,
    layout: &DepthDimensionTravelLayout,
) -> Option<[f64; 3]> {
    let (start, end, direction) = layout_dimension_points(payload, value, layout)?;
    let span = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let length = dot(span, span).sqrt();
    let unit = (dot(direction, direction).sqrt() - 1.0).abs() <= EPS_DEPTH_DIMENSION_TRAVEL;
    let along = dot(direction, span) >= (1.0 - EPS_DEPTH_DIMENSION_TRAVEL) * length;
    (length > 0.0 && unit && along).then_some(direction)
}

/// The start point, the end point and the direction that a length dimension
/// writes after its value at `value`, in model coordinates, where its point
/// frame is written.
pub(super) fn dimension_points(
    payload: &[u8],
    value: usize,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    [DEPTH_DIMENSION_TRAVEL, DEPTH_DIMENSION_TRAVEL_EXTRA_ZERO]
        .iter()
        .find_map(|layout| layout_dimension_points(payload, value, layout))
}

/// [`dimension_points`] in one layout.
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
    let triple = |field: usize| -> Option<[f64; 3]> {
        let start = at(field)?;
        let mut out = [0.0; 3];
        for (index, coordinate) in out.iter_mut().enumerate() {
            let offset = start.checked_add(index * size_of::<f64>())?;
            *coordinate = View::f64_le_at(payload, offset).filter(|value| value.is_finite())?;
        }
        Some(out)
    };
    View::f64_le_at(payload, at(layout.value)?).filter(|depth| depth.is_finite())?;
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
    ctx: &DecodeContext<'_>,
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    walked: &WalkedStartTags,
) -> Result<(), cadmpeg_core::CodecError> {
    let specs = extrusion_end_specs(ctx, histories, lanes, walked)?;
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
        // The flag belongs to the end spec's own termination: a Keywords end
        // condition that names another one leaves the reversal unread.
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

/// Inserts a lane depth under the first name when the feature has none of the names.
fn insert_missing_depth(
    parameters: &mut std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    names: [&'static str; 2],
    depth_m: Option<f64>,
) -> Result<(), cadmpeg_core::CodecError> {
    if names.iter().any(|name| parameters.contains_key(*name)) {
        return Ok(());
    }
    let Some(depth) = depth_m.and_then(|depth_m| cadmpeg_ir::scalar::Length::new(depth_m * 1000.0))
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
    native_object_class(feature.input_class.as_deref().unwrap_or_default())
        == NativeClassKind::Extrusion
        || matches!(feature.xml_tag.as_str(), "Extrusion" | "Cut")
}

/// The operands a compact combine object stores.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CombineSelection {
    /// The identifiers of the body path that names the target.
    pub(crate) target: String,
    /// The identifiers of the body path that names the last tool.
    pub(crate) tools: String,
}

/// Add target and tool body paths carried by compact combine objects.
pub(crate) fn enrich_history_combine_selections(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<usize, cadmpeg_core::CodecError> {
    let (selections, ambiguous) = combine_selections(histories, lanes);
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

/// The operands of each combine, by its history record, where every lane
/// that holds its object agrees, and the number of combines whose object
/// holds an ambiguous body path.
pub(crate) fn combine_selections(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> (HashMap<String, CombineSelection>, usize) {
    let mut ambiguous_features = HashSet::new();
    let mut selections = HashMap::<String, Vec<Option<CombineSelection>>>::new();
    for lane in lanes {
        let objects = history_object_offsets(histories, lane);
        for (index, (start, feature_id)) in objects.iter().enumerate() {
            let Some(feature) = histories
                .iter()
                .flat_map(|history| &history.features)
                .find(|feature| feature.id == *feature_id)
            else {
                continue;
            };
            if native_object_class(feature.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::Combine
            {
                continue;
            }
            let Ok(start) = usize::try_from(*start) else {
                continue;
            };
            let end = objects
                .get(index + 1)
                .and_then(|object| usize::try_from(object.0).ok())
                .unwrap_or(lane.native_payload.len());
            let mut first = None;
            let mut last = None;
            let mut ambiguous = false;
            if let (Some(scan_start), Some(scan_end)) = (
                start.checked_add(12),
                end.checked_sub(COMPACT_EDGE_VECTOR_MARKER.len()),
            ) {
                for marker in scan_start..scan_end {
                    match compact_body_component_path_state_at(&lane.native_payload, marker) {
                        Some(CompactBodyPath::Complete(_)) => {
                            if first.is_none() {
                                first = Some(marker);
                            }
                            last = Some(marker);
                        }
                        Some(CompactBodyPath::Ambiguous) => {
                            ambiguous = true;
                            ambiguous_features.insert(feature_id.clone());
                        }
                        None => {}
                    }
                }
            }
            let selection = match (first, last) {
                (Some(target), Some(tools)) if target != tools && !ambiguous => {
                    let lane_key = lane
                        .id
                        .rsplit_once('#')
                        .map_or(lane.id.as_str(), |(_, key)| key);
                    Some(CombineSelection {
                        target: format!("sldprt:feature-input:body-path:{lane_key}:{target}"),
                        tools: format!("sldprt:feature-input:body-path:{lane_key}:{tools}"),
                    })
                }
                _ => None,
            };
            selections
                .entry(feature_id.clone())
                .or_default()
                .push(selection);
        }
    }
    let selections = selections
        .into_iter()
        .filter_map(|(feature, votes)| {
            let first = votes.first()?.clone()?;
            votes
                .iter()
                .all(|vote| vote.as_ref() == Some(&first))
                .then_some((feature, first))
        })
        .collect();
    (selections, ambiguous_features.len())
}

/// Add compact general-curve reference identities carried by solid sweeps,
/// and name the ones a feature-identifier reference word places.
pub(crate) fn enrich_history_sweep_profiles(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut profiles = HashMap::<String, Vec<Option<String>>>::new();
    let mut identified = HashSet::<String>::new();
    let mut preferring = HashSet::<String>::new();
    for lane in lanes {
        let objects = history_object_offsets(histories, lane);
        for &(start, ref feature_id) in &objects {
            let mut feature = None;
            for candidate in histories.iter().flat_map(|history| &history.features) {
                if candidate.id == *feature_id {
                    feature = Some(candidate);
                    break;
                }
            }
            let Some(feature) = feature else {
                continue;
            };
            if !matches!(
                native_object_class(feature.input_class.as_deref().unwrap_or_default()),
                NativeClassKind::Sweep
                    | NativeClassKind::SweepCut
                    | NativeClassKind::SweepReferenceSurface
            ) || feature.properties.contains_key("Profile")
            {
                continue;
            }
            let Ok(start) = usize::try_from(start) else {
                continue;
            };
            let Some(end) = sweep_object_end(lane, start, feature) else {
                continue;
            };
            let end = lane
                .classes
                .iter()
                .filter(|class| class.name == "moWireContact_c")
                .filter_map(|class| usize::try_from(class.offset).ok())
                .filter(|offset| (start..end).contains(offset))
                .min()
                .unwrap_or(end);
            let mut stated = Vec::new();
            for class in &lane.classes {
                if class.name != "moGeneralCurveRef_w"
                    || class.offset < u64_from_index(start)
                    || class.offset >= u64_from_index(end)
                {
                    continue;
                }
                let Ok(offset) = usize::try_from(class.offset) else {
                    continue;
                };
                let prefix =
                    declared_general_curve_profile_prefix(&lane.native_payload[..end], offset);
                stated.push((offset, prefix));
            }
            let declared = stated
                .iter()
                .filter_map(|(_, prefix)| *prefix)
                .filter(|prefix| {
                    section_profile_source_at(&lane.native_payload[..end], *prefix).is_some()
                })
                .collect::<Vec<_>>();
            let mut profile_offset = None;
            let mut ambiguous_offset = false;
            let mut source = None;
            let mut ambiguous_source = false;
            let mut observe_offset = |offset| {
                if profile_offset.is_some_and(|existing| existing != offset) {
                    ambiguous_offset = true;
                } else if profile_offset.is_none() {
                    profile_offset = Some(offset);
                }
            };
            let mut observe_source = |value| {
                if source.is_some_and(|existing| existing != value) {
                    ambiguous_source = true;
                } else if source.is_none() {
                    source = Some(value);
                }
            };
            for (offset, prefix) in stated {
                // The child prefix is the subject of the retained identity, in
                // the declared form and the classless form alike.
                observe_offset(prefix.unwrap_or(offset));
                if let Some((value, identifier)) = prefix
                    .and_then(|prefix| sweep_section_source_at(&lane.native_payload[..end], prefix))
                {
                    observe_source(value);
                    if identifier {
                        identified.insert(feature_id.clone());
                    }
                }
            }
            // A declared class states the section of its object. The forms that
            // state no class are read only where no declaration states a
            // prefix, so a second candidate cannot withdraw a stated section: a
            // candidate whose record states a source at another offset charges
            // that choice.
            let candidates = classless_section_candidates(&lane.native_payload[..end], start, end);
            let mut preferred = false;
            for candidate in &candidates {
                if declared.is_empty() {
                    observe_offset(candidate.offset);
                    if let Some((value, identifier)) = candidate.source {
                        observe_source(value);
                        if identifier {
                            identified.insert(feature_id.clone());
                        }
                    }
                } else if candidate.source.is_some() && !declared.contains(&candidate.section) {
                    preferred = true;
                }
            }
            if preferred {
                preferring.insert(feature_id.clone());
            }
            let retained = || {
                profile_offset.map(|offset| {
                    let lane_key = lane
                        .id
                        .rsplit_once('#')
                        .map_or(lane.id.as_str(), |(_, key)| key);
                    format!("sldprt:feature-input:general-curve-ref:{lane_key}:{offset}")
                })
            };
            let profile = if ambiguous_source || ambiguous_offset {
                None
            } else if let Some(source) = source {
                sweep_source_feature(source, feature, histories, |_| true)
                    .map(|target| target.id.clone())
                    .or_else(retained)
            } else {
                retained()
            };
            profiles
                .entry(feature_id.clone())
                .or_default()
                .push(profile);
        }
    }
    let mut notes = Vec::new();
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if feature.properties.contains_key("Profile") {
            continue;
        }
        let Some(votes) = profiles.get(&feature.id) else {
            continue;
        };
        if votes.len() != lanes.len() {
            continue;
        }
        let Some(Some(first)) = votes.first() else {
            continue;
        };
        let mut agreement = true;
        for vote in votes {
            if vote.as_ref() != Some(first) {
                agreement = false;
                break;
            }
        }
        if agreement {
            let profile = first.to_owned();
            feature
                .properties
                .insert(cadmpeg_core::nonblank_literal!("Profile"), profile);
            if identified.contains(&feature.id) {
                notes.push(
                    SldprtLossCode::FeatureSweepSectionSourceAssumed.note(format!(
                        "{} reads its cross-section from a component source record whose reference word holds a feature identifier.",
                        feature.id
                    )),
                );
            }
            if preferring.contains(&feature.id) {
                notes.push(
                    SldprtLossCode::FeatureSweepSectionDeclarationPreferred.note(format!(
                        "{} reads its cross-section from the reference its object declares where a \
                         section candidate that states no class stands at another offset.",
                        feature.id
                    )),
                );
            }
        }
    }
    notes
}

/// A pre-contact cross-section candidate of a sweep object that states no
/// class for it.
struct SectionCandidate {
    /// The offset of the candidate record.
    offset: usize,
    /// The offset of its ten-byte child prefix.
    section: usize,
    /// The source ID the record states, and whether its reference word holds a
    /// feature identifier; `None` where the form states no source.
    source: Option<(u32, bool)>,
}

/// The pre-contact cross-section candidates of a sweep object that state no
/// class, in byte order: the compact forms, and the bare child prefix of the
/// feature-identifier form before the wire contact body. Only the bare prefix
/// and a compact form whose record reads state a source.
fn classless_section_candidates(payload: &[u8], start: usize, end: usize) -> Vec<SectionCandidate> {
    let mut candidates = Vec::new();
    if let Some(scan_end) = end.checked_sub(16) {
        for offset in start..scan_end {
            if compact_general_curve_ref_at(payload, offset) {
                candidates.push(SectionCandidate {
                    offset,
                    section: offset + 6,
                    source: None,
                });
            }
            if compact_profile_general_curve_ref_at(payload, offset) {
                candidates.push(SectionCandidate {
                    offset,
                    section: offset + 6,
                    source: sweep_section_source_at(payload, offset + 6),
                });
            }
        }
    }
    let section_end =
        super::sweeps::read::first_wire_contact_body(payload, start, end).unwrap_or(end);
    for offset in start..section_end {
        if compact_child_prefix_at(payload, offset) {
            continue;
        }
        if identified_section_prefix_at(payload, offset) {
            candidates.push(SectionCandidate {
                offset,
                section: offset,
                source: sweep_section_source_at(payload, offset),
            });
        }
    }
    candidates
}

fn sweep_object_end(
    lane: &FeatureInputLane,
    start: usize,
    feature: &crate::records::Feature,
) -> Option<usize> {
    let end = lane
        .names
        .iter()
        .filter(|name| name.offset > u64_from_index(start))
        .filter(|name| {
            feature.source_value().is_none()
                || name
                    .object_id
                    .and_then(super::super::records::ObjectId::value)
                    != feature.source_value()
        })
        .filter_map(|name| usize::try_from(name.offset).ok())
        .min()
        .unwrap_or(lane.native_payload.len());
    (start < end && end <= lane.native_payload.len()).then_some(end)
}

/// The one feature that `source` names among those `admits` allows, when it
/// precedes `consumer` in its component.
pub(super) fn sweep_source_feature<'a>(
    source: u32,
    consumer: &crate::records::Feature,
    histories: &'a [crate::records::FeatureHistory],
    admits: impl Fn(&crate::records::Feature) -> bool,
) -> Option<&'a crate::records::Feature> {
    sole(
        histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| feature.source_value() == Some(source) && admits(feature)),
    )
    .filter(|&producer| component_feature_precedes(producer.into(), consumer.into()))
}

fn history_object_offsets(
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> Vec<(u64, String)> {
    let names = FeatureObjectNames::new(&lane.names);
    let mut objects = Vec::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        let Some(name) = names.of(feature) else {
            continue;
        };
        let id = feature.id.clone();
        objects.push((name.offset, id));
    }
    objects.sort_unstable_by_key(|left| left.0);
    objects
}

fn component_local_ids(components: &[FeatureInputComponentPathEntry]) -> String {
    let mut local_id = String::new();
    push_component_local_ids(&mut local_id, components);
    local_id
}

/// Append the local identifier of each component to `value`, `_` for one
/// without, with commas between them.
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

/// A compact combine body's source path and the earlier history records it names.
pub(crate) struct CombinePath {
    pub(crate) producer: String,
    pub(crate) dependencies: Vec<String>,
    pub(crate) local_ids: String,
}

/// Resolve a stored body path using the same source-identity and ordering rules
/// as the feature that consumes it.
pub(crate) fn combine_path(
    path: &str,
    consumer: &crate::records::Feature,
    features: &FeatureIndex<'_>,
    lanes: &[FeatureInputLane],
) -> Option<CombinePath> {
    let (prefix, offset) = path.rsplit_once(':')?;
    let offset = offset.parse::<usize>().ok()?;
    let (_, lane_key) = prefix.rsplit_once(':')?;
    let lane = lanes.iter().find(|lane| {
        lane.id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key)
            == lane_key
    })?;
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
    let mut dependencies = Vec::new();
    for component in &components {
        if let Some(record) =
            component_path_terminal_feature(std::slice::from_ref(component), features)
        {
            if precedes(&record) && !dependencies.contains(&record) {
                dependencies.push(record);
            }
        }
    }
    if !dependencies.contains(&producer) {
        dependencies.push(producer.clone());
    }
    Some(CombinePath {
        producer,
        dependencies,
        local_ids: component_local_ids(&components),
    })
}

/// Retain component-reference sweep paths without flattening their instances.
/// The path that the reference-curve component of a sweep names.
#[derive(Clone, PartialEq)]
pub(crate) struct SweepReferencePath {
    /// The component's own key.
    pub(crate) native: String,
    /// The records of the features that the component's path names.
    pub(crate) records: Vec<String>,
}

/// The reference path of each sweep that every lane states alike, by the
/// sweep's record.
pub(crate) fn sweep_reference_paths(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<String, SweepReferencePath> {
    let history_features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let features = FeatureIndex::new(history_features.iter().copied());
    let mut votes = HashMap::<String, Vec<Option<SweepReferencePath>>>::new();
    for lane in lanes {
        let mut classes = lane
            .classes
            .iter()
            .filter(|class| class.name == "moCompReferenceCurve_c");
        let Some(class) = classes.next() else {
            continue;
        };
        if classes.next().is_some() {
            continue;
        }
        let Ok(class_offset) = usize::try_from(class.offset) else {
            continue;
        };
        let Some(wrapper_token) = class_offset
            .checked_sub(2)
            .and_then(|offset| lane.native_payload.get(offset..offset + 2))
        else {
            continue;
        };
        let declared_prefix = class_offset.checked_add(6 + class.name.len());
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let names = FeatureObjectNames::new(&lane.names);
        for feature in &history_features {
            if !matches!(
                native_object_class(feature.input_class.as_deref().unwrap_or_default()),
                NativeClassKind::Sweep
                    | NativeClassKind::SweepCut
                    | NativeClassKind::SweepReferenceSurface
            ) {
                continue;
            }
            let Some(name) = names.of(feature) else {
                continue;
            };
            let Ok(start) = usize::try_from(name.offset) else {
                continue;
            };
            let Some(end) = sweep_object_end(lane, start, feature) else {
                continue;
            };
            let payload = &lane.native_payload[..end];
            let observed = (|| {
                let mut generated = Vec::new();
                if let Some(scan_end) = end.checked_sub(9) {
                    for wrapper in start..scan_end {
                        if payload.get(wrapper..wrapper + 2) != Some(wrapper_token)
                            || payload.get(wrapper + 4..wrapper + 9)
                                != Some(&[0x2b, 0x80, 0x02, 0, 0])
                            || wrapper
                                .checked_sub(2)
                                .is_some_and(|prefix| payload.get(prefix..wrapper) == Some(&[1, 0]))
                        {
                            continue;
                        }
                        let mut candidates = Vec::new();
                        if let Some(marker_end) = end.checked_sub(16) {
                            for marker in wrapper + 4..marker_end {
                                if payload.get(marker..marker + 16)
                                    == Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
                                {
                                    candidates
                                        .push(component_reference_curve_path_at(payload, marker));
                                }
                            }
                        }
                        if candidates.len() != 1 {
                            return None;
                        }
                        let Some(Some(components)) = candidates.pop() else {
                            return None;
                        };
                        let precedes = |id: &String| {
                            features.first_by_id(id).is_some_and(|source| {
                                component_feature_precedes(source, (*feature).into())
                            })
                        };
                        let records = component_path_terminal_feature(&components, &features)
                            .filter(precedes)
                            .map(|_| component_path_features(&components, &features))
                            .unwrap_or_default()
                            .into_iter()
                            .filter(precedes)
                            .collect();
                        let native = format!(
                            "sldprt:feature-input:component-reference-curve:{lane_key}:{wrapper}"
                        );
                        generated.push(SweepReferencePath { native, records });
                    }
                }
                let direct = declared_prefix.filter(|prefix| (start..end).contains(prefix));
                if let Some(prefix) = direct {
                    if !generated.is_empty() {
                        return None;
                    }
                    if let Some(source) = component_profile_source_at(payload, prefix) {
                        if let Some(producer) =
                            sweep_source_feature(source, feature, histories, |_| true)
                        {
                            let records = vec![producer.id.clone()];
                            let native = format!(
                                "sldprt:feature-input:component-reference-curve:{lane_key}:{class_offset}"
                            );
                            return Some(SweepReferencePath { native, records });
                        }
                    }
                    let native = format!(
                        "sldprt:feature-input:component-reference-curve:{lane_key}:{class_offset}"
                    );
                    return Some(SweepReferencePath {
                        native,
                        records: Vec::new(),
                    });
                }
                if generated.len() == 1 {
                    generated.pop()
                } else {
                    None
                }
            })();
            votes.entry(feature.id.clone()).or_default().push(observed);
        }
    }
    votes
        .into_iter()
        .filter_map(|(sweep, choices)| {
            let first = choices.first()?.clone()?;
            (choices.len() == lanes.len()
                && choices.iter().all(|choice| choice.as_ref() == Some(&first)))
            .then_some((sweep, first))
        })
        .collect()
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
    let count = (|| {
        if marker < 12
            || payload.get(marker..marker + 16) != Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
            || !payload
                .get(marker - 8..marker - 4)
                .is_some_and(|selector| is_component_vector_selector_for_role(selector, 3))
            || payload.get(marker + 16..marker + 18) != Some(&[0, 0])
        {
            return None;
        }
        let count = usize::try_from(View::u32_le_at(payload, marker - 12)?)
            .ok()
            .filter(|count| *count != 0)?;
        Some(count)
    })();
    let count = count?;
    compact_body_component_entries_at(payload, marker + 18, count)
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
        !components.last().is_some_and(|component| {
            component.local_id.is_some()
                && end
                    .checked_sub(4)
                    .and_then(|offset| compact_mixed_component_at(payload, offset, 1))
                    .is_some_and(|(entry, _)| entry.instance.is_some())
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
        let (components, end) = parse(count - 1)?;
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
    payload.get(end..end + 8) == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
        || payload.get(end..end + 10) == Some(&[0; 10])
}

fn compact_extrusion_through_all_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 1)
        && (compact_extrusion_traversal_tail_at(payload, offset)
            || compact_extrusion_dimensioned_traversal_at(payload, offset)
            || compact_extrusion_dimension_child_at(payload, offset + 26).is_some())
}

fn compact_extrusion_dimensioned_traversal_at(payload: &[u8], offset: usize) -> bool {
    payload.get(offset + 26..offset + 30) == Some(&[0; 4])
        && payload.get(offset + 30..offset + 34) == Some(&[1, 0, 0, 1])
        && payload
            .get(offset + 34..offset + 44)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && payload.get(offset + 44..offset + 48) == Some(&1u32.to_le_bytes())
        && payload
            .get(offset + 48..offset + 68)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && compact_extrusion_dimension_child_at(payload, offset + 68).is_some()
}

fn compact_extrusion_blind_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 0)
        && (compact_extrusion_dimension_child_at(payload, offset + 26).is_some()
            || compact_extrusion_dimension_child_at(payload, offset + 22).is_some())
}

fn compact_extrusion_through_next_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_header(payload, offset, 2)
        && compact_extrusion_traversal_tail_at(payload, offset)
}

/// Through-all in both directions. Two carriers exist: a first-direction
/// traversal code `1` with second-direction code `1` and the shared traversal
/// tail, and the dedicated code `9` whose second-direction word is `1` and
/// whose retained blind dimension child follows immediately.
fn compact_extrusion_through_all_both_at(payload: &[u8], offset: usize) -> bool {
    (compact_extrusion_two_direction_header(payload, offset, 1)
        && payload.get(offset + 26..offset + 30) == Some(&[0, 0, 0, 0])
        && compact_extrusion_traversal_body_at(payload, offset))
        || (compact_extrusion_end_spec_directions(payload, offset, 9).is_some()
            && payload.get(offset + 22..offset + 26) == Some(&[1, 0, 0, 0])
            && compact_extrusion_dimension_child_at(payload, offset + 26).is_some())
}

fn compact_extrusion_two_direction_header(payload: &[u8], offset: usize, code: u32) -> bool {
    compact_extrusion_end_spec_directions(payload, offset, code) == Some(EndSpecDirections::Two)
        && payload.get(offset + 22..offset + 26) == Some(&[1, 0, 0, 0])
}

fn compact_extrusion_traversal_tail_at(payload: &[u8], offset: usize) -> bool {
    payload.get(offset + 26..offset + 30) == Some(&[0, 0, 0, 0])
        && compact_extrusion_traversal_body_from(payload, offset + 30)
}

/// Shared traversal run from `+30`: the `[1, 0, 0, 1]` marker and the fixed
/// zero fill through the `+90` word.
fn compact_extrusion_traversal_body_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_traversal_body_from(payload, offset + 30)
}

fn compact_extrusion_traversal_body_from(payload: &[u8], start: usize) -> bool {
    payload.get(start..start + 4) == Some(&[1, 0, 0, 1])
        && payload
            .get(start + 4..start + 60)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && payload
            .get(start + 60..start + 64)
            .is_some_and(|word| word == [0, 0, 1, 0] || word == [1, 0, 0, 0])
        && payload
            .get(start + 64..start + 70)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && compact_extrusion_traversal_follow_on_at(payload, start + 70)
}

fn compact_extrusion_traversal_follow_on_at(payload: &[u8], offset: usize) -> bool {
    let Some(bytes) = payload.get(offset..offset + 4) else {
        return false;
    };
    if bytes == [0, 0, 0, 0]
        || (bytes[1] & 0x80 != 0 && bytes[2..4] == [0, 0])
        || bytes == [0xff, 0xff, 1, 0]
    {
        return true;
    }
    bytes[1] & 0x80 != 0
        && payload.get(offset + 2..offset + 6) == Some(&5u32.to_le_bytes())
        && compact_extrusion_dimension_child_at(payload, offset + 6).is_some()
}

/// Blind first direction with the second direction enabled. Returns the
/// second-direction termination code.
fn compact_extrusion_two_direction_blind_at(payload: &[u8], offset: usize) -> Option<u32> {
    if compact_extrusion_end_spec_directions(payload, offset, 0)? != EndSpecDirections::Two
        || compact_extrusion_dimension_child_at(payload, offset + 26).is_none()
    {
        return None;
    }
    compact_extrusion_second_direction_code(payload, offset)
}

/// What the archive walk read of the ends of an extrusion.
struct WalkedEnds {
    first: Termination,
    second: Option<SecondEnd>,
    anchor: EndSpecAnchor,
}

/// The end codes of an end spec, of either direction.
mod end_code {
    pub(super) const BLIND: u32 = 0;
    pub(super) const THROUGH_ALL: u32 = 1;
    pub(super) const THROUGH_NEXT: u32 = 2;
    pub(super) const TO_VERTEX: u32 = 3;
    pub(super) const TO_SURFACE: u32 = 4;
    pub(super) const OFFSET_FROM_SURFACE: u32 = 5;
    pub(super) const THROUGH_ALL_BOTH: u32 = 9;
}

/// The ends of an end spec that the archive walk read in a form that the compact scan does not
/// know. The references that follow the header name the target of the first direction, then that
/// of the second; an end that needs one takes the next.
fn walked_end(
    lane: &FeatureInputLane,
    feature_id: &str,
    lane_key: &str,
    lane_index: usize,
    walked: &WalkedEndSpec,
) -> Option<WalkedEnds> {
    let payload = &lane.native_payload;
    let offset = walked.header.checked_sub(end_spec::ZERO_AFTER_CLASS)?;
    let word = |at: usize| View::u32_le_at(payload, offset + at);
    let kind = View::u32_le_at(payload, walked.kind_at)?;
    let second_code = View::u32_le_at(payload, walked.kind_at + 4)?;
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
                } => Termination::ToVertex {
                    foreign: foreign.clone(),
                    reference: format!("sldprt:feature-input:point-ref:{lane_key}:{at}"),
                    point: stored_vertex_point(payload, *at, walked.end),
                    entity: entity.clone(),
                },
                _ => return None,
            },
            end_code::TO_SURFACE | end_code::OFFSET_FROM_SURFACE => {
                let condition = if code == end_code::TO_SURFACE {
                    FaceCondition::ToFace
                } else {
                    FaceCondition::OffsetFromFace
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
    };
    Some(WalkedEnds {
        first,
        second,
        anchor,
    })
}

/// The face vote `vote` with the face that the archive walk read as `list`, where no surface
/// selection states it.
fn walked_face(
    mut vote: Termination,
    list: Option<&Vec<u32>>,
    foreign: Option<&ForeignEntity>,
) -> Termination {
    if let (
        Termination::Face {
            selection: None,
            walked,
            identity,
            ..
        },
        Some(list),
    ) = (&mut vote, list)
    {
        // Each lane writes the reference at an offset of its own; the list is the face's.
        *identity = format!("{foreign:?}:{list:?}");
        *walked = Some(WalkedFace {
            list: list.clone(),
            foreign: foreign.cloned(),
        });
    }
    vote
}

/// Gives the vote `vote` of the compact scan what the archive walk read at the same reference: the
/// face or the vertex. The surface selection of a reference to a face of another document holds the
/// identity of that face, which names no face of this part.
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
                walked,
                identity,
                ..
            },
        ) if *reference == single_face_reference(lane_key, *marker) => {
            if foreign.is_some() {
                *identity = format!("{foreign:?}:{list:?}");
            }
            *walked = Some(WalkedFace {
                list: list.clone(),
                foreign: foreign.clone(),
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

/// The reference of the face reference whose marker stands at `marker` in the lane `lane_key`.
fn single_face_reference(lane_key: &str, marker: usize) -> String {
    format!("sldprt:feature-input:single-face-ref:{lane_key}:{marker}")
}

/// Mid-plane is one symmetric extent in either direction count; the stored
/// second-direction code has no effect.
fn compact_extrusion_mid_plane_at(payload: &[u8], offset: usize) -> bool {
    compact_extrusion_end_spec_directions(payload, offset, 6).is_some()
        && compact_extrusion_second_direction_code(payload, offset).is_some()
        && compact_extrusion_dimension_child_at(payload, offset + 26).is_some()
}

fn compact_extrusion_second_direction_code(payload: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(payload, offset + 22).filter(|code| matches!(code, 0..=6 | 9))
}

/// Validate the owned dimension child at `child` and return the offset just
/// past its fixed tail.
fn compact_extrusion_dimension_child_at(payload: &[u8], child: usize) -> Option<usize> {
    let declaration = b"\xff\xff\x01\x00\x16\x00moDisplayDistanceDim_c";
    let block = if payload.get(child..child + declaration.len()) == Some(declaration) {
        child + declaration.len()
    } else if payload
        .get(child + 1)
        .is_some_and(|byte| byte & 0x80 != 0 && *byte != 0xff)
    {
        child + 2
    } else {
        return None;
    };
    (payload.get(block..block + 16).is_some_and(|bytes| {
        bytes.iter().enumerate().all(|(index, byte)| match index {
            8 => matches!(*byte, 0 | 0x40),
            9 => byte.trailing_zeros() >= 3,
            _ => *byte == 0,
        })
    }) && payload.get(block + 16..block + 20) == Some(&[0xff, 0xff, 0, 0])
        && payload
            .get(block + 20)
            .is_some_and(|byte| *byte == 1 || *byte == 3)
        && payload.get(block + 21..block + 25) == Some(&[0xff, 0xff, 0xff, 0xff])
        && payload.get(block + 25..block + 29) == Some(&[0, 0, 0, 0])
        && payload
            .get(block + 29..block + 33)
            .is_some_and(|value| value == (-1.0f32).to_le_bytes() || value == [0; 4]))
    .then_some(block + 33)
}

/// Form of the point reference owned by an up-to-vertex end spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::resolved_features) enum CompactPointReferenceKind {
    /// Direct vertex reference; the final path entry's component id is the
    /// feature-local vertex id.
    Point,
    /// Edge endpoint reference; the path selects an edge and the endpoint
    /// selector stays native.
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
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Result<Option<CompactVertexEnd>, cadmpeg_core::CodecError> {
    let header = (|| {
        let end = super::DeclaredEnd::of(end, payload.len())?.get();
        let payload = payload.get(..end)?;
        if !compact_extrusion_end_spec_header(payload, offset, 3)
            || compact_extrusion_second_direction_code(payload, offset).is_none()
            || payload.get(offset + 26..offset + 30) != Some(&[0, 0, 0, 0])
        {
            return None;
        }
        let child = offset + 30;
        Some((payload, child, end))
    })();
    let Some((payload, child, end)) = header else {
        return Ok(None);
    };
    let point_declaration = b"\xff\xff\x01\x00\x0c\x00moPointRef_w";
    let endpoint_declaration = b"\xff\xff\x01\x00\x0f\x00moEndPointRef_w";
    let token_at = |at: usize| payload.get(at + 1).is_some_and(|byte| byte & 0x80 != 0);
    let point_body_at = |body: usize| {
        token_at(body)
            && payload.get(body + 2..body + 4).is_some_and(|bytes| {
                bytes == [0xa9, 0x80] || bytes == [0x2b, 0x80] || bytes == [0x2d, 0x80]
            })
            && payload.get(body + 4..body + 9) == Some(&[2, 0, 0, 0, 0])
    };
    let point_m = stored_vertex(payload, child, end);
    let marker = match compact_termination_reference_offsets(ctx, payload, child, end, true)? {
        ReferenceOffsets::One(marker) => Some(marker),
        // A reference to a sketch point has no component path; its vertex
        // still stands after the reference's handle block.
        ReferenceOffsets::Empty if point_m.is_some() => None,
        ReferenceOffsets::Empty | ReferenceOffsets::Ambiguous => return Ok(None),
    };
    let kind = (|| {
        let kind = if (payload.get(child..child + point_declaration.len())
            == Some(point_declaration)
            && point_body_at(child + point_declaration.len()))
            || point_body_at(child)
            || (token_at(child) && point_body_at(child + 2))
        {
            CompactPointReferenceKind::Point
        } else if payload.get(child..child + endpoint_declaration.len())
            == Some(endpoint_declaration)
        {
            let edge_declaration = b"\xff\xff\x01\x00\x0c\x00moCompEdge_c";
            let inner = child + endpoint_declaration.len();
            let body = inner + edge_declaration.len();
            if payload.get(inner..inner + edge_declaration.len()) != Some(edge_declaration)
                || payload.get(body + 1).is_none_or(|byte| byte & 0x80 == 0)
                || payload.get(body + 2..body + 7) != Some(&[2, 0, 0, 0, 0x40])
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
    Ok(kind.map(|kind| (marker.unwrap_or(child), kind, point_m)))
}

/// The reference offset (its path marker, or its child where it has no
/// path), the kind of an up-to-vertex end spec's point reference, and the
/// vertex the spec stores, in metres.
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
    let mut handles = memchr::memmem::find_iter(window, &HANDLE).map(|at| start + at);
    let handle = handles.next()?;
    if handles.next().is_some() {
        return None;
    }
    if payload.get(handle + 12..handle + 16) != Some(&[0; 4]) {
        return None;
    }
    let pointer_end = handle.checked_sub(14).filter(|at| *at >= start);
    let lead = pointer_end
        .and_then(|at| memchr::memmem::rfind(payload.get(start..at.checked_sub(2)?)?, &LEAD))
        .map(|at| start + at);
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
    let tail = payload.get(handle + 20..end)?;
    let tail_len = up_to_vertex_handle_tail(tail, &copies)?;
    if tail_len == 12
        && tail
            .get(10..10 + POINT_BYTES)
            .is_some_and(|point| copies.contains(&point))
    {
        return None;
    }
    let point_at = handle + 20 + tail_len;
    if point_at + POINT_BYTES > end {
        return None;
    }
    let mut point = [0.0; 3];
    for (index, value) in point.iter_mut().enumerate() {
        *value =
            View::f64_le_at(payload, point_at + 8 * index).filter(|value| value.is_finite())?;
    }
    Some(point)
}

/// The model position, in metres, of the vertex that an up-to-vertex end
/// spec's point reference from `child` to `end` names: the position that
/// `stored_vertex_point` reads, else `held`, the vertex that the point
/// reference stores after its handle block.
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
    use super::extrusion_start::{
        handle_run_len, handle_run_point, object_pointer_at, vertex_block,
    };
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
            View::u32_le_at(bounded, run + 4 * words + tail::VERSION)
                .is_some_and(|version| version != 0)
                && bounded.get(run + 8 * words + tail::LEN..run + 8 * words + tail::LEN + 4)
                    != Some(&POINT_HANDLE_SENTINEL)
        })
        .find_map(|run| handle_run_point(bounded, run).map(|(point, _)| point))
}

pub(super) fn compact_extrusion_offset_from_face_at(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Result<Option<usize>, cadmpeg_core::CodecError> {
    let header = (|| {
        let end = super::DeclaredEnd::of(end, payload.len())?.get();
        let payload = payload.get(..end)?;
        if !compact_extrusion_end_spec_header(payload, offset, 5)
            || payload.get(offset + 22..offset + 26) != Some(&[0, 0, 0, 0])
        {
            return None;
        }
        let resume = compact_extrusion_dimension_child_at(payload, offset + 26)?;
        Some((payload, resume, end))
    })();
    let Some((payload, resume, end)) = header else {
        return Ok(None);
    };
    let declaration = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
    let mut candidates = ReferenceOffsets::Empty;
    let Some(scan_end) = end.checked_sub(2) else {
        return Ok(None);
    };
    for anchor in resume..scan_end {
        if payload.get(anchor..anchor + 3) != Some(&[1, 1, 0]) {
            continue;
        }
        let child = anchor + 3;
        let body = if payload.get(child..child + declaration.len()) == Some(declaration) {
            child + declaration.len()
        } else {
            child
        };
        // The reference body opens with lane tokens followed by the selector.
        let Some(open_start) = body.checked_add(2) else {
            return Ok(None);
        };
        let Some(open_end) = body.checked_add(9).map(|offset| offset.min(end)) else {
            return Ok(None);
        };
        for open in (open_start..open_end).filter(|cursor| {
            cursor.checked_add(7).is_some_and(|stop| stop <= end)
                && payload.get(cursor - 1).is_some_and(|byte| byte & 0x80 != 0)
                && payload.get(*cursor..cursor + 7) == Some(&[2, 0, 0, 0, 0x40, 0, 0])
        }) {
            match compact_termination_reference_offsets(ctx, payload, open, end, true)? {
                ReferenceOffsets::Empty => {}
                ReferenceOffsets::One(marker) => candidates.insert(marker),
                ReferenceOffsets::Ambiguous => candidates = ReferenceOffsets::Ambiguous,
            }
        }
    }
    Ok(match candidates {
        ReferenceOffsets::One(marker) => Some(marker),
        _ => None,
    })
}

pub(super) fn compact_extrusion_to_face_at(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Result<Option<usize>, cadmpeg_core::CodecError> {
    let header = (|| {
        let end = super::DeclaredEnd::of(end, payload.len())?.get();
        let payload = payload.get(..end)?;
        // Older end-spec streams encode the `moEndSpec_c` class as the fixed
        // two-byte token `03 00`; their remaining header and child grammar is
        // identical. Keep that token scoped to the to-face form whose required
        // single-face child independently validates the interpretation.
        let legacy_header = payload.get(offset..offset + 2) == Some(&[3, 0])
            && payload.get(offset + 2..offset + 12) == Some(&[0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
            && View::u32_le_at(payload, offset + 12).is_some_and(|flag| flag <= 1)
            && payload.get(offset + 16..offset + 18) == Some(&[0, 0])
            && payload.get(offset + 18..offset + 22) == Some(&[4, 0, 0, 0]);
        if !(compact_extrusion_end_spec_header(payload, offset, 4) || legacy_header)
            || View::u32_le_at(payload, offset + 22).is_none_or(|flag| flag > 1)
            || payload.get(offset + 26..offset + 30) != Some(&[0, 0, 0, 0])
            || payload.get(offset + 30..offset + 33) != Some(&[1, 1, 0])
        {
            return None;
        }
        let declaration = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
        let child = offset + 33;
        let declared = payload.get(child..child + declaration.len()) == Some(declaration);
        let body_offset = if declared {
            child + declaration.len()
        } else if compact_single_face_child_body_at(payload, child + 2) {
            child + 2
        } else {
            return None;
        };
        if !declared && !compact_single_face_child_body_at(payload, body_offset) {
            return None;
        }
        // A declared child begins with a fixed body header. Starting the marker
        // search at that header lets the legacy path decoder reinterpret the
        // header as a second, spurious compact reference. The modern marker is
        // always after the header; an undeclared legacy child still needs the
        // body offset as its fallback anchor.
        let search_start = if declared {
            body_offset.checked_add(11)?
        } else {
            body_offset
        };
        Some((payload, search_start, end, declared, body_offset))
    })();
    let Some((payload, search_start, end, declared, body_offset)) = header else {
        return Ok(None);
    };
    let compact_candidates =
        compact_termination_reference_offsets(ctx, payload, search_start, end, declared)?;
    match compact_candidates {
        ReferenceOffsets::One(candidate) => Ok(Some(candidate)),
        ReferenceOffsets::Empty
            if declared && compact_tokenized_single_face_child_at(payload, body_offset) =>
        {
            Ok(Some(body_offset))
        }
        ReferenceOffsets::Empty => {
            Ok(
                legacy_single_face_reference_path_at(ctx, payload, body_offset)?
                    .map(|_| body_offset),
            )
        }
        ReferenceOffsets::Ambiguous => Ok(None),
    }
}

fn compact_termination_reference_offsets(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    start: usize,
    end: usize,
    require_path: bool,
) -> Result<ReferenceOffsets, cadmpeg_core::CodecError> {
    let end = super::DeclaredEnd::of(end, payload.len()).map_or(start, super::DeclaredEnd::get);
    let mut candidates = ReferenceOffsets::Empty;
    for marker in start..end {
        let present = if require_path {
            compact_termination_reference_path_at(ctx, payload, marker)?.is_some()
        } else {
            compact_termination_reference_frame_at(payload, marker).is_some()
        };
        if present {
            candidates.insert(marker);
        }
    }
    Ok(candidates)
}

/// The marker and the component path of the `moSingleFaceRef_w` child whose
/// class ends at `body`, where the bytes up to `end` hold one reference.
pub(super) fn declared_single_face_path(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    body: usize,
    end: usize,
) -> Result<Option<(usize, Vec<FeatureInputComponentPathEntry>)>, cadmpeg_core::CodecError> {
    // The modern marker follows the declared child's fixed body header.
    let Some(search_start) = body.checked_add(11) else {
        return Ok(None);
    };
    match compact_termination_reference_offsets(ctx, payload, search_start, end, true)? {
        ReferenceOffsets::One(marker) => {
            Ok(compact_termination_reference_path_at(ctx, payload, marker)?
                .map(|path| (marker, path)))
        }
        ReferenceOffsets::Empty | ReferenceOffsets::Ambiguous => Ok(None),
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
    payload.get(offset..offset + declaration.len()) == Some(declaration)
        && compact_tokenized_face_body_at(payload, offset + declaration.len(), 1)
}

fn compact_tokenized_face_body_at(
    payload: &[u8],
    offset: usize,
    leading_class_tokens: usize,
) -> bool {
    let word_count = leading_class_tokens + 7;
    let Some(body) = payload.get(offset..offset + word_count * 2) else {
        return false;
    };
    let token_at = |index: usize| View::u16_le_at(body, index * 2);
    (1..=2).contains(&leading_class_tokens)
        && (0..leading_class_tokens).all(|index| token_at(index).is_some_and(is_class_token))
        && token_at(leading_class_tokens) == Some(2)
        && token_at(leading_class_tokens + 1).is_some_and(is_class_token)
        && token_at(leading_class_tokens + 2) == Some(0)
        && token_at(leading_class_tokens + 3).is_some_and(is_class_token)
        && token_at(leading_class_tokens + 4) == Some(1)
        && token_at(leading_class_tokens + 5) == Some(0)
        && token_at(leading_class_tokens + 6).is_some_and(is_class_token)
}

fn compact_single_face_child_body_at(payload: &[u8], offset: usize) -> bool {
    let Some(body) = payload.get(offset..offset + 11) else {
        return false;
    };
    View::u16_le_at(body, 0).is_some_and(is_class_token)
        && View::u16_le_at(body, 2).is_some_and(is_class_token)
        && body[4..8] == 2u32.to_le_bytes()
        && matches!(body[8], 0 | 0x40)
        && body[9..11] == [0, 0]
}

/// End-spec children carry their class at the anchor: either a lane-scoped
/// class token or a direct `moEndSpec_c` declaration ending at the anchor.
/// Header-shaped runs without this identity belong to fillet edge-set records.
fn compact_end_spec_identity_at(payload: &[u8], offset: usize) -> bool {
    payload
        .get(offset..offset + 2)
        .and_then(|bytes| View::u16_le_at(bytes, 0))
        .is_some_and(is_class_token)
        || offset
            .checked_sub(15)
            .and_then(|start| payload.get(start..offset + 2))
            == Some(b"\xff\xff\x01\x00\x0b\x00moEndSpec_c".as_slice())
}

/// Direction count at anchor `+4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndSpecDirections {
    /// `1`: the extrusion travels in the first direction only.
    One,
    /// `0`: the second direction is enabled.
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
            && payload.get(offset..offset + 2) == Some(&[3, 0])
            && compact_extrusion_traversal_tail_at(payload, offset));
    let header = identity
        && payload.get(offset + 2..offset + 4) == Some(&[0, 0])
        && View::u32_le_at(payload, offset + 8).is_some_and(|word| word <= 1)
        && View::u32_le_at(payload, offset + 12).is_some_and(|flag| flag <= 1)
        && payload.get(offset + 16..offset + 18) == Some(&[0, 0])
        && payload.get(offset + 18..offset + 22) == Some(code.to_le_bytes().as_slice());
    if !header {
        return None;
    }
    match View::u32_le_at(payload, offset + 4)? {
        0 => Some(EndSpecDirections::Two),
        1 => Some(EndSpecDirections::One),
        _ => None,
    }
}

fn compact_single_face_reference_path_at(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    marker: usize,
) -> Result<Option<Vec<FeatureInputComponentPathEntry>>, cadmpeg_core::CodecError> {
    if let Some(super::selections::ComponentPathReference(components, _)) =
        compact_single_face_reference_record_at(payload, marker)
    {
        return Ok(Some(components));
    }
    legacy_single_face_reference_path_at(ctx, payload, marker)
}

struct LegacyFacePathSearch<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    payload: &'a [u8],
    entries: Vec<FeatureInputComponentPathEntry>,
    complete: Option<Vec<FeatureInputComponentPathEntry>>,
    ambiguous: bool,
    /// The cursor, remaining entry count and slot form of each state from
    /// which no terminal is reachable.
    failed: HashSet<(usize, usize, bool)>,
}

impl LegacyFacePathSearch<'_, '_> {
    fn entry_at(&self, offset: usize) -> Option<FeatureInputComponentPathEntry> {
        let instance = self.payload.get(offset..offset + 4)?;
        let signature: [u8; 12] = self.payload.get(offset + 4..offset + 16)?.try_into().ok()?;
        (View::u16_le_at(instance, 0).is_some_and(is_class_token)
            && instance[2..4] == [0, 0]
            && signature[0..2] != [0, 0])
        .then(|| FeatureInputComponentPathEntry {
            instance: View::u16_le_at(instance, 0),
            type_signature: signature.into(),
            local_id: None,
        })
    }

    fn terminal_at(&self, offset: usize) -> bool {
        self.payload.get(offset..offset + 8) == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
            || [20usize, 24].into_iter().any(|zero_count| {
                self.payload
                    .get(offset..offset + zero_count)
                    .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
                    && View::u32_le_at(self.payload, offset + zero_count)
                        .is_some_and(|source| source != 0)
            })
    }

    /// Collects the complete paths from `cursor`. Returns whether any path
    /// from it reaches a terminal.
    fn visit(
        &mut self,
        cursor: usize,
        remaining: usize,
        has_path_slots: bool,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        const OPERATION: &str = "decode SLDPRT legacy face component path";
        if self.ambiguous {
            return Ok(true);
        }
        let state = (cursor, remaining, has_path_slots);
        if self.failed.contains(&state) {
            return Ok(false);
        }
        let ctx = self.ctx;
        let _depth = ctx.enter_nested(OPERATION)?;
        if remaining == 0 {
            if !self.terminal_at(cursor) {
                return Ok(false);
            }
            if let Some(complete) = &self.complete {
                if complete != &self.entries {
                    self.ambiguous = true;
                }
            } else {
                let mut complete = Vec::new();
                complete.extend_from_slice(&self.entries);
                self.complete = Some(complete);
            }
            return Ok(true);
        }
        let Some(entry) = self.entry_at(cursor) else {
            return Ok(false);
        };
        let mut reached = false;
        for with_local_id in [true, false] {
            let mut entry = entry.clone();
            let end = if with_local_id {
                let Some(bytes) = self.payload.get(cursor + 16..cursor + 20) else {
                    continue;
                };
                entry.local_id = View::u32_le_at(bytes, 0);
                cursor + 20
            } else {
                cursor + 16
            };
            let entry_count = self.entries.len();
            self.entries.push(entry);
            for slot_bytes in [0usize, 4] {
                if slot_bytes == 4
                    && (!has_path_slots
                        || !View::u32_le_at(self.payload, end)
                            .is_some_and(|slot| (1..=u32::from(u16::MAX)).contains(&slot)))
                {
                    continue;
                }
                for gap in [0usize, 2, 4, 6, 8] {
                    let next = end + slot_bytes;
                    if self
                        .payload
                        .get(next..next + gap)
                        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
                    {
                        reached |= self.visit(next + gap, remaining - 1, has_path_slots)?;
                    }
                }
            }
            self.entries.truncate(entry_count);
        }
        if !reached {
            self.failed.insert(state);
        }
        Ok(reached)
    }
}

fn legacy_single_face_reference_path_at(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    body: usize,
) -> Result<Option<Vec<FeatureInputComponentPathEntry>>, cadmpeg_core::CodecError> {
    let header_valid = (|| {
        let header = payload.get(body..body + 19)?;
        let class_token = View::u16_le_at(header, 0)?;
        let component_token = View::u16_le_at(header, 2)?;
        let owner = View::u32_le_at(header, 11)?;
        if !is_class_token(class_token)
            || !is_class_token(component_token)
            || header[4..8] != 2u32.to_le_bytes()
            || !matches!(header[8], 0 | 0x40)
            || header[9..11] != [0, 0]
            || owner == 0
            || header[15..19] != owner.to_le_bytes()
        {
            return None;
        }
        Some(())
    })();
    if header_valid.is_none() {
        return Ok(None);
    }
    let mut search = LegacyFacePathSearch {
        ctx,
        payload,
        entries: Vec::new(),
        complete: None,
        ambiguous: false,
        failed: HashSet::new(),
    };
    for control in [body + 44, body + 48, body + 84, body + 88] {
        let Some(prefix) = payload.get(control..control + 40) else {
            continue;
        };
        let Some(filler) = payload.get(body + 19..control) else {
            continue;
        };
        let padded = filler.len() >= 16
            && filler.windows(16).enumerate().any(|(start, window)| {
                window.iter().all(|byte| *byte == 0xff)
                    && filler[..start].iter().all(|byte| *byte == 0)
                    && filler[start + 16..].iter().all(|byte| *byte == 0)
            });
        if !filler.iter().all(|byte| *byte == 0) && !padded {
            continue;
        }
        let Some(token) = View::u16_le_at(prefix, 0) else {
            return Ok(None);
        };
        let Some(count) = View::u32_le_at(prefix, 10).and_then(|count| usize::try_from(count).ok())
        else {
            return Ok(None);
        };
        if !is_class_token(token)
            || prefix[2..6] != 1u32.to_le_bytes()
            || prefix[6..10] != [0; 4]
            || !(1..=64).contains(&count)
            || !is_component_vector_selector(&prefix[14..18])
            || prefix[22..30] != prefix[30..38]
            || prefix[38..40] != [0, 0]
        {
            continue;
        }
        for serialized_roots in [0usize, 2] {
            let Some(entry_count) = count
                .checked_sub(serialized_roots)
                .filter(|count| *count > 0)
            else {
                continue;
            };
            search.visit(control + 40, entry_count, prefix[15] == 3)?;
        }
    }
    Ok(if search.ambiguous {
        None
    } else {
        search.complete
    })
}

pub(super) fn compact_single_face_reference_record_at(
    payload: &[u8],
    marker: usize,
) -> Option<super::selections::ComponentPathReference> {
    let count = (|| {
        let count = marker
            .checked_sub(12)
            .and_then(|offset| View::u32_le_at(payload, offset))?;
        let count = usize::try_from(count)
            .ok()
            .filter(|count| (1..=64).contains(count))?;
        if payload.get(marker..marker + 16) != Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
            || !payload
                .get(marker - 8..marker - 4)
                .is_some_and(is_component_vector_selector)
            || payload.get(marker + 16..marker + 18) != Some(&[0, 0])
        {
            return None;
        }
        Some(count)
    })();
    let count = count?;
    if let Some((components, _)) = compact_heterogeneous_component_path(payload, marker + 18, count)
    {
        return Some(super::selections::ComponentPathReference(components, None));
    }
    for serialized_roots in [1usize, 2] {
        let Some(entry_count) = count.checked_sub(serialized_roots) else {
            continue;
        };
        let Some((components, end)) =
            compact_heterogeneous_component_path(payload, marker + 18, entry_count)
        else {
            continue;
        };
        let source = [0usize, 4, 8].into_iter().find_map(|gap| {
            let filler = match gap {
                0 => true,
                4 => payload.get(end..end + 4) == Some(&[0; 4]),
                8 => matches!(
                    payload.get(end..end + 8),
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
            let terminal = end + gap;
            if payload.get(terminal..terminal + 8) == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]) {
                return Some(None);
            }
            let source = View::u32_le_at(payload, terminal + 20)?;
            (payload.get(terminal..terminal + 20)? == [0; 20] && source != 0)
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
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    marker: usize,
) -> Result<Option<Vec<FeatureInputComponentPathEntry>>, cadmpeg_core::CodecError> {
    if let Some(components) = compact_single_face_reference_path_at(ctx, payload, marker)? {
        return Ok(Some(components));
    }
    let count = compact_termination_reference_frame_at(payload, marker)
        .and_then(|count| usize::try_from(count).ok());
    let Some(count) = count else {
        return Ok(None);
    };
    let entry_at = |offset: usize| -> Option<FeatureInputComponentPathEntry> {
        let instance = payload.get(offset..offset + 4)?;
        if instance[0..2] == [0, 0]
            || instance[0..2] == [0xff, 0xff]
            || instance[2..4] != [0, 0]
            || payload.get(offset + 4..offset + 6)? == [0, 0]
        {
            return None;
        }
        Some(FeatureInputComponentPathEntry {
            instance: Some(View::u16_le_at(instance, 0)?),
            type_signature: payload.get(offset + 4..offset + 16)?.try_into().ok()?,
            local_id: Some(View::u32_le_at(payload, offset + 16)?),
        })
    };
    let mut cursor = marker + 18;
    // A leading identifier-less cell repeats the first counted entry's
    // signature immediately after its own.
    if entry_at(cursor).is_some()
        && entry_at(cursor + 16).is_some()
        && payload.get(cursor + 20..cursor + 32) == payload.get(cursor + 4..cursor + 16)
    {
        cursor += 16;
    }
    let mut entries = Vec::new();
    while entries.len() < count {
        let ordinal_gap = payload
            .get(cursor..cursor + 4)
            .and_then(|bytes| {
                let ordinal = View::u16_le_at(bytes, 0)?;
                (ordinal != 0 && ordinal & 0x8000 == 0 && bytes[2..4] == [0, 0]).then_some(ordinal)
            })
            .is_some()
            && entry_at(cursor + 4).is_some();
        if ordinal_gap {
            cursor += 4;
            continue;
        }
        if let Some(entry) = entry_at(cursor) {
            entries.push(entry);
            cursor += 20;
            continue;
        }
        let gap = [4usize, 8].into_iter().find(|gap| {
            let filler_ok = match gap {
                4 => matches!(
                    payload.get(cursor..cursor + 4),
                    Some([0, 0, 0, 0] | [0xa0, 0x86, 0x01, 0x00])
                ),
                8 => matches!(
                    payload.get(cursor..cursor + 8),
                    Some(
                        [0, 0, 0, 0, 0, 0, 0, 0]
                            | [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
                            | [0xa0, 0x86, 0x01, 0x00, 0, 0, 0, 0]
                            | [0x01, 0x00, 0x00, 0x00, 0, 0, 0, 0]
                    )
                ),
                _ => false,
            };
            filler_ok && entry_at(cursor + gap).is_some()
        });
        match gap {
            Some(gap) => cursor += gap,
            None => break,
        }
    }
    Ok((!entries.is_empty()).then_some(entries))
}

fn compact_termination_reference_frame_at(payload: &[u8], marker: usize) -> Option<u32> {
    let count = marker
        .checked_sub(12)
        .and_then(|offset| View::u32_le_at(payload, offset))?;
    if !(1..=64).contains(&count)
        || payload.get(marker..marker + 16) != Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
        || !payload
            .get(marker - 8..marker - 4)
            .is_some_and(is_component_vector_selector)
        || payload.get(marker + 16..marker + 18) != Some(&[0, 0])
    {
        return None;
    }
    Some(count)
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

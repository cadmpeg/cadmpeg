// SPDX-License-Identifier: Apache-2.0
//! Decode sketch derivation source selection groups and resolve their recipe
//! members against the sketch's entering ASM history state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod projection;

use crate::design::decode::operands::entity_selections::parse_selection_guid_prefix;
use crate::design::decode::record::{contain, DesignRecord};
use crate::design::scope_histories::HistoryDraft;
use crate::metastream::exact_indexed_header_at;
use cadmpeg_core::bytes::take_at;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{unique_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;

use self::projection::{results_are_projection, ResultGeometry, SketchAxes};
use super::body_closures::stable_ref;
use super::brep_source::historical_brep_source;
use super::cache::SnapshotCache;
use super::combine_tools::component_of_context;
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, direct_face_recipe_candidates,
};
use super::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::feature_states::{last_state_in, FeatureState, FeatureStates, StateIndex};
use super::own_edge::first_operand;
use super::recipe_index::RecipeTopologyCache;
use super::reference_edge::primary_reference_common_edge;
use super::topology_cache::{TopologyQueryCache, VertexBoundaryIndex};
use super::vertex_recipes::common_recipe_vertex;
use crate::container::ContainerScan;
use crate::design::decode::body_reference_tails::{
    decode_stream_selection_nodes, SelectionNodes, TYPE_GUID as BODY_SELECTION_GUID,
};
use crate::design::decode::meta::{
    metadata_for_bulk_stream, scan_unambiguous_design_primary_frames, unique_typed_frame_where,
};
use crate::design::decode::operands::construction_groups::{
    parse_construction_operand_group_with_offsets, ConstructionOperandGroupParse, RecordFrame,
};
use crate::design::decode::operands::face_operand_frames::{
    parse_face_operand_with_index, FaceOperandFrame, RecipeIndex,
};
use crate::design::decode::operands::face_sources::OperandHeaderIndex;
use crate::design::decode::operands::limit_places::{self, LimitPlaces};
use crate::design::decode::operands::recipe_operands::{
    parse_recipe_operand, parse_vertex_recipe, RecipeOperandTerminator,
};
use crate::design::decode::operands::recipe_structure::{
    edge_recipe_structure_within, RECIPE_SIDE_SEARCH_WORK,
};
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::design::edge_resolve::shared_edge::common_edges;
use crate::design::sketch_project::{placement_frame, planar_curve};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::{empty_prologue_end, take_reference};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory, FamilySlots};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::dimensions::{reference_lanes, DesignRecipeReference};
use cadmpeg_f3d_native::records::feature::combine::DesignCombineBodyNode;
use cadmpeg_f3d_native::records::feature::derived_base::OrderRecords;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::feature::work_geometry::{
    DesignVertexRecipe, DesignVertexRecipeDraft,
};
use cadmpeg_f3d_native::records::recipes::{
    ConstructionRecipe, ConstructionRecipeKind, DesignComponentNamingSpace,
};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchDerivation, SketchDerivationAssumedSource,
    SketchDerivationDatumSource, SketchDerivationEntityKind, SketchDerivationPlaces,
    SketchDerivationResolvedSource, SketchDerivationSketchEntityKind, SketchDerivationSketchSource,
    SketchPoint,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

mod solved_results;

use solved_results::{EdgeTraces, ResultPick, SolvedResults};

const RECIPE_SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";

const DIRECT_SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

/// Auxiliary occurrence-path locator record type attached to `2CA5A1CD` groups.
const LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

const CARRIER_POINT_GUID: &str = "994C518A-A831-400A-B7C7-16DAC55F4F1C";

const CARRIER_LINE_GUID: &str = "50AEE8B4-9456-4DD7-847D-6F6C909BBB9D";

const CARRIER_ARC_GUID: &str = "B0B3FA59-C374-444F-B424-24AA5DE41645";

const CARRIER_SPLINE_GUID: &str = "2319971D-8E07-441A-8F16-11C8F6F862D4";

const TRACKING_WRAPPER_GUID: &str = "CB4F4CC2-9D6F-48BA-9B1F-20C1992C9C9C";

const POINT_IDENTITY_GUID: &str = "D95DBAC0-238B-4429-A0AD-4AE5BEE79ADF";

const CURVE_IDENTITY_GUID: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";

const DERIVATION_PROJECT_ROLE: u64 = 0x0000_0081_0000_0000;

pub(crate) struct SourceResolutionInputs<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) order: OrderRecords<'a>,
    pub(crate) headers: &'a OperandHeaderIndex<'a>,
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HistoryDraft,
    pub(crate) sketch_points: &'a [SketchPoint],
    pub(crate) sketch_curves: &'a [SketchCurveIdentity],
    pub(crate) sketch_placements: &'a [DesignSketchPlacement],
    pub(crate) foot_origins: &'a BTreeSet<String>,
    pub(crate) linear_tolerance: f64,
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
}

/// Resolve every sketch derivation whose source selection group is a complete
/// `2CA5A1CD` record carrying one supported member:
/// - a `5662F619` recipe member that uniquely names a live face, edge, or
///   vertex in the sketch's entering ASM history state, first in the history of
///   the body whose browser node the member names. A match elsewhere is stored
///   as assumed, and so is a match of a member with the flag byte whose
///   projection is not exactly the stored results;
/// - a `9716F783` whole-body selection member whose single browser node names
///   a strictly preceding feature that inserted one live body in the sketch's
///   entering ASM history state;
/// - a `5A1BF548` direct persistent selection member whose `EntityTracking`
///   carrier, or else whose nested identity record, uniquely names a point or
///   curve of a strictly preceding sketch.
///
/// A recipe member that names no single entity in any history gives an assumed
/// source where the solved results select one entity that it admits.
///
/// Derivations whose owning sketch is unordered, has no preceding
/// history-bearing feature (for B-rep sources), or uses an unsupported selection
/// record type stay untouched.
enum DerivationJobKind<'r> {
    Body {
        creator_bound: Option<&'r str>,
        creator_state: i64,
    },
    Recipe {
        bytes: &'r [u8],
        offsets: Arc<IndexedRecordOffsets>,
        stream: &'r str,
        scope: &'r DesignParameterScope,
        group_record_index: u32,
        member_header: &'r DesignRecordHeader,
        member_end: u64,
        first_kind: ConstructionRecipeKind,
    },
}

struct PreparedDerivationJob<'r> {
    derivation_index: usize,
    member_index: u32,
    primary: Option<(usize, usize)>,
    entering: Option<usize>,
    body_state: Option<(usize, usize)>,
    flag: bool,
    stored: Option<(SketchAxes, Vec<ResultGeometry<'r>>)>,
    siblings: Vec<(usize, usize)>,
    states_known: bool,
    compact_occurrence_records: Option<Vec<u32>>,
    kind: DerivationJobKind<'r>,
    /// The solved results in the frame of the component that is compared.
    results: Option<SolvedResults>,
    component: Option<SourceComponent>,
}

impl PreparedDerivationJob<'_> {
    fn results_in(&self, history_index: usize) -> Option<&SolvedResults> {
        self.results.as_ref().filter(|_| {
            self.component.as_ref().is_none_or(|component| {
                component.in_place || component.history_index == history_index
            })
        })
    }

    /// Leave out what the solved results select in other histories, where they
    /// select or can select an entity in the history of the component.
    fn keep_component(&self, read: &mut [(usize, Option<Finding<SourceHit>>)]) {
        let Some(component) = &self.component else {
            return;
        };
        let selected = |finding: &Option<Finding<SourceHit>>| {
            matches!(
                finding,
                Some(Finding::Assumed(_) | Finding::Open | Finding::Exhausted)
            )
        };
        let in_component = |history: usize| history == component.history_index;
        if read
            .iter()
            .any(|(history, finding)| in_component(*history) && selected(finding))
        {
            for (history, finding) in read {
                if !in_component(*history) && selected(finding) {
                    *finding = None;
                }
            }
        }
    }

    fn places_of(&self, hit: SourceHit) -> Option<SketchDerivationPlaces> {
        self.component
            .as_ref()
            .filter(|component| component.history_index == hit.history_index)
            .map(|component| component.places.clone())
    }
}

/// The component that the second locator of a source selection names.
struct SourceComponent {
    history_index: usize,
    places: SketchDerivationPlaces,
    /// The placement of the component of the Sketch in this component.
    from_sketch: Transform,
    /// Whether each locator names one occurrence without a transform.
    in_place: bool,
}

/// The history of each component, by stream and context.
type ComponentHistories<'s> = FastMap<(&'s str, String), Option<usize>>;

impl SourceComponent {
    fn of<'s>(
        (places, assumed): (LimitPlaces, bool),
        stream: &'s str,
        (inputs, held): (&SourceResolutionInputs<'_>, &mut ComponentHistories<'s>),
        states: &[(usize, usize)],
    ) -> Option<Self> {
        let context = places.target.context.as_str();
        let history_index = (*held.entry((stream, context.to_owned())).or_insert_with(|| {
            component_of_context(Some(stream), context, inputs.naming_spaces)?
                .history(document_prefix(stream), inputs.histories)
        }))?;
        if !states.iter().any(|(held, _)| *held == history_index) {
            return None;
        }
        let from_sketch = places.own.place.placement_in(&places.target.place)?;
        let nested = [&places.own, &places.target]
            .iter()
            .any(|held| held.place.keys.len() > 1);
        Some(Self {
            history_index,
            places: SketchDerivationPlaces {
                own: places.own.place,
                source: places.target.place,
                assumed: assumed || nested,
            },
            from_sketch,
            in_place: false,
        })
    }
}

fn eval_derivation_job<'a>(
    local_ctx: &DecodeContext<'_>,
    (history_index, history): (usize, &AsmHistory),
    state_id: i64,
    topology: &'a AsmHistoricalTopology,
    job: &PreparedDerivationJob<'_>,
    (recipes, recipe_index): (&[ConstructionRecipe], &RecipeIndex<'_>),
    caches: &mut SketchDerivationCaches<'a>,
) -> EvalOutcome {
    let hit = |entity: SourceEntity| SourceHit {
        history_index,
        entity_kind: entity.kind,
        state_id,
        slot: entity.slot,
        every_name: entity.every_name,
        of_first_operand: entity.of_first_operand,
    };
    match &job.kind {
        DerivationJobKind::Body {
            creator_bound,
            creator_state,
        } => Ok(
            resolve_body_slot_in_state(*creator_bound, *creator_state, history, topology).map(
                |slot| {
                    let body = SourceEntity::new(SketchDerivationEntityKind::Body, slot);
                    Finding::Stated(hit(body))
                },
            ),
        ),
        DerivationJobKind::Recipe {
            bytes,
            offsets,
            stream,
            scope,
            group_record_index,
            member_header,
            member_end,
            first_kind,
        } => {
            let recipe_member = RecipeMember {
                bytes,
                offsets,
                stream,
                scope,
                group_record_index: *group_record_index,
                member_header,
                member_end: *member_end,
                first_kind: *first_kind,
                recipes,
                recipe_index,
            };
            resolve_recipe_member(
                local_ctx,
                recipe_member,
                job.results_in(history_index),
                topology,
                caches,
            )
            .map(|found| found.map(|found| found.map(hit)))
        }
    }
}

pub(super) struct SketchDerivationPrimaryJob {
    pub(super) job_idx: usize,
}

pub(super) struct SketchDerivationPrimaryOutcome {
    job_idx: usize,
    outcome: EvalOutcome,
    projected: bool,
}

pub(super) struct SketchDerivationPlan<'r> {
    jobs: Vec<PreparedDerivationJob<'r>>,
    recipes: &'r [ConstructionRecipe],
    recipe_index: RecipeIndex<'r>,
    histories: &'r [AsmHistory],
}

pub(super) struct PreparedSketchDerivations<'r> {
    pub(super) plan: SketchDerivationPlan<'r>,
    pub(super) requests: Vec<(usize, usize, SketchDerivationPrimaryJob)>,
}

pub(super) fn prepare_sketch_derivation_sources<'r>(
    scan: &'r ContainerScan<'r>,
    derivations: &mut [SketchDerivation],
    inputs: &'r SourceResolutionInputs<'r>,
) -> Result<Option<PreparedSketchDerivations<'r>>, CodecError> {
    if derivations.is_empty() {
        return Ok(None);
    }
    let headers_by_key = inputs.headers;
    let scopes_by_key: FastMap<(&str, u32), &DesignParameterScope> = inputs
        .scopes
        .iter()
        .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
        .collect();
    let source_ordinals = crate::design::features::ordinals(inputs.scopes, inputs.order).positions;
    let features = FeatureStates::new(
        inputs.scopes,
        &source_ordinals,
        inputs.histories,
        inputs.scope_histories,
    );
    let result_records = ResultRecords::new(inputs);
    let mut recipes_by_stream: FastMap<&str, Vec<&ConstructionRecipe>> = FastMap::default();
    for recipe in inputs.recipes {
        if let Some(stream) = native_stream(&recipe.id) {
            recipes_by_stream.entry(stream).or_default().push(recipe);
        }
    }
    for list in recipes_by_stream.values_mut() {
        list.sort_by_key(|recipe| recipe.byte_offset);
    }

    let mut points_by_owner_pid: FastMap<(&str, u32, u64), Option<&SketchPoint>> =
        FastMap::default();
    for point in inputs.sketch_points {
        let (Some(stream), Some(owner), Some(pid)) = (
            native_stream(&point.id),
            point.owner_reference,
            point.persistent_id(),
        ) else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut points_by_owner_pid, (stream, owner, pid), point);
    }
    let mut curves_by_owner_id: FastMap<(&str, u32, u64, u64), Option<&SketchCurveIdentity>> =
        FastMap::default();
    let mut curves_by_owner_record: FastMap<(&str, u32, u32), Option<&SketchCurveIdentity>> =
        FastMap::default();
    for curve in inputs.sketch_curves {
        let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(
            &mut curves_by_owner_id,
            (stream, owner, curve.primary_id.get(), curve.secondary_id),
            curve,
        );
        cadmpeg_core::decode::insert_unique(
            &mut curves_by_owner_record,
            (stream, owner, curve.record_index),
            curve,
        );
    }

    let mut offsets_cache: FastMap<&str, Option<Arc<IndexedRecordOffsets>>> = FastMap::default();
    let mut primary_by_key_cache: FastMap<&str, FastMap<u32, String>> = FastMap::default();
    let mut meta_types_cache: FastMap<&str, Option<Vec<(String, u32)>>> = FastMap::default();
    let mut component_histories = ComponentHistories::default();
    let mut place_readers: FastMap<&str, Option<limit_places::Reader<'_>>> = FastMap::default();
    let mut body_nodes_cache: FastMap<&str, HashMap<u64, SelectionNodes>> = FastMap::default();
    let mut jobs: Vec<PreparedDerivationJob<'r>> = Vec::new();

    for (derivation_index, derivation) in derivations.iter_mut().enumerate() {
        derivation.resolved_source = None;
        derivation.resolved_sketch_source = None;
        derivation.datum_source = None;
        derivation.sibling_candidates.clear();
        derivation.sibling_occurrence_records.clear();
        derivation.assumed_source = None;
        derivation.source_places = None;
        let Some(derivation_stream) = native_stream(&derivation.id) else {
            continue;
        };
        let Some(&scope) = scopes_by_key.get(&(derivation_stream, derivation.sketch_reference))
        else {
            continue;
        };
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        if scope.kind() != DesignFeatureKind::Sketch {
            continue;
        }
        let Some(&sketch_ordinal) = source_ordinals.get(&(stream, derivation.sketch_reference))
        else {
            continue;
        };
        let Some(&source_header) = headers_by_key.get(&(stream, derivation.source_reference))
        else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        let frame = RecordFrame::from(source_header);
        let ConstructionOperandGroupParse::Complete(group) =
            parse_construction_operand_group_with_offsets(bytes, scope, 0, &frame, &offsets)
        else {
            continue;
        };
        if group.scope_record_index != derivation.sketch_reference
            || !(group.role().raw() == DERIVATION_PROJECT_ROLE
                || group.role() == DesignOperandRole::FACES)
        {
            continue;
        }
        let [member] = group.members() else {
            continue;
        };
        let member_index = member.value;
        let Some(&member_header) = headers_by_key.get(&(stream, member_index)) else {
            continue;
        };
        if !primary_by_key_cache.contains_key(stream) {
            let mut by_id = FastMap::default();
            if let Ok(Some(meta)) = metadata_for_bulk_stream(scan, &entry.name) {
                if let Ok(frames) = scan_unambiguous_design_primary_frames(scan, &entry.name, &meta)
                {
                    for frame in frames {
                        if let Ok(idx) = u32::try_from(frame.entity_id) {
                            by_id.insert(idx, frame.design_type.type_guid.as_str().to_owned());
                        }
                    }
                }
            }
            primary_by_key_cache.insert(stream, by_id);
        }
        let Some(member_guid) = primary_by_key_cache
            .get(stream)
            .and_then(|by_id| by_id.get(&member_index))
        else {
            continue;
        };

        if member_guid.eq_ignore_ascii_case(DIRECT_SELECTION_GUID) {
            let offsets = offsets_cache
                .entry(stream)
                .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(bytes))));
            let Some(offsets) = offsets.as_deref() else {
                continue;
            };
            let meta_types = meta_types_cache.entry(stream).or_insert_with(|| {
                let meta = metadata_for_bulk_stream(scan, &entry.name).ok()??;
                Some(
                    meta.types
                        .iter()
                        .map(|t| (t.type_guid.as_str().to_owned(), t.version))
                        .collect(),
                )
            });
            let Some(meta_types) = meta_types.as_deref() else {
                continue;
            };
            if let Some((entity_kind, record_id, owner_sketch_reference)) =
                resolve_direct_selection_member(
                    &DirectSelectionContext {
                        bytes,
                        offsets,
                        meta_types,
                        stream,
                        source_ordinals: &source_ordinals,
                        points_by_owner_pid: &points_by_owner_pid,
                        curves_by_owner_id: &curves_by_owner_id,
                        curves_by_owner_record: &curves_by_owner_record,
                    },
                    member_header,
                    derivation.sketch_reference,
                    sketch_ordinal,
                )
            {
                derivation.resolved_sketch_source = Some(SketchDerivationSketchSource {
                    member_record_index: member_index,
                    entity_kind,
                    record_id,
                    owner_sketch_reference,
                });
            } else if group.frame.auxiliary_records.is_empty() {
                derivation.datum_source =
                    named_design_record(bytes, offsets, meta_types, member_header).map(
                        |entity_record_index| SketchDerivationDatumSource {
                            member_record_index: member_index,
                            entity_record_index,
                        },
                    );
            }
            continue;
        }

        if inputs.histories.is_empty() {
            continue;
        }
        let preceding = features.before(scope);
        let Some(nearest) = preceding.last() else {
            continue;
        };
        let primary = nearest.left.known();
        let selection = body_nodes_cache
            .entry(stream)
            .or_insert_with(|| {
                metadata_for_bulk_stream(scan, &entry.name)
                    .ok()
                    .flatten()
                    .and_then(|meta| decode_stream_selection_nodes(&meta, bytes).ok())
                    .unwrap_or_default()
            })
            .get(&u64::from(member_index));
        let flag = selection.is_some_and(|selection| selection.flag);
        let node = selection.and_then(|selection| {
            <[DesignCombineBodyNode; 1]>::try_from(selection.nodes.as_slice()).ok()
        });
        let body_state = node
            .filter(|_| member_guid.eq_ignore_ascii_case(RECIPE_SELECTION_GUID))
            .and_then(|[node]| {
                scopes_by_key
                    .get(&(stream, node.creating_scope_record_index))
                    .copied()
            })
            .and_then(|creator| features.known(creator))
            .and_then(|(history_index, _)| last_state_in(preceding, history_index));
        let entering_known = primary.is_some();
        let (primary, entering) = named_history_first(primary, body_state);
        let (mut siblings, siblings_known) = if inputs.histories.len() > 1 {
            preceding_sibling_states(preceding, primary.map(|(history_index, _)| history_index))
        } else {
            (Vec::new(), true)
        };
        let states_known = entering_known && siblings_known;
        if let Some(entering) = entering {
            siblings.retain(|(history_index, _)| *history_index != entering.0);
            siblings.insert(0, entering);
        }
        let mut component = if group.frame.auxiliary_records.is_empty() {
            None
        } else {
            if !place_readers.contains_key(stream) {
                place_readers.insert(stream, limit_places::Reader::open(scan, stream)?);
            }
            let places = place_readers
                .get(stream)
                .and_then(Option::as_ref)
                .and_then(|reader| {
                    let places = reader.places(&group)?;
                    match reader.names(&group, &places.target) {
                        Some(false) => None,
                        named => Some((places, named.is_none())),
                    }
                });
            let states = primary.iter().chain(&siblings).copied().collect::<Vec<_>>();
            places.and_then(|places| {
                let held = (inputs, &mut component_histories);
                SourceComponent::of(places, stream, held, &states)
            })
        };

        if member_guid.eq_ignore_ascii_case(BODY_SELECTION_GUID) {
            let Some([node]) = node else {
                continue;
            };
            let Some(&creator) = scopes_by_key.get(&(stream, node.creating_scope_record_index))
            else {
                continue;
            };
            let Some(&creator_ordinal) =
                source_ordinals.get(&(stream, node.creating_scope_record_index))
            else {
                continue;
            };
            if creator_ordinal >= sketch_ordinal {
                continue;
            }
            let Some(creator_state) = creator.history_state_id() else {
                continue;
            };
            let creator_bound = inputs.scope_histories.of(&creator.id);
            let compact_occurrence_records = if siblings.len() >= 2 {
                aux_occurrence_records(
                    scan,
                    (&entry.name, bytes, stream),
                    &group,
                    &mut offsets_cache,
                    &mut meta_types_cache,
                )
            } else {
                None
            };
            let compact_occurrence_records =
                compact_occurrence_records.map(|locators| locators.occurrences);
            jobs.push(PreparedDerivationJob {
                derivation_index,
                member_index,
                primary,
                entering: entering.map(|(history_index, _)| history_index),
                body_state,
                flag,
                stored: None,
                siblings,
                states_known,
                compact_occurrence_records,
                kind: DerivationJobKind::Body {
                    creator_bound,
                    creator_state,
                },
                results: None,
                component,
            });
            continue;
        }

        if !member_guid.eq_ignore_ascii_case(RECIPE_SELECTION_GUID) {
            continue;
        }
        let Some(stream_recipes) = recipes_by_stream.get(stream) else {
            continue;
        };
        let offsets = offsets_cache
            .entry(stream)
            .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(bytes))));
        let Some(offsets) = offsets.as_ref().map(Arc::clone) else {
            continue;
        };
        let Some((recipe_rec_offset, member_limit)) =
            recipe_record_bounds(&offsets, member_header, bytes.len())
        else {
            continue;
        };
        let lo = stream_recipes.partition_point(|recipe| recipe.byte_offset <= recipe_rec_offset);
        let Some(first_recipe) = stream_recipes
            .get(lo)
            .filter(|recipe| recipe.byte_offset < member_limit)
        else {
            continue;
        };
        let from_sketch = component
            .as_ref()
            .map_or(Transform::identity(), |component| component.from_sketch);
        let results = result_records.of(stream, derivation, from_sketch)?;
        let locators = if siblings.len() >= 2 || results.is_some() {
            aux_occurrence_records(
                scan,
                (&entry.name, bytes, stream),
                &group,
                &mut offsets_cache,
                &mut meta_types_cache,
            )
        } else {
            None
        };
        let results = if let Some(component) = &mut component {
            component.in_place = component.from_sketch == Transform::identity()
                && locators.as_ref().is_some_and(|locators| locators.complete);
            results
        } else {
            placed_results(results, locators.as_ref())
        };
        let compact_occurrence_records = locators.map(|locators| locators.occurrences);
        jobs.push(PreparedDerivationJob {
            derivation_index,
            member_index,
            primary,
            entering: entering.map(|(history_index, _)| history_index),
            body_state,
            flag,
            stored: flag
                .then(|| result_records.stored_projection(stream, derivation))
                .flatten(),
            siblings,
            states_known,
            compact_occurrence_records,
            kind: DerivationJobKind::Recipe {
                bytes,
                offsets,
                stream,
                scope,
                group_record_index: group.record_index,
                member_header,
                member_end: member_limit,
                first_kind: first_recipe.kind,
            },
            results,
            component,
        });
    }

    if jobs.is_empty() {
        return Ok(None);
    }

    let primary_requests: Vec<(usize, usize, SketchDerivationPrimaryJob)> = jobs
        .iter()
        .enumerate()
        .filter_map(|(job_idx, job)| {
            let (history_index, state_index) = job.primary?;
            Some((
                history_index,
                state_index,
                SketchDerivationPrimaryJob { job_idx },
            ))
        })
        .collect();
    Ok(Some(PreparedSketchDerivations {
        plan: SketchDerivationPlan {
            jobs,
            recipes: inputs.recipes,
            recipe_index: RecipeIndex::new(inputs.recipes),
            histories: inputs.histories,
        },
        requests: primary_requests,
    }))
}

pub(super) fn visit_sketch_derivation_primary_group(
    (local_ctx, all): (&DecodeContext<'_>, &[AsmHistory]),
    (history_index, state_index): (usize, usize),
    topology: &AsmHistoricalTopology,
    plan: &SketchDerivationPlan<'_>,
    group: &[&SketchDerivationPrimaryJob],
    out: &mut Vec<SketchDerivationPrimaryOutcome>,
) {
    let history = &all[history_index];
    let state_id = history.states()[state_index].state_id;
    let mut caches = SketchDerivationCaches::default();
    for job in group {
        let job_idx = job.job_idx;
        let outcome = eval_derivation_job(
            local_ctx,
            (history_index, history),
            state_id,
            topology,
            &plan.jobs[job_idx],
            (plan.recipes, &plan.recipe_index),
            &mut caches,
        );
        let projected = match (&outcome, &plan.jobs[job_idx].stored) {
            (Ok(Some(Finding::Stated(hit))), Some((axes, results))) => {
                hit.entity_kind == SketchDerivationEntityKind::Edge
                    && results_are_projection(topology, hit.slot, axes, results)
            }
            _ => false,
        };
        out.push(SketchDerivationPrimaryOutcome {
            job_idx,
            outcome,
            projected,
        });
    }
}

pub(super) fn finish_sketch_derivation_sources(
    ctx: &DecodeContext<'_>,
    plan: SketchDerivationPlan<'_>,
    primary_outcomes_in: impl IntoIterator<Item = SketchDerivationPrimaryOutcome>,
    derivations: &mut [SketchDerivation],
) -> Result<Vec<LossNote>, CodecError> {
    let SketchDerivationPlan {
        jobs,
        recipes,
        recipe_index,
        histories,
    } = plan;
    let mut primary_outcomes: Vec<Option<EvalOutcome>> = (0..jobs.len()).map(|_| None).collect();
    let mut projected_jobs = vec![false; jobs.len()];
    for item in primary_outcomes_in {
        primary_outcomes[item.job_idx] = Some(item.outcome);
        projected_jobs[item.job_idx] = item.projected;
    }
    let first_primary_error = primary_outcomes
        .iter()
        .position(|outcome| matches!(outcome, Some(Err(error)) if error.is_fatal()));

    let mut sibling_outcomes: FastMap<usize, Vec<(usize, EvalOutcome)>> = FastMap::default();
    if histories.len() > 1 {
        let sibling_requests: Vec<(usize, usize, (usize, usize))> = jobs
            .iter()
            .enumerate()
            .filter(|(job_idx, job)| {
                first_primary_error.is_none_or(|err_idx| *job_idx < err_idx)
                    && reads_siblings(primary_outcomes[*job_idx].as_ref())
                    && !job.siblings.is_empty()
            })
            .flat_map(|(job_idx, job)| {
                job.siblings
                    .iter()
                    .enumerate()
                    .map(move |(sib_rank, &(h, s))| (h, s, (job_idx, sib_rank)))
            })
            .collect();
        if !sibling_requests.is_empty() {
            let sibling_batches = super::binding_histories::visit_histories_with_topology_ctx(
                ctx,
                histories,
                sibling_requests,
                true,
                |local_ctx,
                 all,
                 history_index,
                 state_index,
                 topology,
                 group,
                 out: &mut Vec<(usize, usize, EvalOutcome)>| {
                    let history = &all[history_index];
                    let state_id = history.states()[state_index].state_id;
                    let mut caches = SketchDerivationCaches::default();
                    for &&(job_idx, sib_rank) in group {
                        let outcome = eval_derivation_job(
                            local_ctx,
                            (history_index, history),
                            state_id,
                            topology,
                            &jobs[job_idx],
                            (recipes, &recipe_index),
                            &mut caches,
                        );
                        out.push((job_idx, sib_rank, outcome));
                    }
                },
            );
            for (job_idx, sib_rank, outcome) in sibling_batches.into_iter().flatten() {
                sibling_outcomes
                    .entry(job_idx)
                    .or_default()
                    .push((sib_rank, outcome));
            }
        }
    }

    let history_assumed =
        |job: &PreparedDerivationJob<'_>, history_index: usize, state_id: i64, projected: bool| {
            let named = job.body_state.is_some_and(|(body_history, body_state)| {
                body_history == history_index
                    && histories[body_history].states()[body_state].state_id == state_id
            });
            matches!(job.kind, DerivationJobKind::Recipe { .. })
                && histories.len() > 1
                && (!named || (job.flag && !projected))
        };

    let mut losses = Vec::new();
    for (job_idx, (job, primary_outcome)) in jobs.iter().zip(primary_outcomes).enumerate() {
        let mut outcomes = Vec::new();
        if let (Some((history, _)), Some(outcome)) = (job.primary, primary_outcome) {
            outcomes.push((history, outcome));
        }
        if let Some(mut candidates) = sibling_outcomes.remove(&job_idx) {
            candidates.sort_unstable_by_key(|(sib_rank, _)| *sib_rank);
            for (sib_rank, outcome) in candidates {
                outcomes.push((job.siblings[sib_rank].0, outcome));
            }
        }
        // Each state reads the same recipe record, so one note tells of a
        // recipe that its reader refuses.
        let mut refused = None;
        let mut read = Vec::with_capacity(outcomes.len());
        for (history, outcome) in outcomes {
            let finding = contain(outcome, |error| {
                refused.get_or_insert_with(|| error.to_string());
                Ok(())
            })?;
            read.push((history, finding.flatten()));
        }
        if let Some(error) = refused {
            let stream = native_stream(&derivations[job.derivation_index].id).unwrap_or_default();
            losses.push(
                DesignRecord::entity(stream, job.member_index).given_up(
                    Cause::Unreadable,
                    format!(
                        "Sketch derivation source record {} in {stream} remains in the source archive because its decoding failed: {error}",
                        job.member_index
                    ),
                )?,
            );
        }
        job.keep_component(&mut read);
        let read = read.into_iter().map(|(_, finding)| finding).collect();
        let states = if job.states_known {
            job.siblings.len().checked_add(1)
        } else {
            None
        };
        let findings = state_findings(read, states);
        let source = |hit: SourceHit, projected: bool| SketchDerivationResolvedSource {
            member_record_index: job.member_index,
            state_id: hit.state_id,
            brep_source: historical_brep_source(&histories[hit.history_index].id)
                .map(str::to_owned),
            entity_kind: hit.entity_kind,
            slot: hit.slot,
            history_assumed: history_assumed(job, hit.history_index, hit.state_id, projected),
            every_name: hit.every_name,
        };
        let derivation = &mut derivations[job.derivation_index];
        derivation.recipe_search_exhausted |= findings.contains(&Finding::Exhausted);
        match choose_source(findings, job.entering) {
            SourceChoice::Stated(hit) => {
                derivation.source_places = job.places_of(hit);
                derivation.resolved_source = Some(source(hit, projected_jobs[job_idx]));
            }
            SourceChoice::Candidates(hits) => {
                if let Some(occurrence_records) = job.compact_occurrence_records.clone() {
                    derivation.sibling_candidates =
                        hits.into_iter().map(|hit| source(hit, false)).collect();
                    derivation.sibling_occurrence_records = occurrence_records;
                }
            }
            SourceChoice::Assumed(hit) => {
                derivation.source_places = job.places_of(hit);
                derivation.assumed_source = Some(SketchDerivationAssumedSource {
                    source: source(hit, false),
                    occurrence_records: job
                        .compact_occurrence_records
                        .clone()
                        .filter(|_| job.component.as_ref().is_none_or(|held| held.in_place))
                        .unwrap_or_default(),
                    of_first_operand: hit.of_first_operand,
                });
            }
            SourceChoice::Native => {}
        }
    }
    Ok(losses)
}

#[cfg(test)]
pub(crate) fn resolve_sketch_derivation_sources(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    derivations: &mut [SketchDerivation],
    inputs: &SourceResolutionInputs<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    let Some(PreparedSketchDerivations { plan, requests }) =
        prepare_sketch_derivation_sources(scan, derivations, inputs)?
    else {
        return Ok(Vec::new());
    };
    let primary_batches = super::binding_histories::visit_histories_with_topology_ctx(
        ctx,
        inputs.histories,
        requests,
        true,
        |local_ctx, all, history_index, state_index, topology, group, out| {
            let refs: Vec<&SketchDerivationPrimaryJob> = group.to_vec();
            visit_sketch_derivation_primary_group(
                (local_ctx, all),
                (history_index, state_index),
                topology,
                &plan,
                &refs,
                out,
            );
        },
    );
    finish_sketch_derivation_sources(
        ctx,
        plan,
        primary_batches.into_iter().flatten(),
        derivations,
    )
}

type EvalOutcome = Result<Option<Finding<SourceHit>>, CodecError>;

fn reads_siblings(outcome: Option<&EvalOutcome>) -> bool {
    !matches!(outcome, Some(Ok(Some(Finding::Stated(_))) | Err(_)))
}

fn state_findings(
    read: Vec<Option<Finding<SourceHit>>>,
    states: Option<usize>,
) -> Vec<Finding<SourceHit>> {
    let unread = states != Some(read.len());
    read.into_iter()
        .flatten()
        .chain(unread.then_some(Finding::Open))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finding<T> {
    Stated(T),
    Assumed(T),
    Open,
    /// Open because the recipe search reached its work limit.
    Exhausted,
}

impl<T> Finding<T> {
    fn map<U>(self, change: impl FnOnce(T) -> U) -> Finding<U> {
        match self {
            Self::Stated(item) => Finding::Stated(change(item)),
            Self::Assumed(item) => Finding::Assumed(change(item)),
            Self::Open => Finding::Open,
            Self::Exhausted => Finding::Exhausted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceHit {
    history_index: usize,
    entity_kind: SketchDerivationEntityKind,
    state_id: i64,
    slot: i64,
    every_name: bool,
    /// Whether another operand of the recipe names a face that the solved
    /// results do not rule out.
    of_first_operand: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceEntity {
    pub(super) kind: SketchDerivationEntityKind,
    pub(super) slot: i64,
    pub(super) every_name: bool,
    of_first_operand: bool,
}

impl SourceEntity {
    const fn new(kind: SketchDerivationEntityKind, slot: i64) -> Self {
        Self {
            kind,
            slot,
            every_name: false,
            of_first_operand: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SourceChoice {
    Stated(SourceHit),
    Candidates(Vec<SourceHit>),
    Assumed(SourceHit),
    Native,
}

fn choose_source(findings: Vec<Finding<SourceHit>>, entering: Option<usize>) -> SourceChoice {
    let open = findings.contains(&Finding::Open) || findings.contains(&Finding::Exhausted);
    let mut stated = Vec::new();
    let mut assumed = Vec::new();
    for finding in findings {
        match finding {
            Finding::Stated(hit) => stated.push(hit),
            Finding::Assumed(hit) => assumed.push(hit),
            Finding::Open | Finding::Exhausted => {}
        }
    }
    if let Some(only) = one_match(&stated, entering) {
        return SourceChoice::Stated(only);
    }
    match (stated.as_slice(), assumed.as_slice()) {
        ([], [only]) if !open => SourceChoice::Assumed(*only),
        ([], _) => SourceChoice::Native,
        _ => SourceChoice::Candidates(stated),
    }
}

type PointRecord = (Option<u32>, cadmpeg_ir::math::Point2);

struct ResultRecords<'a> {
    placements: HashMap<(&'a str, u32), Option<&'a DesignSketchPlacement>>,
    foot_origin: &'a BTreeSet<String>,
    linear_tolerance: f64,
    points: HashMap<(&'a str, u32), Option<PointRecord>>,
    curves: HashMap<(&'a str, u32), Option<&'a SketchCurveIdentity>>,
}

impl<'a> ResultRecords<'a> {
    fn new(inputs: &SourceResolutionInputs<'a>) -> Self {
        Self {
            placements: unique_index(inputs.sketch_placements.iter().filter_map(|placement| {
                Some((
                    (native_stream(&placement.id)?, placement.scope_record_index?),
                    placement,
                ))
            })),
            foot_origin: inputs.foot_origins,
            linear_tolerance: inputs.linear_tolerance,
            points: unique_index(inputs.sketch_points.iter().filter_map(|point| {
                Some((
                    (native_stream(&point.id)?, point.record_index),
                    (point.owner_reference, point.coordinates()),
                ))
            })),
            curves: unique_index(inputs.sketch_curves.iter().filter_map(|curve| {
                Some(((native_stream(&curve.id)?, curve.record_index), curve))
            })),
        }
    }

    fn stored_projection(
        &self,
        stream: &str,
        derivation: &SketchDerivation,
    ) -> Option<(SketchAxes, Vec<ResultGeometry<'a>>)> {
        let placement = self
            .placements
            .get(&(stream, derivation.sketch_reference))
            .copied()
            .flatten()?;
        let results = derivation
            .results
            .iter()
            .flatten()
            .map(|record| {
                if let Some(point) = self.points.get(&(stream, *record)) {
                    let (_, at) = (*point)?;
                    return Some(ResultGeometry::Point(Point3::new(at.u, at.v, 0.0)));
                }
                let curve = self.curves.get(&(stream, *record))?;
                (*curve)?.geometry.as_ref().map(ResultGeometry::Curve)
            })
            .collect::<Option<Vec<_>>>()?;
        let foot_origin = self.foot_origin.contains(&placement.id);
        Some((SketchAxes::of(placement, foot_origin), results))
    }

    fn of(
        &self,
        stream: &str,
        derivation: &SketchDerivation,
        from_sketch: Transform,
    ) -> Result<Option<SolvedResults>, CodecError> {
        if !derivation.projects_onto_sketch_plane() {
            return Ok(None);
        }
        let Some(placement) = self
            .placements
            .get(&(stream, derivation.sketch_reference))
            .copied()
            .flatten()
        else {
            return Ok(None);
        };
        let Some(frame) = placement_frame(placement, self.foot_origin.contains(&placement.id))
            .and_then(|frame| frame.moved(from_sketch))
        else {
            return Ok(None);
        };
        let Ok(sketch) = u32::try_from(placement.entity_id.suffix()) else {
            return Ok(None);
        };
        let mut curves = Vec::new();
        for record_index in derivation.results.iter().flatten() {
            if let Some(point) = self.points.get(&(stream, *record_index)) {
                if point.and_then(|(owner, _)| owner) != Some(sketch) {
                    return Ok(None);
                }
                continue;
            }
            let Some(curve) = self
                .curves
                .get(&(stream, *record_index))
                .copied()
                .flatten()
                .filter(|curve| {
                    curve.owner_reference == Some(sketch)
                        && matches!(
                            curve.geometry,
                            Some(
                                SketchCurveGeometry::Line { .. } | SketchCurveGeometry::Arc { .. }
                            )
                        )
                })
            else {
                return Ok(None);
            };
            let Some(geometry) = planar_curve(curve, self.linear_tolerance)? else {
                return Ok(None);
            };
            curves.push(geometry);
        }
        Ok(SolvedResults::new(&frame, &curves))
    }
}

fn resolve_body_slot_in_state(
    creator_bound: Option<&str>,
    creator_state: i64,
    history: &AsmHistory,
    topology: &AsmHistoricalTopology,
) -> Option<i64> {
    if creator_bound.is_some_and(|bound| bound != history.id.as_str()) {
        return None;
    }
    let inserted = super::body_producers::inserted_bodies(history, creator_state, None)?;
    let &[slot] = inserted.as_slice() else {
        return None;
    };
    topology.bodies.contains(&slot).then_some(slot)
}

fn unique_typed_frame(
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    bytes_len: usize,
    record_index: u32,
    expected_guid: &str,
    expected_version: u32,
) -> Option<(usize, usize)> {
    let (start, end, _) = unique_typed_frame_where(
        offsets,
        meta_types,
        bytes_len,
        record_index,
        expected_guid,
        |version| version == expected_version,
    )?;
    Some((start, end))
}

struct DirectSelectionTargets {
    identity: u32,
    carrier: u32,
}

/// Parse the identity and the carrier record indices from a `5A1BF548` v1
/// direct persistent selection frame.
fn parse_direct_selection_targets(
    bytes: &[u8],
    member_header: &DesignRecordHeader,
) -> Option<DirectSelectionTargets> {
    let start = usize::try_from(member_header.byte_offset).ok()?;
    if exact_indexed_header_at(bytes, start, member_header.record_index)?
        != member_header.class_tag.as_str()
    {
        return None;
    }
    let mut cursor = start.checked_add(11)?;
    if take_at(bytes, &mut cursor, 10)? != [0; 10] {
        return None;
    }
    let nested = take_reference(bytes, &mut cursor)?.into_local()?.0;
    if !matches!(
        nested.checked_sub(u64::from(member_header.record_index)),
        Some(2 | 3)
    ) {
        return None;
    }
    if View::u32_le_at(bytes, cursor) != Some(1) {
        return None;
    }
    let prefix = parse_selection_guid_prefix(bytes, cursor.checked_add(4)?)?;
    let after_form = prefix.after_context_id.checked_add(8)?;
    if prefix.serialization_form != SelectionSerializationForm::Zero
        || View::u32_le_at(bytes, after_form) != Some(1)
    {
        return None;
    }
    cursor = after_form.checked_add(4)?;
    let carrier = take_reference(bytes, &mut cursor)?.into_local()?.0;
    Some(DirectSelectionTargets {
        identity: u32::try_from(nested).ok()?,
        carrier: u32::try_from(carrier).ok()?,
    })
}

enum TrackingIdentity {
    Point {
        owner: u32,
        persistent_id: u64,
    },
    Curve {
        owner: u32,
        primary_id: u64,
        secondary_id: u64,
    },
}

fn parse_point_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    record_index: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        POINT_IDENTITY_GUID,
        0,
    )?;
    if bytes.get(start.checked_add(11)?..start.checked_add(21)?)? != [0; 10] {
        return None;
    }
    let owner = View::u64_le_at(bytes, start.checked_add(21)?)?;
    let persistent_id = View::u64_le_at(bytes, start.checked_add(29)?)?;
    Some(TrackingIdentity::Point {
        owner: u32::try_from(owner).ok()?,
        persistent_id,
    })
}

fn parse_curve_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    record_index: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        CURVE_IDENTITY_GUID,
        0,
    )?;
    let fields = empty_prologue_end(bytes, start)?;
    let secondary_lead = View::u64_le_at(bytes, fields)?;
    let owner = View::u64_le_at(bytes, fields.checked_add(8)?)?;
    let primary_id = View::u32_le_at(bytes, fields.checked_add(16)?)?;
    let secondary_tail = View::u32_le_at(bytes, fields.checked_add(20)?)?;
    let secondary_id = match (secondary_lead, secondary_tail) {
        (0, tail) => u64::from(tail),
        (lead, 0) => lead,
        _ => return None,
    };
    Some(TrackingIdentity::Curve {
        owner: u32::try_from(owner).ok()?,
        primary_id: u64::from(primary_id),
        secondary_id,
    })
}

fn parse_wrapper_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    wrapper_rid: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        wrapper_rid,
        TRACKING_WRAPPER_GUID,
        2,
    )?;
    let mut cursor = empty_prologue_end(bytes, start)?;
    let target = u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
    parse_point_identity(bytes, offsets, meta_types, target)
        .or_else(|| parse_curve_identity(bytes, offsets, meta_types, target))
}

/// Per-stream indexes needed to resolve direct `5A1BF548` derivation selections.
struct DirectSelectionContext<'a> {
    bytes: &'a [u8],
    offsets: &'a IndexedRecordOffsets,
    meta_types: &'a [(String, u32)],
    stream: &'a str,
    source_ordinals: &'a HashMap<(&'a str, u32), u64>,
    points_by_owner_pid: &'a FastMap<(&'a str, u32, u64), Option<&'a SketchPoint>>,
    curves_by_owner_id: &'a FastMap<(&'a str, u32, u64, u64), Option<&'a SketchCurveIdentity>>,
    curves_by_owner_record: &'a FastMap<(&'a str, u32, u32), Option<&'a SketchCurveIdentity>>,
}

fn resolve_direct_selection_member(
    ctx: &DirectSelectionContext<'_>,
    member_header: &DesignRecordHeader,
    sketch_reference: u32,
    sketch_ordinal: u64,
) -> Option<(SketchDerivationSketchEntityKind, String, u32)> {
    let targets = parse_direct_selection_targets(ctx.bytes, member_header)?;
    resolve_selection_carrier(ctx, targets.carrier, sketch_reference, sketch_ordinal).or_else(
        || {
            let identity =
                parse_point_identity(ctx.bytes, ctx.offsets, ctx.meta_types, targets.identity)
                    .or_else(|| {
                        parse_curve_identity(
                            ctx.bytes,
                            ctx.offsets,
                            ctx.meta_types,
                            targets.identity,
                        )
                    })?;
            resolve_selection_identity(ctx, &identity, sketch_reference, sketch_ordinal)
        },
    )
}

/// The record of the Design stream that the nested identity of a direct
/// persistent selection names.
fn named_design_record(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    member_header: &DesignRecordHeader,
) -> Option<u32> {
    let targets = parse_direct_selection_targets(bytes, member_header)?;
    let (start, end) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        targets.identity,
        TRACKED_ENTITY_IDENTITY_TYPE_GUID,
        0,
    )?;
    let identity = empty_prologue_end(bytes, start)?;
    if end.checked_sub(identity) != Some(size_of::<u64>()) {
        return None;
    }
    u32::try_from(View::u64_le_at(bytes, identity)?).ok()
}

fn may_precede(
    ctx: &DirectSelectionContext<'_>,
    owner: u32,
    sketch_reference: u32,
    sketch_ordinal: u64,
) -> bool {
    match ctx.source_ordinals.get(&(ctx.stream, owner)) {
        Some(&owner_ordinal) => owner_ordinal < sketch_ordinal,
        None => owner != sketch_reference,
    }
}

fn resolve_selection_identity(
    ctx: &DirectSelectionContext<'_>,
    identity: &TrackingIdentity,
    sketch_reference: u32,
    sketch_ordinal: u64,
) -> Option<(SketchDerivationSketchEntityKind, String, u32)> {
    let (entity_kind, record_id, owner) = match *identity {
        TrackingIdentity::Point {
            owner,
            persistent_id,
        } => {
            let point = ctx
                .points_by_owner_pid
                .get(&(ctx.stream, owner, persistent_id))
                .copied()
                .flatten()?;
            (SketchDerivationSketchEntityKind::Point, &point.id, owner)
        }
        TrackingIdentity::Curve {
            owner,
            primary_id,
            secondary_id,
        } => {
            let curve = ctx
                .curves_by_owner_id
                .get(&(ctx.stream, owner, primary_id, secondary_id))
                .copied()
                .flatten()?;
            (SketchDerivationSketchEntityKind::Curve, &curve.id, owner)
        }
    };
    may_precede(ctx, owner, sketch_reference, sketch_ordinal)
        .then(|| (entity_kind, record_id.clone(), owner))
}

fn resolve_selection_carrier(
    ctx: &DirectSelectionContext<'_>,
    carrier_rid: u32,
    sketch_reference: u32,
    sketch_ordinal: u64,
) -> Option<(SketchDerivationSketchEntityKind, String, u32)> {
    let DirectSelectionContext {
        bytes,
        offsets,
        meta_types,
        stream,
        points_by_owner_pid,
        curves_by_owner_record,
        ..
    } = *ctx;
    let strictly_before = |owner: u32| may_precede(ctx, owner, sketch_reference, sketch_ordinal);
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_POINT_GUID,
        0,
    ) {
        let identity = if end.checked_sub(start) == Some(57)
            && bytes.get(start.checked_add(11)?..start.checked_add(21)?) == Some(&[0; 10])
            && View::f64_le_at(bytes, start.checked_add(21)?).is_some_and(f64::is_finite)
            && View::f64_le_at(bytes, start.checked_add(29)?).is_some_and(f64::is_finite)
            && View::f64_le_at(bytes, start.checked_add(37)?).is_some_and(f64::is_finite)
            && bytes.get(start.checked_add(45)?) == Some(&1)
        {
            let mut cursor = start.checked_add(46)?;
            let wrapper_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            if cursor != end {
                return None;
            }
            parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        } else if bytes.get(start.checked_add(174)?) == Some(&1) {
            let mut cursor = start.checked_add(174)?;
            let wrapper_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        } else if bytes.get(start.checked_add(170)?..start.checked_add(176)?)
            == Some(&[0, 1, 0, 0, 0, 0])
            && end >= start.checked_add(187)?
        {
            let mut cursor = start.checked_add(176)?;
            let target_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            parse_point_identity(bytes, offsets, meta_types, target_rid)
                .or_else(|| parse_wrapper_identity(bytes, offsets, meta_types, target_rid))?
        } else {
            return None;
        };
        return matches!(identity, TrackingIdentity::Point { .. })
            .then(|| resolve_selection_identity(ctx, &identity, sketch_reference, sketch_ordinal))
            .flatten();
    }
    let resolve_trailing_curve_wrapper = |start: usize, end: usize| {
        if end.checked_sub(start)? < 22 {
            return None;
        }
        let mut cursor = end.checked_sub(11)?;
        let wrapper_rid =
            u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
        if cursor != end {
            return None;
        }
        let identity = parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?;
        matches!(identity, TrackingIdentity::Curve { .. })
            .then(|| resolve_selection_identity(ctx, &identity, sketch_reference, sketch_ordinal))
            .flatten()
    };
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_LINE_GUID,
        0,
    ) {
        if let (Some(c1_start), Some(c2_start)) = (start.checked_add(69), start.checked_add(81)) {
            let two_point = (|| {
                let mut c1 = c1_start;
                let w1 = u32::try_from(take_reference(bytes, &mut c1)?.into_local()?.0).ok()?;
                let mut c2 = c2_start;
                let w2 = u32::try_from(take_reference(bytes, &mut c2)?.into_local()?.0).ok()?;
                let (
                    TrackingIdentity::Point {
                        owner: o1,
                        persistent_id: p1,
                    },
                    TrackingIdentity::Point {
                        owner: o2,
                        persistent_id: p2,
                    },
                ) = (
                    parse_wrapper_identity(bytes, offsets, meta_types, w1)?,
                    parse_wrapper_identity(bytes, offsets, meta_types, w2)?,
                )
                else {
                    return None;
                };
                if o1 != o2 || !strictly_before(o1) {
                    return None;
                }
                let pt1 = points_by_owner_pid
                    .get(&(stream, o1, p1))
                    .copied()
                    .flatten()?;
                let pt2 = points_by_owner_pid
                    .get(&(stream, o1, p2))
                    .copied()
                    .flatten()?;
                let mut shared = None;
                for &cid in pt1.companion().incident_curves {
                    if pt2.companion().incident_curves.contains(&cid) {
                        if shared.is_some() {
                            return None;
                        }
                        shared = Some(cid);
                    }
                }
                let cid = shared?;
                let curve = curves_by_owner_record
                    .get(&(stream, o1, cid))
                    .copied()
                    .flatten()?;
                Some((
                    SketchDerivationSketchEntityKind::Curve,
                    curve.id.clone(),
                    o1,
                ))
            })();
            if two_point.is_some() {
                return two_point;
            }
        }
        return resolve_trailing_curve_wrapper(start, end);
    }
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_ARC_GUID,
        0,
    )
    .or_else(|| {
        unique_typed_frame(
            offsets,
            meta_types,
            bytes.len(),
            carrier_rid,
            CARRIER_SPLINE_GUID,
            2,
        )
    }) {
        return resolve_trailing_curve_wrapper(start, end);
    }
    None
}

fn recipe_record_bounds(
    offsets: &IndexedRecordOffsets,
    member_header: &DesignRecordHeader,
    bytes_len: usize,
) -> Option<(u64, u64)> {
    let start = usize::try_from(member_header.byte_offset).ok()?;
    let mut position = start.checked_add(11)?;
    let mut rec_start = start;
    for delta in 0..4u32 {
        let idx = member_header.record_index.checked_add(delta)?;
        let off = offsets.first_at_or_after(position, idx)?;
        rec_start = off;
        position = off.checked_add(11)?;
    }
    let limit = member_header
        .record_index
        .checked_add(4)
        .and_then(|next| offsets.first_at_or_after(position, next))
        .unwrap_or(bytes_len);
    Some((u64::try_from(rec_start).ok()?, u64::try_from(limit).ok()?))
}

fn named_history_first(
    entering: Option<StateIndex>,
    named: Option<StateIndex>,
) -> (Option<StateIndex>, Option<StateIndex>) {
    match (entering, named) {
        (Some(entering), Some(named)) if entering.0 != named.0 => (Some(named), Some(entering)),
        (entering, named) => (entering.or(named), None),
    }
}

fn one_match(matches: &[SourceHit], entering: Option<usize>) -> Option<SourceHit> {
    matches
        .iter()
        .find(|found| Some(found.history_index) == entering)
        .or(match matches {
            [only] => Some(only),
            _ => None,
        })
        .copied()
}

fn preceding_sibling_states(
    preceding: &[FeatureState],
    primary: Option<usize>,
) -> (Vec<StateIndex>, bool) {
    let mut known = true;
    let mut seen_histories = primary.into_iter().collect::<FastSet<_>>();
    let mut out = Vec::new();
    for feature in preceding.iter().rev() {
        if !feature
            .bound
            .is_some_and(|history| seen_histories.insert(history))
        {
            continue;
        }
        match feature.left.known() {
            Some(state) => out.push(state),
            None => known = false,
        }
    }
    (out, known)
}

#[derive(Clone, Copy)]
struct AuxLocatorContext<'a> {
    scan: &'a ContainerScan<'a>,
    entry_name: &'a str,
    bytes: &'a [u8],
    stream: &'a str,
    expected_scope_record_index: u32,
}

#[derive(Debug, PartialEq, Eq)]
struct OccurrenceLocators {
    occurrences: Vec<u32>,
    complete: bool,
}

fn placed_results(
    results: Option<SolvedResults>,
    locators: Option<&OccurrenceLocators>,
) -> Option<SolvedResults> {
    results.filter(|_| locators.is_some_and(|locators| locators.complete))
}

/// Return the occurrence records when every auxiliary record attached to a
/// `2CA5A1CD` sketch derivation group is absent or parses as a compact
/// (non-transform) `2E3AC990` v3 occurrence-path locator targeting
/// `ctx.expected_scope_record_index`.
///
/// For each compact locator whose `entity_ref` resolves to a unique `549FBB80`
/// operation table with a single-element occurrence path, that `CE2913AA`
/// occurrence placement record index is collected so `state_picks` can filter
/// sibling candidates to the referenced component's B-rep history.
///
/// Groups that carry a 190-byte transform locator (or any unparsed auxiliary
/// record) return `None`: [`SourceComponent`] compares their sources.
fn aux_occurrence_records<'a>(
    scan: &'a ContainerScan<'a>,
    (entry_name, bytes, stream): (&'a str, &'a [u8], &'a str),
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    offsets_cache: &mut FastMap<&'a str, Option<Arc<IndexedRecordOffsets>>>,
    meta_types_cache: &mut FastMap<&'a str, Option<Vec<(String, u32)>>>,
) -> Option<OccurrenceLocators> {
    compact_aux_occurrence_records(
        AuxLocatorContext {
            scan,
            entry_name,
            bytes,
            stream,
            expected_scope_record_index: group.scope_record_index,
        },
        &group.frame.auxiliary_records,
        offsets_cache,
        meta_types_cache,
    )
}

fn compact_aux_occurrence_records<'a>(
    ctx: AuxLocatorContext<'a>,
    auxiliary_records: &[cadmpeg_f3d_native::records::identity::Located<u32>],
    offsets_cache: &mut FastMap<&'a str, Option<Arc<IndexedRecordOffsets>>>,
    meta_types_cache: &mut FastMap<&'a str, Option<Vec<(String, u32)>>>,
) -> Option<OccurrenceLocators> {
    if auxiliary_records.is_empty() {
        return Some(OccurrenceLocators {
            occurrences: Vec::new(),
            complete: true,
        });
    }
    let offsets = offsets_cache
        .entry(ctx.stream)
        .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(ctx.bytes))))
        .as_deref()?;
    let meta_types = meta_types_cache
        .entry(ctx.stream)
        .or_insert_with(|| {
            let meta = metadata_for_bulk_stream(ctx.scan, ctx.entry_name).ok()??;
            Some(
                meta.types
                    .iter()
                    .map(|t| (t.type_guid.as_str().to_owned(), t.version))
                    .collect(),
            )
        })
        .as_deref()?;
    let mut occurrences = Vec::new();
    let mut complete = true;
    for record in auxiliary_records {
        let entity_ref = is_compact_derivation_locator(
            ctx.bytes,
            offsets,
            meta_types,
            ctx.expected_scope_record_index,
            record.value,
        )?;
        let path = match unique_typed_frame_where(
            offsets,
            meta_types,
            ctx.bytes.len(),
            entity_ref,
            crate::xref::operation_pose::TYPE_GUID,
            |_| true,
        ) {
            Some((start, end, version)) => {
                crate::xref::operation_pose::path_record_indices_for_version(
                    version,
                    ctx.bytes.get(start..end)?,
                )
            }
            None => None,
        };
        match path.as_deref() {
            Some([single]) => {
                if !occurrences.contains(single) {
                    occurrences.push(*single);
                }
            }
            _ => complete = false,
        }
    }
    Some(OccurrenceLocators {
        occurrences,
        complete,
    })
}

/// If `record_index` is a unique 62-byte compact `2E3AC990` v3 locator
/// targeting `expected_scope_record_index` with a nonzero local wrapper ref and
/// a six-zero trailing terminator, return its `entity_ref` record index.
fn is_compact_derivation_locator(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    expected_scope_record_index: u32,
    record_index: u32,
) -> Option<u32> {
    let (start, end) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        LOCATOR_TYPE_GUID,
        3,
    )?;
    if end.checked_sub(start) != Some(62)
        || bytes.get(start.checked_add(11)?..start.checked_add(21)?) != Some(&[0; 10])
        || bytes.get(start.checked_add(21)?) != Some(&1)
        || !matches!(
            bytes.get(start.checked_add(30)?..start.checked_add(34)?),
            Some([0, 0, 0 | 1, 0])
        )
    {
        return None;
    }
    let entity_ref = u32::try_from(View::u64_le_at(bytes, start.checked_add(22)?)?).ok()?;
    let mut cursor = start.checked_add(34)?;
    let scope_ref = take_reference(bytes, &mut cursor)
        .and_then(cadmpeg_f3d_native::bytes::Reference::into_local)?;
    if scope_ref.0 != u64::from(expected_scope_record_index) {
        return None;
    }
    let nested_ref = take_reference(bytes, &mut cursor)
        .and_then(cadmpeg_f3d_native::bytes::Reference::into_local)?;
    (nested_ref.0 != 0 && bytes.get(cursor..end) == Some(&[0; 6])).then_some(entity_ref)
}

#[derive(Clone, Copy)]
struct RecipeMember<'r> {
    bytes: &'r [u8],
    offsets: &'r IndexedRecordOffsets,
    stream: &'r str,
    scope: &'r DesignParameterScope,
    group_record_index: u32,
    member_header: &'r DesignRecordHeader,
    member_end: u64,
    first_kind: ConstructionRecipeKind,
    recipes: &'r [ConstructionRecipe],
    recipe_index: &'r RecipeIndex<'r>,
}

fn resolve_recipe_member<'a>(
    ctx: &DecodeContext<'_>,
    member: RecipeMember<'_>,
    results: Option<&SolvedResults>,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<Finding<SourceEntity>>, CodecError> {
    let RecipeMember {
        bytes,
        offsets,
        stream,
        scope,
        group_record_index,
        member_header,
        member_end,
        first_kind,
        recipes,
        recipe_index,
    } = member;
    caches.search_exhausted = false;
    let mut sides_stopped = false;
    let found: Result<_, CodecError> = match first_kind {
        ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace => {
            let Some(result) = parse_face_operand_with_index(
                ctx,
                bytes,
                offsets,
                FaceOperandFrame {
                    scope,
                    scope_reference_ordinal: 0,
                    group_ownership: Some((group_record_index, 0)),
                    next_byte_offset: None,
                    registered_frame: None,
                    header: member_header,
                },
                recipe_index,
            ) else {
                return Ok(None);
            };
            let mut operand = result?;
            sides_stopped = operand.recipe_search_exhaustions != 0;
            let Ok(recipe_record_index) = i32::try_from(operand.recipe_record_index()) else {
                return Ok(None);
            };
            let face = resolve_face_source(&mut operand, recipe_record_index, topology, caches)?;
            if let Some(face) = face {
                return Ok(Some(Finding::Stated(face)));
            }
            Ok(results.and_then(|results| {
                let pick = pick_from_results(
                    ResultPickKind::Face,
                    results,
                    &operand.recipe_references,
                    topology,
                    caches,
                );
                picked(
                    pick,
                    caches.search_exhausted,
                    SketchDerivationEntityKind::Face,
                )
            }))
        }
        ConstructionRecipeKind::Edge => {
            let Some(parsed) = parse_recipe_operand(
                bytes,
                offsets,
                stream,
                member_header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::NextIndexedAfterRecipe { limit: member_end },
                ),
            ) else {
                return Ok(None);
            };
            let mut parsed = parsed?;
            let slot = resolve_edge_source(
                ctx,
                &mut parsed.recipe_references,
                &parsed.recipe_program,
                topology,
                caches,
            )?;
            if let Some(slot) = slot {
                return Ok(Some(Finding::Stated(SourceEntity::new(
                    SketchDerivationEntityKind::Edge,
                    slot,
                ))));
            }
            Ok(results.and_then(|results| {
                let pick = pick_from_results(
                    ResultPickKind::Edge,
                    results,
                    &parsed.recipe_references,
                    topology,
                    caches,
                );
                picked(
                    pick,
                    caches.search_exhausted,
                    SketchDerivationEntityKind::Edge,
                )
            }))
        }
        ConstructionRecipeKind::Vertex => {
            let recipe = parse_vertex_recipe(bytes, offsets, stream, member_header, recipes)
                .or_else(|| {
                    let parsed = parse_recipe_operand(
                        bytes,
                        offsets,
                        stream,
                        member_header,
                        recipes,
                        (
                            ConstructionRecipeKind::Vertex,
                            RecipeOperandTerminator::NextIndexedAfterRecipe { limit: member_end },
                        ),
                    )?;
                    let parsed = match parsed {
                        Ok(parsed) => parsed,
                        Err(error) => return Some(Err(error)),
                    };
                    DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
                        record_index: member_header.record_index,
                        byte_offset: member_header.byte_offset,
                        class_tag: member_header.class_tag.clone(),
                        paired_byte_offset: parsed.paired_byte_offset,
                        paired_class_tag: parsed.paired_class_tag,
                        recipe_record_index: parsed.recipe_record_index,
                        recipe_record_byte_offset: parsed.recipe_record_byte_offset,
                        recipe_id: parsed.recipe_id,
                        recipe_prefix_offset: parsed.recipe_prefix_offset,
                        recipe_prefix_bytes: parsed.recipe_prefix_bytes,
                        recipe_references: parsed.recipe_references,
                        recipe_program_offset: parsed.recipe_program_offset,
                        recipe_program: parsed.recipe_program,
                        resolution: None,
                        next_record_index: parsed.next_record_index,
                        next_byte_offset: parsed.next_byte_offset,
                    })
                    .ok()
                    .map(Ok)
                });
            let Some(recipe) = recipe else {
                return Ok(None);
            };
            let mut recipe = recipe?;
            let slot = resolve_vertex_source(&mut recipe, topology, caches)?;
            Ok(slot.map(|slot| {
                Finding::Stated(SourceEntity::new(SketchDerivationEntityKind::Vertex, slot))
            }))
        }
        ConstructionRecipeKind::Body => Ok(None),
    };
    // A search that stopped at its work limit found no answer, not an absent one.
    Ok(found?.or_else(|| (caches.search_exhausted || sides_stopped).then_some(Finding::Exhausted)))
}

fn picked(
    pick: ResultPick,
    exhausted: bool,
    kind: SketchDerivationEntityKind,
) -> Option<Finding<SourceEntity>> {
    match pick {
        _ if exhausted => Some(Finding::Exhausted),
        ResultPick::NoMatch => None,
        ResultPick::One(slot) => Some(Finding::Assumed(SourceEntity::new(kind, slot))),
        ResultPick::OfFirstOperand(slot) => Some(Finding::Assumed(SourceEntity {
            of_first_operand: true,
            ..SourceEntity::new(kind, slot)
        })),
        ResultPick::Open => Some(Finding::Open),
    }
}

// resource-cap: MAX_RESULT_COMPARISONS = 4
const MAX_RESULT_COMPARISONS: usize = 1 << 24;

#[derive(Default)]
pub(crate) struct SketchDerivationCaches<'a> {
    recipe_topologies: RecipeTopologyCache<'a>,
    face_recipes: SnapshotCache<'a, AsmHistoricalTopology, FaceRecipeIndex>,
    topology_queries: TopologyQueryCache<'a>,
    edge_traces: SnapshotCache<'a, AsmHistoricalTopology, EdgeTraces>,
    search_exhausted: bool,
    live_faces: SnapshotCache<'a, AsmHistoricalTopology, FamilySlots<'a>>,
    live_edges: SnapshotCache<'a, AsmHistoricalTopology, FamilySlots<'a>>,
    live_vertices: SnapshotCache<'a, AsmHistoricalTopology, FamilySlots<'a>>,
}

#[derive(Clone, Copy)]
enum ResultPickKind {
    Face,
    Edge,
}

fn pick_from_results<'a>(
    kind: ResultPickKind,
    results: &SolvedResults,
    references: &[DesignRecipeReference],
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> ResultPick {
    let faces = named_slots(
        references,
        caches
            .live_faces
            .get(topology, |topology| FamilySlots::new(&topology.faces)),
        |reference| reference.candidate_faces.iter().map(FaceId::as_str),
    );
    let traces = caches.edge_traces.get(topology, EdgeTraces::new);
    let boundaries = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let budget = WorkBudget::new(MAX_RESULT_COMPARISONS);
    let pick = match kind {
        ResultPickKind::Face => {
            let own = first_operand(references).len();
            results.face((&faces, own), &boundaries.boundaries, traces, &budget)
        }
        ResultPickKind::Edge => {
            let edges = named_slots(
                references,
                caches
                    .live_edges
                    .get(topology, |topology| FamilySlots::new(&topology.edges)),
                |reference| reference.candidate_edges.iter().map(EdgeId::as_str),
            );
            results.edge(&faces, &edges, &boundaries.boundaries, traces, &budget)
        }
    };
    caches.search_exhausted |= budget.exhausted();
    pick
}

fn named_slots<'a, I: Iterator<Item = &'a str>>(
    references: &'a [DesignRecipeReference],
    live: &FamilySlots<'_>,
    select: impl Fn(&'a DesignRecipeReference) -> I,
) -> Vec<Vec<i64>> {
    references
        .iter()
        .map(|reference| live_slots(select(reference), live))
        .collect()
}

fn live_slots<'i>(ids: impl Iterator<Item = &'i str>, live: &FamilySlots<'_>) -> Vec<i64> {
    ids.filter_map(stable_ref)
        .filter(|slot| live.contains(*slot))
        .collect()
}

fn one_slot(slots: &[i64]) -> Option<i64> {
    let (first, rest) = slots.split_first()?;
    rest.iter().all(|slot| slot == first).then_some(*first)
}

pub(crate) fn resolve_face_source<'a>(
    operand: &mut DesignFaceOperand,
    recipe_record_index: i32,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<SourceEntity>, CodecError> {
    for reference in &mut operand.recipe_references {
        bind_historical_recipe_reference_candidates(
            reference,
            topology,
            &mut caches.recipe_topologies,
        )?;
    }
    let live_faces = caches
        .live_faces
        .get(topology, |topology| FamilySlots::new(&topology.faces));
    let mut every_name = false;
    let mut face = None;
    if FaceRecipeIndex::reads(operand) {
        let index = caches.face_recipes.get(topology, FaceRecipeIndex::new);
        let work = || WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let read = match index.resolve_complete(operand, &work()) {
            Ok(None) => index.resolve_loop_program(operand, &work()),
            read => read,
        };
        let Ok(read) = read else {
            caches.search_exhausted = true;
            return Ok(None);
        };
        face = read;
        if face.is_none() {
            face = index.resolve_every_name(operand);
            every_name = face.is_some();
        }
    }
    if face.is_none() {
        let candidates = direct_face_recipe_candidates(
            operand.recipe_kind,
            &operand.recipe_references,
            recipe_record_index,
        );
        face = one_slot(&live_slots(
            candidates.iter().flatten().map(FaceId::as_str),
            live_faces,
        ));
    }
    Ok(face
        .filter(|slot| live_faces.contains(*slot))
        .map(|slot| SourceEntity {
            every_name,
            ..SourceEntity::new(SketchDerivationEntityKind::Face, slot)
        }))
}

pub(crate) fn resolve_edge_source<'a>(
    ctx: &DecodeContext<'_>,
    references: &mut [DesignRecipeReference],
    recipe_program: &[i32],
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<i64>, CodecError> {
    for reference in references.iter_mut() {
        bind_historical_recipe_reference_candidates(
            reference,
            topology,
            &mut caches.recipe_topologies,
        )?;
    }
    let live_edges = caches
        .live_edges
        .get(topology, |topology| FamilySlots::new(&topology.edges));
    let named = named_slots(references, live_edges, |reference| {
        reference.candidate_edges.iter().map(EdgeId::as_str)
    })
    .into_iter()
    .filter(|edges| !edges.is_empty())
    .map(Some);
    if let Some([edge]) = common_edges(named).as_deref() {
        return Ok(Some(*edge));
    }
    let live_faces = caches
        .live_faces
        .get(topology, |topology| FamilySlots::new(&topology.faces));
    let boundary_index = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let boundary = |face: i64| {
        let edges = boundary_index.boundaries.get(face)?.iter().copied();
        Some(
            edges
                .filter(|slot| live_edges.contains(*slot))
                .collect::<Vec<_>>(),
        )
    };
    let budget = WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    let structure = edge_recipe_structure_within(ctx, &budget, recipe_program);
    caches.search_exhausted |= budget.exhausted();
    if let Ok(Some(structure)) = structure {
        let lanes = reference_lanes(references);
        if let Some(edge) = primary_reference_common_edge(&structure, |ordinal| {
            let lane = lanes.get(ordinal)?;
            let ids = lane
                .iter()
                .flat_map(|reference| reference.candidate_faces.iter());
            let face = one_slot(&live_slots(ids.map(FaceId::as_str), live_faces))?;
            Some((face, boundary(face)?))
        }) {
            return Ok(Some(edge));
        }
    }
    let mut unique_faces = Vec::new();
    for faces in named_slots(references, live_faces, |reference| {
        reference.candidate_faces.iter().map(FaceId::as_str)
    }) {
        if let Some(face) = one_slot(&faces) {
            if !unique_faces.contains(&face) {
                unique_faces.push(face);
            }
        }
    }
    if unique_faces.len() < 2 {
        return Ok(None);
    }
    let shared = common_edges(unique_faces.into_iter().map(boundary));
    Ok(shared.and_then(|edges| sole(edges.into_iter())))
}

pub(crate) fn resolve_vertex_source<'a>(
    recipe: &mut DesignVertexRecipe,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<i64>, CodecError> {
    let vertex = common_recipe_vertex(
        &mut recipe.recipe_references,
        topology,
        &mut caches.recipe_topologies,
        &mut caches.topology_queries,
    )?;
    let live_vertices = caches
        .live_vertices
        .get(topology, |topology| FamilySlots::new(&topology.vertices));
    Ok(vertex.filter(|slot| live_vertices.contains(*slot)))
}

#[cfg(test)]
mod tests {
    mod solved_sources;

    use super::super::feature_states::LeftState;
    use super::*;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalEdgeSample,
        AsmHistoricalPersistentSubentityTag, AsmHistoricalPoint,
    };
    use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
    use cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipeDraft;
    use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use cadmpeg_ir::math::Vector3;

    fn tag(
        entity_kind: AsmHistoricalEntityKind,
        entity_ref: i64,
        token: &str,
        design_ref: i64,
    ) -> AsmHistoricalPersistentSubentityTag {
        crate::test_support::history::entity_name_tag(
            entity_kind,
            entity_ref,
            token,
            token.parse().unwrap_or(0),
            &[design_ref],
        )
    }

    fn recipe_ref(token: &str, design_ref: i64, selector_offset: u64) -> DesignRecipeReference {
        DesignRecipeReference {
            selector: 1,
            selector_offset,
            token: token.to_owned(),
            token_integer: token.parse().unwrap_or(0),
            discriminator: 0,
            token_offset: selector_offset,
            design_reference: design_ref,
            design_reference_offset: selector_offset,
            candidate_faces: Vec::new(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: None,
        }
    }

    fn box_corner_topology() -> AsmHistoricalTopology {
        AsmHistoricalTopology {
            persistent_subentity_tags: vec![
                tag(AsmHistoricalEntityKind::Face, 10, "1", 500),
                tag(AsmHistoricalEntityKind::Face, 20, "2", 500),
                tag(AsmHistoricalEntityKind::Face, 30, "3", 500),
                tag(AsmHistoricalEntityKind::Face, 10, "9", 600),
                tag(AsmHistoricalEntityKind::Face, 20, "9", 600),
                tag(AsmHistoricalEntityKind::Edge, 100, "7", 700),
                tag(AsmHistoricalEntityKind::Edge, 100, "8", 700),
                tag(AsmHistoricalEntityKind::Edge, 101, "8", 700),
            ]
            .into(),
            ..crate::test_support::history::topology_from_loops(
                &[
                    (10, 200, &[(300, 100), (301, 101)]),
                    (20, 201, &[(302, 100), (303, 102)]),
                    (30, 202, &[(304, 101), (305, 103)]),
                ],
                &[
                    (100, 1000, 1001),
                    (101, 1000, 1002),
                    (102, 1000, 1003),
                    (103, 1002, 1003),
                ],
                (1000, 50, Point3::new(0.0, 0.0, 0.0)),
            )
        }
    }

    fn placed_box_corner() -> AsmHistoricalTopology {
        let positions = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(0.0, 0.0, 10.0),
        ];
        let sample = |edge, x, y, z| {
            AsmHistoricalEdgeSample::compact(
                edge,
                Point3::new(x, y, z),
                Point3::new(x, y, z)
                    .vector_from(Point3::new(0.0, 0.0, 0.0))
                    .unit(),
            )
        };
        AsmHistoricalTopology {
            vertex_points: [(1000, 50), (1001, 51), (1002, 52), (1003, 53)]
                .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                .to_vec()
                .into(),
            point_positions: (50..)
                .zip(positions)
                .map(|(point, position)| AsmHistoricalPoint { point, position })
                .collect::<Vec<_>>()
                .into(),
            edge_samples: vec![
                sample(100, 5.0, 0.0, 0.0),
                sample(101, 0.0, 5.0, 0.0),
                sample(102, 0.0, 0.0, 5.0),
                sample(103, 0.0, 5.0, 5.0),
            ]
            .into(),
            ..box_corner_topology()
        }
    }

    #[test]
    fn edge_source_resolves_unique_direct_edge_and_shared_face_edge_and_rejects_ambiguous() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let topology = box_corner_topology();
        let mut caches = SketchDerivationCaches::default();

        let mut refs = vec![recipe_ref("7", 700, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        let mut refs = vec![recipe_ref("8", 700, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        let mut refs = vec![recipe_ref("8", 700, 10), recipe_ref("7", 700, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        let mut refs = vec![recipe_ref("1", 500, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        let mut refs = vec![recipe_ref("1", 500, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        let mut refs = vec![recipe_ref("9", 600, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        let primary_side_program = [
            -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0,
            -1, 0, 0, -1,
        ];
        let mut refs = vec![
            recipe_ref("1", 500, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ];
        assert_eq!(
            resolve_edge_source(
                &ctx,
                &mut refs,
                &primary_side_program,
                &topology,
                &mut caches
            )
            .unwrap(),
            Some(100)
        );
    }

    #[test]
    fn vertex_source_resolves_unique_common_vertex_and_rejects_ambiguous_or_missing() {
        let topology = box_corner_topology();
        let mut caches = SketchDerivationCaches::default();

        let make_recipe = |refs| {
            DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
                record_index: 10,
                byte_offset: 100,
                class_tag: "260".to_owned().try_into().unwrap(),
                paired_byte_offset: 120,
                paired_class_tag: "260".to_owned().try_into().unwrap(),
                recipe_record_index: 13,
                recipe_record_byte_offset: 130,
                recipe_id: "f3d:recipe#13".to_owned(),
                recipe_prefix_offset: 141,
                recipe_prefix_bytes: Vec::new(),
                recipe_references: refs,
                recipe_program_offset: 145,
                recipe_program: Vec::new(),
                resolution: None,
                next_record_index: 15,
                next_byte_offset: 160,
            })
            .unwrap()
        };

        let mut recipe = make_recipe(vec![
            recipe_ref("1", 500, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            Some(1000)
        );

        let mut recipe = make_recipe(vec![recipe_ref("1", 500, 10), recipe_ref("2", 500, 20)]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            None
        );

        let mut recipe = make_recipe(vec![
            recipe_ref("9", 600, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            None
        );

        let mut topology_no_pos = topology.clone();
        topology_no_pos.vertex_points.clear();
        topology_no_pos.point_positions.clear();
        let mut topology_unique = topology_no_pos;
        topology_unique.persistent_subentity_tags.push(tag(
            AsmHistoricalEntityKind::Face,
            10,
            "10",
            610,
        ));
        topology_unique.persistent_subentity_tags.push(tag(
            AsmHistoricalEntityKind::Face,
            20,
            "10",
            610,
        ));
        topology_unique.vertices.push(1004);
        topology_unique.vertices.push(1005);
        topology_unique.edge_vertices = vec![
            AsmHistoricalEdge {
                edge: 100,
                start_vertex: 1000,
                end_vertex: 1001,
            },
            AsmHistoricalEdge {
                edge: 101,
                start_vertex: 1000,
                end_vertex: 1002,
            },
            AsmHistoricalEdge {
                edge: 102,
                start_vertex: 1000,
                end_vertex: 1004,
            },
            AsmHistoricalEdge {
                edge: 103,
                start_vertex: 1002,
                end_vertex: 1005,
            },
        ]
        .into();
        let mut recipe = make_recipe(vec![
            recipe_ref("10", 610, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        let mut caches_unique = SketchDerivationCaches::default();
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology_unique, &mut caches_unique).unwrap(),
            Some(1000)
        );

        let mut recipe = make_recipe(vec![recipe_ref("99", 500, 10)]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology_unique, &mut caches_unique).unwrap(),
            None
        );
    }

    fn feature(ordinal: u64, bound: Option<usize>, left: LeftState) -> FeatureState {
        FeatureState {
            ordinal,
            bound,
            left,
        }
    }

    #[test]
    fn sibling_states_are_the_latest_of_each_bound_history_but_the_primary() {
        let known =
            |ordinal, state: StateIndex| feature(ordinal, Some(state.0), LeftState::Known(state));
        let preceding = [
            known(1, (0, 0)),
            known(2, (1, 0)),
            known(3, (1, 1)),
            known(4, (0, 1)),
            feature(5, None, LeftState::Known((2, 0))),
        ];
        assert_eq!(
            preceding_sibling_states(&preceding, Some(0)),
            (vec![(1, 1)], true)
        );
        assert_eq!(
            preceding_sibling_states(&preceding, None),
            (vec![(0, 1), (1, 1)], true)
        );
        let absent = [
            known(1, (1, 0)),
            feature(2, Some(1), LeftState::Open(vec![1])),
        ];
        assert_eq!(
            preceding_sibling_states(&absent, Some(0)),
            (Vec::new(), false)
        );
    }

    const SKETCH: u32 = 1500;
    const PLACEMENT: u32 = 9;
    const GROUP: u32 = 1510;
    const SELECTION: u32 = 1520;
    const BODY_NODE: u32 = 1540;
    const BODY_SCOPE: u32 = 1400;
    const COPY_SCOPE: u32 = 1450;

    fn projected_edge_archive(flag: u8) -> Vec<u8> {
        projected_archive(
            flag,
            &[("7", 700)],
            &[NO_COMPONENT],
            [None; 2],
            |_| {},
            &[-1, -1],
        )
    }

    /// A context GUID that names no component of a fixture.
    const NO_COMPONENT: &str = "66666666-7777-8888-9999-AAAAAAAAAAAA";

    /// A projection whose edge recipe has one prefix operand for each of `names`
    /// and whose member stores `contexts`.
    fn projected_archive(
        flag: u8,
        names: &[(&str, u32)],
        contexts: &[&str],
        locators: [Option<u32>; 2],
        append: impl FnOnce(&mut crate::test_support::record_archive::RecordArchive),
        program: &[i32],
    ) -> Vec<u8> {
        recipe_archive(
            "edge_recipe_data",
            flag,
            names,
            contexts,
            locators,
            append,
            program,
        )
    }

    fn recipe_archive(
        family: &str,
        flag: u8,
        names: &[(&str, u32)],
        contexts: &[&str],
        locators: [Option<u32>; 2],
        append: impl FnOnce(&mut crate::test_support::record_archive::RecordArchive),
        program: &[i32],
    ) -> Vec<u8> {
        use crate::test_support::{lp_utf16, push_reference_u64};
        use cadmpeg_test_support::bytes::push_lp;
        const COMPANION: (&str, u32) = ("6CCF41D5-40BE-48ED-A834-18F3EAED6C57", 1);
        let words = |out: &mut Vec<u8>, words: &[u32]| {
            for word in words {
                out.extend_from_slice(&word.to_le_bytes());
            }
        };
        let mut records = crate::test_support::record_archive::RecordArchive::new();
        records.derive(
            RECIPE_SELECTION_GUID,
            "6144EA59-3ACA-4172-9F14-A6531E94D69B",
        );
        crate::test_support::operand_records::append_group_with_locators(
            &mut records,
            SKETCH,
            GROUP,
            0x81,
            SELECTION,
            locators,
        );
        append(&mut records);

        let mut selection = vec![0; 11];
        selection.push(flag);
        push_reference_u64(&mut selection, u64::from(SELECTION + 3));
        words(&mut selection, &[u32::try_from(contexts.len()).unwrap()]);
        for context in contexts {
            lp_utf16(&mut selection, "11111111-2222-3333-4444-555555555555");
            lp_utf16(&mut selection, context);
        }
        words(&mut selection, &[2, 0, 0, 1]);
        push_reference_u64(&mut selection, u64::from(BODY_NODE));
        records.append((RECIPE_SELECTION_GUID, 3), SELECTION, &selection, &[]);
        for nested in [SELECTION + 1, SELECTION + 2] {
            records.append_unpaired(COMPANION, nested, &[0; 10]);
        }
        let mut recipe = vec![0; 10];
        words(&mut recipe, &[1, 3, u32::try_from(names.len()).unwrap()]);
        for (token, design_reference) in names {
            words(&mut recipe, &[1]);
            push_lp(&mut recipe, token);
            words(
                &mut recipe,
                &[token.parse().unwrap(), 1, *design_reference, 0],
            );
        }
        words(&mut recipe, &[0]);
        push_lp(&mut recipe, family);
        for word in program {
            recipe.extend_from_slice(&word.to_le_bytes());
        }
        records.append_unpaired(COMPANION, SELECTION + 3, &recipe);
        records.append_unpaired(COMPANION, SELECTION + 4, &[0; 10]);

        let mut node = vec![0; 10];
        lp_utf16(&mut node, "20000000-0000-0000-0000-000000000001");
        node.extend_from_slice(&[0, 1]);
        push_reference_u64(&mut node, u64::from(BODY_NODE + 10));
        push_reference_u64(&mut node, u64::from(BODY_SCOPE));
        let class = (
            cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
            1,
        );
        records.append(class, BODY_NODE, &node, &[]);
        let smbh = crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh();
        records.finish(&smbh, SKETCH)
    }

    #[test]
    fn a_source_recipe_program_over_the_limit_is_reported_once() {
        let archive = projected_archive(
            0,
            &[("7", 700)],
            &[NO_COMPONENT],
            [None; 2],
            |_| {},
            &vec![-1; 70_000],
        );
        let histories = [("body", 5), ("copy", 9)].map(|(blob, state)| {
            let id = format!("f3d:Breps/BREP.{blob}.smbh:asm-history#0");
            body_state_with_inserted(&id, state, vec![1])
        });
        let (derivation, losses) = resolved_derivation(
            &archive,
            &[BODY_SCOPE, COPY_SCOPE, SKETCH],
            &histories,
            None,
            None,
        );
        assert!(derivation.resolved_source.is_none());
        assert_eq!(losses.len(), 1, "{losses:?}");
    }

    fn projected_edge_source(
        flag: u8,
        scopes: &[u32],
        histories: &[AsmHistory],
    ) -> Option<(String, i64, bool)> {
        projected_edge_source_with(flag, scopes, histories, None)
    }

    fn projected_edge_source_with(
        flag: u8,
        scopes: &[u32],
        histories: &[AsmHistory],
        geometry: Option<&SketchCurveGeometry>,
    ) -> Option<(String, i64, bool)> {
        let archive = projected_edge_archive(flag);
        let source = resolved_derivation(&archive, scopes, histories, geometry, None)
            .0
            .resolved_source?;
        assert_eq!(
            (source.entity_kind, source.slot, source.member_record_index),
            (SketchDerivationEntityKind::Edge, 100, SELECTION)
        );
        Some((source.brep_source?, source.state_id, source.history_assumed))
    }

    fn resolved_derivation(
        archive: &[u8],
        scopes: &[u32],
        histories: &[AsmHistory],
        geometry: Option<&SketchCurveGeometry>,
        component: Option<&DesignComponentNamingSpace>,
    ) -> (SketchDerivation, Vec<LossNote>) {
        let scan_source = |scan: &ContainerScan<'_>| {
            let entry = scan
                .entries
                .iter()
                .find(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
                .unwrap();
            let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
            let scope_id = |record: u32| format!("{stream}:design-parameter-scope#{record}");
            let scopes: Vec<_> = scopes
                .iter()
                .map(|&record| {
                    let state = match record {
                        BODY_SCOPE => Some(5),
                        COPY_SCOPE => Some(9),
                        _ => None,
                    };
                    let kind = if state.is_some() {
                        DesignFeatureKind::Split
                    } else {
                        DesignFeatureKind::Sketch
                    };
                    let mut scope =
                        DesignParameterScope::try_empty(&scope_id(record), kind, record).unwrap();
                    if let Some(state) = state {
                        scope
                            .try_edit(|draft| {
                                draft.history_state_id = Some(state);
                                draft.previous_history_state_id = Some(state - 1);
                                draft.layout_fixture_tail();
                            })
                            .unwrap();
                    }
                    scope
                })
                .collect();
            let bytes = scan.entry_bytes(&entry.name).unwrap();
            let meta = metadata_for_bulk_stream(scan, &entry.name)
                .unwrap()
                .unwrap();
            let headers: Vec<_> = crate::metastream::primary_record_frames(&meta, bytes.len())
                .unwrap()
                .into_iter()
                .map(|frame| DesignRecordHeader {
                    id: format!("{stream}:design-record-header#{}", frame.start),
                    record_index: u32::try_from(frame.entity_id).unwrap(),
                    class_tag: std::str::from_utf8(&bytes[frame.start + 4..frame.start + 7])
                        .unwrap()
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    byte_offset: u64::try_from(frame.start).unwrap(),
                })
                .collect();
            let header_index =
                crate::design::decode::operands::face_sources::indexed_operand_headers(&headers);
            let mut recipes = crate::design::decode::parameters::decode_recipes(scan).unwrap();
            recipes.retain(|recipe| recipe.kind != ConstructionRecipeKind::Body);
            let scope_histories =
                crate::test_support::history::drafted_histories(histories.iter().map(|history| {
                    let body = history.states().iter().any(|state| state.state_id == 5);
                    let record = if body { BODY_SCOPE } else { COPY_SCOPE };
                    (scope_id(record), history.id.clone())
                }));
            let mut derivations = vec![SketchDerivation {
                id: format!("{stream}:sketch-derivation#100"),
                record_index: 100,
                byte_offset: 100,
                version: 1,
                projected: true,
                kind: 3,
                sketch_reference: SKETCH,
                source_reference: GROUP,
                results: vec![Some(1)],
                resolved_source: None,
                resolved_sketch_source: None,
                datum_source: None,
                sibling_candidates: Vec::new(),
                recipe_search_exhausted: false,
                sibling_occurrence_records: Vec::new(),
                assumed_source: None,
                source_places: None,
            }];
            let curve = SketchCurveIdentity {
                id: format!("{stream}:curve#1"),
                record_index: 1,
                owner_reference: Some(PLACEMENT),
                geometry_group: None,
                class_tag: "375".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: std::num::NonZeroU64::new(1).unwrap(),
                secondary_id: 0,
                geometry: geometry.cloned(),
                planar_z_noise: None,
                tail_marker: Some(0),
                construction: Some(false),
                fixed: Some(false),
            };
            let (mut placement, _) =
                crate::design::test_support::placed_sketch(2, SKETCH, u64::from(PLACEMENT));
            placement.id = format!("{stream}:placement#2");
            let naming_spaces = component
                .map(|space| DesignComponentNamingSpace {
                    id: format!("{stream}:component-naming-space#20"),
                    ..space.clone()
                })
                .into_iter()
                .collect::<Vec<_>>();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let losses = resolve_sketch_derivation_sources(
                &ctx,
                scan,
                &mut derivations,
                &SourceResolutionInputs {
                    scopes: &scopes,
                    order: crate::design::test_support::order_of(
                        &crate::design::test_support::synthetic_feature_timelines(&scopes),
                    ),
                    headers: &header_index,
                    recipes: &recipes,
                    histories,
                    scope_histories: &scope_histories,
                    sketch_points: &[],
                    sketch_curves: &[curve],
                    sketch_placements: &[placement],
                    foot_origins: &BTreeSet::new(),
                    linear_tolerance: 1.0e-6,
                    naming_spaces: &naming_spaces,
                },
            )
            .unwrap();
            (derivations.remove(0), losses)
        };
        crate::test_support::zip_fixture::with_scan(archive, scan_source)
    }

    fn direct_pick_archive(
        identity: (&'static str, u32),
        body: &[u8],
        locators: [Option<u32>; 2],
    ) -> Vec<u8> {
        use crate::test_support::{lp_utf16, push_reference_u64};
        let mut records = crate::test_support::record_archive::RecordArchive::new();
        records.derive(
            DIRECT_SELECTION_GUID,
            "6144EA59-3ACA-4172-9F14-A6531E94D69B",
        );
        crate::test_support::operand_records::append_group_with_locators(
            &mut records,
            SKETCH,
            GROUP,
            0x81,
            SELECTION,
            locators,
        );
        let mut selection = vec![0; 10];
        push_reference_u64(&mut selection, u64::from(SELECTION + 3));
        selection.extend_from_slice(&1_u32.to_le_bytes());
        lp_utf16(&mut selection, "11111111-2222-3333-4444-555555555555");
        lp_utf16(&mut selection, "66666666-7777-8888-9999-AAAAAAAAAAAA");
        for word in [2_u32, 0, 1] {
            selection.extend_from_slice(&word.to_le_bytes());
        }
        push_reference_u64(&mut selection, u64::from(SELECTION + 4));
        records.append((DIRECT_SELECTION_GUID, 1), SELECTION, &selection, &[]);
        records.append_unpaired(identity, SELECTION + 3, body);
        records.append_unpaired(
            ("CC54ECA5-0000-4000-8000-000000000001", 0),
            SELECTION + 4,
            &[0; 10],
        );
        let smbh = crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh();
        records.finish(&smbh, SKETCH)
    }

    /// f3d.md: the compact tracked identity stores one u64 at offset 21, after
    /// ten zero bytes, and ends there.
    #[test]
    fn a_direct_pick_names_the_record_of_its_compact_tracked_identity() {
        const NAMED: u32 = 77;
        const TRACKED: &str = TRACKED_ENTITY_IDENTITY_TYPE_GUID;
        let named = |identity: u64, tail: &[u8]| {
            let mut body = vec![0; 10];
            body.extend_from_slice(&identity.to_le_bytes());
            body.extend_from_slice(tail);
            body
        };
        for (label, class, body, expected) in [
            (
                "compact",
                (TRACKED, 0),
                named(NAMED.into(), &[]),
                Some(NAMED),
            ),
            ("longer", (TRACKED, 0), named(NAMED.into(), &[0; 8]), None),
            (
                "another version",
                (TRACKED, 1),
                named(NAMED.into(), &[]),
                None,
            ),
            (
                "another type",
                ("CC54ECA5-0000-4000-8000-000000000002", 0),
                named(NAMED.into(), &[]),
                None,
            ),
            ("no record index", (TRACKED, 0), named(1 << 32, &[]), None),
        ] {
            let archive = direct_pick_archive(class, &body, [None; 2]);
            let derivation = resolved_derivation(&archive, &[SKETCH], &[], None, None).0;
            assert_eq!(
                derivation
                    .datum_source
                    .map(|source| (source.member_record_index, source.entity_record_index)),
                expected.map(|record| (SELECTION, record)),
                "{label}"
            );
        }
        let located = [Some(1560), Some(1570)];
        let archive = direct_pick_archive((TRACKED, 0), &named(NAMED.into(), &[]), located);
        let derivation = resolved_derivation(&archive, &[SKETCH], &[], None, None).0;
        assert_eq!(derivation.datum_source, None);
    }

    #[test]
    fn a_sketch_source_search_that_stops_without_solved_results_is_marked() {
        // No reference names an edge, so the two-clause search runs, and the
        // trailing words of the program take it past its work limit.
        let mut program = vec![-1, -1, 2, 0, -1, 1, -1];
        program.extend_from_slice(&[1, -1, 2, 5, -1, 7, -1]);
        program.extend_from_slice(&[0; 3000]);
        let archive = projected_archive(
            0,
            &[("8", 800)],
            &[NO_COMPONENT],
            [None; 2],
            |_| {},
            &program,
        );
        let history =
            body_state_with_inserted("f3d:Breps/BREP.body.smbh:asm-history#0", 5, vec![1]);

        let derivation =
            resolved_derivation(&archive, &[BODY_SCOPE, SKETCH], &[history], None, None).0;

        assert!(derivation.resolved_source.is_none());
        assert!(derivation.recipe_search_exhausted);
    }

    #[test]
    fn a_face_source_search_that_stops_inside_a_side_clause_is_marked() {
        // One face node whose side clauses take the side search past its work
        // limit, so the member names no face.
        let mut program = vec![0, -1, 1];
        program.extend_from_slice(&[-1, -1, 2, 1, -1, 0, -1, 2, -1, 2, 5, -1, 7, -1]);
        for _ in 0..950 {
            program.extend_from_slice(&[1, 0, 1, 1, 1, 1, 1, 1, 1, 0, 2, -1, 0, 0, -1]);
        }
        let archive = recipe_archive(
            "face_recipe_data",
            0,
            &[("8", 800)],
            &[NO_COMPONENT],
            [None; 2],
            |_| {},
            &program,
        );
        let history =
            body_state_with_inserted("f3d:Breps/BREP.body.smbh:asm-history#0", 5, vec![1]);

        let derivation =
            resolved_derivation(&archive, &[BODY_SCOPE, SKETCH], &[history], None, None).0;

        assert!(derivation.resolved_source.is_none());
        assert!(derivation.recipe_search_exhausted);
    }

    #[test]
    fn a_projected_edge_lies_on_the_named_body_and_a_match_elsewhere_is_assumed() {
        let body = body_state_with_inserted("f3d:Breps/BREP.body.smbh:asm-history#0", 5, vec![1]);
        let copy = body_state_with_inserted("f3d:Breps/BREP.copy.smbh:asm-history#0", 9, vec![1]);
        let mut unmatched = body.clone();
        crate::test_support::history::edit(&mut unmatched, 0, |topology, _| {
            topology.persistent_subentity_tags.clear();
        });
        let on_body = |assumed| Some(("body.smbh".to_owned(), 5, assumed));
        let on_copy = |assumed| Some(("copy.smbh".to_owned(), 9, assumed));

        let all = [BODY_SCOPE, COPY_SCOPE, SKETCH];
        let histories = [body.clone(), copy.clone()];
        assert_eq!(projected_edge_source(0, &all, &histories), on_body(false));
        let body_last = [COPY_SCOPE, BODY_SCOPE, SKETCH];
        assert_eq!(
            projected_edge_source(0, &body_last, &histories),
            on_body(false)
        );
        assert_eq!(projected_edge_source(1, &all, &histories), on_body(true));
        assert_eq!(
            projected_edge_source(1, &body_last, &histories),
            on_body(true)
        );
        assert_eq!(
            projected_edge_source(1, &[BODY_SCOPE, SKETCH], &histories[..1]),
            on_body(false)
        );
        let histories = [unmatched, copy.clone()];
        assert_eq!(projected_edge_source(0, &all, &histories), on_copy(true));
        assert_eq!(
            projected_edge_source(0, &body_last, &histories),
            on_copy(true)
        );
        let without_creator = [COPY_SCOPE, SKETCH];
        let histories = [body, copy.clone()];
        assert_eq!(
            projected_edge_source(0, &without_creator, &histories),
            on_copy(true)
        );
        assert_eq!(
            projected_edge_source(0, &without_creator, &[copy]),
            on_copy(false)
        );
    }

    #[test]
    fn a_flagged_edge_is_the_source_when_the_result_is_its_projection() {
        use cadmpeg_f3d_native::history_records::{
            AsmHistoricalCurveAxis, AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding,
        };
        let with_edge = |mut history: AsmHistory, shift: f64| {
            crate::test_support::history::edit(&mut history, 0, |topology, _| {
                topology.points = vec![50, 51].into();
                topology.curves = vec![60].into();
                topology.vertex_points = [(1000, 50), (1001, 51)]
                    .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                    .to_vec()
                    .into();
                topology.point_positions = [(50, 1.0), (51, 4.0)]
                    .map(|(point, x)| AsmHistoricalPoint {
                        point,
                        position: Point3::new(x, shift, 5.0),
                    })
                    .to_vec()
                    .into();
                topology.edge_samples = vec![AsmHistoricalEdgeSample::compact(
                    100,
                    Point3::new(2.5, shift, 5.0),
                    None,
                )]
                .into();
                topology.edge_curves = vec![AsmHistoricalOptionalCarrierBinding {
                    entity: 100,
                    carrier: Some(60),
                }]
                .into();
                topology.curve_axes = vec![AsmHistoricalCurveAxis {
                    curve: 60,
                    origin: Point3::new(0.0, shift, 5.0),
                    direction: Vector3::new(1.0, 0.0, 0.0),
                }]
                .into();
            });
            history
        };
        let body = body_state_with_inserted("f3d:Breps/BREP.body.smbh:asm-history#0", 5, vec![1]);
        let copy = body_state_with_inserted("f3d:Breps/BREP.copy.smbh:asm-history#0", 9, vec![1]);
        let line = |end: f64| {
            SketchCurveGeometry::line(
                Point3::new(end, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .ok()
        };
        let all = [BODY_SCOPE, COPY_SCOPE, SKETCH];
        let on_body = |assumed| Some(("body.smbh".to_owned(), 5, assumed));

        let histories = [with_edge(body.clone(), 0.0), with_edge(copy.clone(), 2.0)];
        assert_eq!(
            projected_edge_source_with(1, &all, &histories, line(4.0).as_ref()),
            on_body(false)
        );
        assert_eq!(
            projected_edge_source_with(1, &all, &histories, line(6.0).as_ref()),
            on_body(true)
        );
        let histories = [with_edge(body, 2.0), with_edge(copy, 0.0)];
        assert_eq!(
            projected_edge_source_with(1, &all, &histories, line(4.0).as_ref()),
            on_body(true)
        );
    }

    fn body_state_with_inserted(history_id: &str, state_id: i64, inserted: Vec<i64>) -> AsmHistory {
        use cadmpeg_f3d_native::history_records::AsmDeltaState;
        let make_topo = |bodies: Vec<i64>| {
            let mut topology = box_corner_topology();
            topology.bodies = bodies.into();
            topology.faces.sort_unstable();
            topology.face_loops.sort_by_key(|row| row.owner_ref);
            topology
                .persistent_subentity_tags
                .sort_by_key(|row| row.entity_ref);
            topology
        };
        let make_state = |sid: i64, next_ref: Option<i64>| AsmDeltaState {
            id: format!("{history_id}:state#{sid}"),
            parent: history_id.to_owned(),
            byte_offset: 0,
            state_id: sid,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref,
            node_index: sid,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        };
        let prev_id = state_id - 1;
        crate::test_support::history::history(
            history_id.to_owned(),
            0,
            None,
            false,
            vec![
                (
                    make_state(state_id, Some(prev_id)),
                    Some(make_topo(inserted)),
                    Vec::new(),
                ),
                (
                    make_state(prev_id, None),
                    Some(make_topo(Vec::new())),
                    Vec::new(),
                ),
            ],
        )
    }

    #[test]
    fn body_slot_in_state_requires_single_live_inserted_body_and_matching_history() {
        let history = body_state_with_inserted("h_a", 5, vec![1]);
        let mut live_topology = box_corner_topology();
        live_topology.bodies = vec![1].into();
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &history, &live_topology),
            Some(1)
        );
        assert_eq!(
            resolve_body_slot_in_state(Some("h_b"), 5, &history, &live_topology),
            None
        );
        let mut dead_topology = box_corner_topology();
        dead_topology.bodies = vec![2].into();
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &history, &dead_topology),
            None
        );
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 99, &history, &live_topology),
            None
        );
        let multi = body_state_with_inserted("h_a", 5, vec![1, 2]);
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &multi, &live_topology),
            None
        );
    }

    #[test]
    fn visit_histories_with_topology_ctx_matches_serial_and_commits_refusals() {
        let h_a = body_state_with_inserted("h_a", 1, vec![10]);
        let h_b = body_state_with_inserted("h_b", 2, vec![20]);
        let h_c = body_state_with_inserted("h_c", 3, vec![30]);
        let histories = vec![h_a, h_b, h_c];
        let jobs = vec![(0, 0, 100usize), (1, 0, 101usize), (2, 0, 102usize)];

        let run = |ctx: &DecodeContext<'_>, parallel: bool| {
            let batches = crate::history::binding_histories::visit_histories_with_topology_ctx(
                ctx,
                &histories,
                jobs.clone(),
                parallel,
                |local_ctx,
                 _all,
                 h,
                 s,
                 topology,
                 group,
                 out: &mut Vec<(usize, usize, usize, usize)>| {
                    for &&tag in group {
                        drop(local_ctx.enter_nested("derivation ctx parity"));
                        out.push((tag, h, s, topology.bodies.len()));
                    }
                },
            );
            let mut flat: Vec<_> = batches.into_iter().flatten().collect();
            flat.sort_unstable();
            flat
        };

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx_par, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let (ctx_ser, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let par = run(&ctx_par, true);
        let ser = run(&ctx_ser, false);
        assert_eq!(par, ser);
        assert_eq!(par.len(), 3);

        let mut tight = cadmpeg_core::decode::DecodePolicy::service();
        tight.limits.max_recursion_depth = 0;
        let (ctx_tight, _) = DecodeContext::from_root_bytes(&[], &arena, &tight).unwrap();
        let fallback = run(&ctx_tight, true);
        assert_eq!(fallback, ser);
    }
}

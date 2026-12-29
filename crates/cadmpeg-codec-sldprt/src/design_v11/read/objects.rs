// SPDX-License-Identifier: Apache-2.0
//! What the lane objects of a part's features store, by history record.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;

use super::super::Witnessed;
use crate::classification::FeatureClass;
use crate::design_read::nodes::Node;
use crate::records::classify;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::axes::{revolution_inputs, RevolutionInputs};
use crate::resolved_features::component_paths::adjacent_extrusion_profiles;
use crate::resolved_features::curves::{lane_sketch_plane_frames, SketchPlaneFrame};
use crate::resolved_features::direct_edits::{move_body_translations, move_face_directions};
use crate::resolved_features::drafts::{draft_operands_of, DraftOperands};
use crate::resolved_features::holes::{self, HolePositionSketches};
use crate::resolved_features::lofts::{self, LoftOperands};
use crate::resolved_features::operations::{
    extrusion_form_11_cut, extrusion_lane_operation_of, extrusion_operation_of,
    revolution_operation_of, split_line_projections, sweep_joins,
};
use crate::resolved_features::patterns::{pattern_operands, PatternOperands};
use crate::resolved_features::scalars::named_lanes;
use crate::resolved_features::stream_votes::StreamVotes;
use crate::resolved_features::sweeps::{self, SweepOperands};
use crate::resolved_features::terminations::{
    combine_selections, extrusion_end_specs, sweep_reference_paths, CombineSelection, EndSpec,
    SweepReferencePath,
};
use crate::sole::unanimous;

pub(in crate::design_v11) struct Objects<'a> {
    pub(in crate::design_v11) hole_bodies: HashMap<String, Vec<u32>>,
    pub(in crate::design_v11) hole_makers: HashMap<String, Vec<String>>,
    pub(in crate::design_v11) hole_targets:
        HashMap<String, Vec<crate::carchive::reader::WalkedEntity>>,
    pub(in crate::design_v11) body_moves: BTreeMap<String, [Length; 3]>,
    pub(in crate::design_v11) combines: HashMap<String, CombineSelection>,
    pub(in crate::design_v11) drafts: HashMap<String, DraftOperands>,
    pub(in crate::design_v11) face_moves: BTreeMap<String, UnitVector3>,
    pub(in crate::design_v11) hole_positions: HashMap<String, &'a Feature>,
    pub(in crate::design_v11) hole_profiles: HashMap<String, &'a Feature>,
    pub(in crate::design_v11) plane_frames: HashMap<String, HashMap<u32, SketchPlaneFrame>>,
    pub(in crate::design_v11) helix_fits: HashMap<String, crate::resolved_features::helix::Fit>,
    pub(in crate::design_v11) patterns: HashMap<String, PatternOperands<'a>>,
    pub(in crate::design_v11) end_specs: HashMap<String, EndSpec>,
    pub(in crate::design_v11) operations: HashMap<String, BooleanOp>,
    pub(in crate::design_v11) lane_operations: HashMap<String, BooleanOp>,
    pub(in crate::design_v11) assumed_operations: HashSet<String>,
    pub(in crate::design_v11) form_11_cuts: HashSet<String>,
    pub(in crate::design_v11) held: HashSet<String>,
    pub(in crate::design_v11) unread: HashSet<String>,
    pub(in crate::design_v11) profiles: HashMap<&'a str, &'a str>,
    pub(in crate::design_v11) revolutions: RevolutionInputs<'a>,
    pub(in crate::design_v11) witnessed: Witnessed<'a>,
    pub(in crate::design_v11) split_lines: HashMap<String, Option<String>>,
    pub(in crate::design_v11) sweeps: HashMap<String, SweepOperands>,
    pub(in crate::design_v11) lofts: HashMap<String, LoftOperands>,
    pub(in crate::design_v11) sweep_paths: HashMap<String, SweepReferencePath>,
    pub(in crate::design_v11) joined_sweeps: HashSet<String>,
}

impl<'a> Objects<'a> {
    /// `nodes` place the planes that the lanes name, and `part_version` is
    /// the part's version (`sldprt.md` §8.2).
    pub(in crate::design_v11) fn read(
        ctx: &DecodeContext<'_>,
        nodes: &[Node],
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        (form_padding, part_version): (Option<usize>, Option<u32>),
        witnessed: Witnessed<'a>,
        votes: &mut StreamVotes,
    ) -> Result<Self, CodecError> {
        let lane_names = named_lanes(lanes);
        let positions = HolePositionSketches::new(histories, lanes);
        let mut hole_positions = HashMap::new();
        let mut hole_profiles = HashMap::new();
        for history in histories {
            for (hole, profile) in holes::hole_profiles(history, lanes) {
                hole_profiles.insert(history.features[hole].id.clone(), profile);
            }
        }
        let mut sweeps = HashMap::new();
        let mut joined_sweeps = HashSet::new();
        let mut loft_operands = HashMap::new();
        let mut operations = HashMap::new();
        let mut lane_operations = HashMap::new();
        let mut assumed_operations = HashSet::new();
        let mut form_11_cuts = HashSet::new();
        let mut held = HashSet::new();
        for (history, record) in histories
            .iter()
            .flat_map(|history| history.features.iter().map(move |record| (history, record)))
        {
            let form_11 = classify(record) == Some(FeatureClass::Extrude)
                && extrusion_form_11_cut(record, &lane_names, form_padding);
            if form_11 {
                form_11_cuts.insert(record.id.clone());
            }
            let operation = match classify(record) {
                Some(FeatureClass::Extrude) => {
                    extrusion_operation_of(record, &history.features, &lane_names, form_padding)
                }
                Some(FeatureClass::Revolve) => {
                    revolution_operation_of(record, &lane_names, form_padding)
                }
                _ => None,
            };
            let operation = operation.or(form_11.then_some(BooleanOp::Cut));
            operations.extend(operation.map(|operation| (record.id.clone(), operation)));
            if classify(record) == Some(FeatureClass::Extrude) {
                if let Some((operation, assumed)) = extrusion_lane_operation_of(
                    record,
                    &history.features,
                    &lane_names,
                    form_padding,
                ) {
                    lane_operations.insert(record.id.clone(), operation);
                    if assumed {
                        assumed_operations.insert(record.id.clone());
                    }
                }
            }
            if lane_names
                .iter()
                .any(|(_, names)| names.of(record).is_some())
            {
                held.insert(record.id.clone());
            }
            if classify(record) == Some(FeatureClass::Hole) {
                let position = positions.of(record);
                hole_positions.extend(position.map(|position| (record.id.clone(), position)));
            }
            if classify(record) == Some(FeatureClass::Loft) {
                let operands = lofts::operands(record, histories, lanes);
                loft_operands.extend(operands.map(|operands| (record.id.clone(), operands)));
            }
            if classify(record) == Some(FeatureClass::Sweep) {
                let operands = sweeps::operands(record, histories, lanes, votes);
                sweeps.extend(operands.map(|operands| (record.id.clone(), operands)));
                if sweep_joins(record, &lane_names, form_padding) {
                    joined_sweeps.insert(record.id.clone());
                }
            }
        }
        let plane_frames = lane_names
            .iter()
            .filter(|(_, names)| {
                hole_positions
                    .values()
                    .any(|sketch| names.of(sketch).is_some())
            })
            .map(|(lane, _)| {
                let frames = lane_sketch_plane_frames(nodes, histories, lane);
                (lane.id.clone(), frames)
            })
            .collect();
        let mut hole_bodies = HashMap::new();
        let mut hole_makers = HashMap::new();
        let mut hole_targets = HashMap::new();
        for record in histories.iter().flat_map(|history| &history.features) {
            if classify(record) != Some(FeatureClass::Hole) {
                continue;
            }
            let Some(object) = record.source_value() else {
                continue;
            };
            let holders = || {
                let held = lane_names
                    .iter()
                    .filter(|(_, names)| names.of(record).is_some());
                held.map(|(lane, _)| *lane)
            };
            let exact = witnessed.exact_profiles;
            let targets = holders().map(|lane| exact.hole_target(&lane.id, object));
            if let Some(Some(bodies)) = unanimous(targets) {
                let bodies = bodies.into_iter().cloned().collect::<Vec<_>>();
                hole_targets.insert(record.id.clone(), bodies);
            }
            let scopes = holders().map(|lane| exact.hole_scope(&lane.id, object));
            if let Some(Some(ids)) = unanimous(scopes) {
                hole_bodies.insert(record.id.clone(), ids.to_vec());
                let makers = holders().map(|lane| makers(histories, lane, exact, ids));
                if let Some(Some(makers)) = unanimous(makers) {
                    hole_makers.insert(record.id.clone(), makers);
                }
            }
        }
        let mut revolutions = revolution_inputs(histories, lanes, part_version);
        revolutions.add_walked_axes(histories, lanes, witnessed.exact_profiles);
        Ok(Self {
            hole_bodies,
            hole_makers,
            hole_targets,
            body_moves: move_body_translations(histories, lanes),
            combines: combine_selections(histories, lanes).0,
            drafts: draft_operands_of(histories, lanes),
            face_moves: move_face_directions(histories, lanes, part_version),
            hole_positions,
            hole_profiles,
            plane_frames,
            helix_fits: crate::resolved_features::helix::fitted(ctx, histories, lanes)?,
            patterns: pattern_operands(nodes, histories, lanes, part_version, votes)?,
            end_specs: extrusion_end_specs(
                histories,
                lanes,
                &crate::design_read::WalkedStartTags::of(witnessed.exact_profiles),
            ),
            operations,
            lane_operations,
            assumed_operations,
            form_11_cuts,
            held,
            unread: HashSet::new(),
            profiles: adjacent_extrusion_profiles(histories, lanes),
            revolutions,
            witnessed,
            split_lines: split_line_projections(histories, lanes),
            sweeps,
            lofts: loft_operands,
            sweep_paths: sweep_reference_paths(histories, lanes),
            joined_sweeps,
        })
    }

    pub(in crate::design_v11) fn inherit(&mut self, base: &Self) {
        for (record, base) in &base.body_moves {
            self.body_moves.entry(record.clone()).or_insert(*base);
        }
        for (record, base) in &base.face_moves {
            self.face_moves.entry(record.clone()).or_insert(*base);
        }
        for (record, base) in &base.drafts {
            self.drafts
                .entry(record.clone())
                .or_insert_with(|| base.clone());
        }
        for (record, base) in &base.end_specs {
            match self.end_specs.get_mut(record) {
                Some(own) => {
                    if own.inherit(base) {
                        self.unread.insert(record.clone());
                    }
                }
                None => {
                    self.end_specs.insert(record.clone(), base.clone());
                }
            }
        }
        let base_form_11_cuts = &base.form_11_cuts;
        for (record, base) in &base.operations {
            if self.operations.contains_key(record) {
                continue;
            }
            if self.held.contains(record) {
                self.unread.insert(record.clone());
            }
            if base_form_11_cuts.contains(record) {
                self.form_11_cuts.insert(record.clone());
            }
            self.operations.insert(record.clone(), base.clone());
        }
        for (record, base) in &base.profiles {
            self.profiles.entry(record).or_insert(base);
        }
        for (record, base) in &base.sweeps {
            let own = self.sweeps.entry(record.clone());
            own.and_modify(|own| own.inherit(base))
                .or_insert_with(|| base.clone());
        }
        for (record, base) in &base.revolutions.inputs {
            let own = self.revolutions.inputs.entry(record.clone());
            own.and_modify(|own| own.inherit(base))
                .or_insert_with(|| base.clone());
        }
    }

    pub(in crate::design_v11) fn restate(&mut self, other: &Self) {
        self.body_moves.clone_from(&other.body_moves);
        self.face_moves.clone_from(&other.face_moves);
        self.drafts.clone_from(&other.drafts);
        self.end_specs.clone_from(&other.end_specs);
        self.operations.clone_from(&other.operations);
        self.form_11_cuts.clone_from(&other.form_11_cuts);
        self.lane_operations.clone_from(&other.lane_operations);
        self.assumed_operations
            .clone_from(&other.assumed_operations);
        self.profiles.clone_from(&other.profiles);
        self.combines.clone_from(&other.combines);
        let inputs = &mut self.revolutions.inputs;
        inputs.clone_from(&other.revolutions.inputs);
    }
}

fn makers(
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    exact: &crate::resolved_features::profiles::ExactProfiles,
    ids: &[u32],
) -> Option<Vec<String>> {
    let maker = |id: &u32| {
        let name = exact.maker_of(&lane.id, *id)?;
        let mut records = histories.iter().flat_map(|history| &history.features);
        let record = records.find(|record| record.name == name)?;
        let sole = records.all(|record| record.name != name);
        sole.then(|| record.id.clone())
    };
    ids.iter().map(maker).collect()
}

#[cfg(test)]
mod tests {
    use super::Objects;
    use crate::resolved_features::axes::RevolutionInputs;
    use cadmpeg_ir::scalar::Length;

    fn empty_objects<'a>(
        exact_profiles: &'a crate::resolved_features::profiles::ExactProfiles,
        patterns: &'a crate::resolved_features::walked_patterns::WalkedPatterns,
    ) -> Objects<'a> {
        use std::collections::{BTreeMap, HashMap, HashSet};
        Objects {
            hole_bodies: HashMap::default(),
            hole_makers: HashMap::default(),
            hole_targets: HashMap::default(),
            body_moves: BTreeMap::default(),
            combines: HashMap::default(),
            drafts: HashMap::default(),
            face_moves: BTreeMap::default(),
            hole_positions: HashMap::default(),
            hole_profiles: HashMap::default(),
            plane_frames: HashMap::default(),
            helix_fits: HashMap::default(),
            patterns: HashMap::default(),
            end_specs: HashMap::default(),
            operations: HashMap::default(),
            lane_operations: HashMap::default(),
            assumed_operations: HashSet::default(),
            form_11_cuts: HashSet::default(),
            held: HashSet::default(),
            unread: HashSet::default(),
            profiles: HashMap::default(),
            revolutions: RevolutionInputs {
                sources: HashMap::default(),
                inputs: HashMap::default(),
            },
            witnessed: crate::design_v11::Witnessed {
                patterns,
                exact_profiles,
            },
            split_lines: HashMap::default(),
            sweeps: HashMap::default(),
            lofts: HashMap::default(),
            sweep_paths: HashMap::default(),
            joined_sweeps: HashSet::default(),
        }
    }

    #[test]
    fn restate_copies_body_moves_face_moves_and_drafts_from_active_configuration() {
        let exact = crate::resolved_features::profiles::ExactProfiles::default();
        let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
        let mut base = empty_objects(&exact, &patterns);
        let mut active = empty_objects(&exact, &patterns);
        let one_mm = [
            Length::new(1.0).unwrap(),
            Length::new(0.0).unwrap(),
            Length::new(0.0).unwrap(),
        ];
        active.body_moves.insert("move-1".to_owned(), one_mm);
        active
            .face_moves
            .insert("face-1".to_owned(), cadmpeg_ir::scalar::UnitVector3::Z_AXIS);
        active.drafts.insert(
            "draft-1".to_owned(),
            crate::resolved_features::drafts::DraftOperands {
                anchor: None,
                faces: Vec::new(),
                pull_direction: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
                roles_assumed: false,
            },
        );
        base.restate(&active);
        assert_eq!(base.body_moves.get("move-1"), Some(&one_mm));
        assert!(base.face_moves.contains_key("face-1"));
        assert!(base.drafts.contains_key("draft-1"));
    }
}

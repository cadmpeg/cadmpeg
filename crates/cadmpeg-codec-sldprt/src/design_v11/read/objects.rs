// SPDX-License-Identifier: Apache-2.0
//! What the lane objects of a part's features store, by history record.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;

use super::super::Witnessed;
use crate::carchive::reader::SweepTwist;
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
    /// The slot of the active configuration, for the votes of later readings.
    pub(in crate::design_v11) active_slot: Option<usize>,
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
    /// What the lanes of all configurations state together, after `inherit`.
    pub(in crate::design_v11) sweep_twists: HashMap<String, SweepTwist>,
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
        (form_padding, part_version, length_unit): (
            Option<usize>,
            Option<u32>,
            Option<cadmpeg_ir::design::units::UnitSymbol>,
        ),
        witnessed: Witnessed<'a>,
        votes: &mut StreamVotes,
    ) -> Result<Self, CodecError> {
        let lane_names = named_lanes(lanes);
        let positions = HolePositionSketches::new(histories, lanes);
        let mut hole_positions = HashMap::new();
        let mut hole_profiles = HashMap::new();
        for history in histories {
            for (hole, profile) in holes::hole_profiles(history, lanes, votes) {
                hole_profiles.insert(history.features[hole].id.clone(), profile);
            }
        }
        let mut sweeps = HashMap::new();
        let mut sweep_twists = HashMap::new();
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
                && extrusion_form_11_cut(record, &lane_names, form_padding, votes);
            if form_11 {
                form_11_cuts.insert(record.id.clone());
            }
            let operation = match classify(record) {
                Some(FeatureClass::Extrude) => extrusion_operation_of(
                    record,
                    &history.features,
                    &lane_names,
                    form_padding,
                    votes,
                ),
                Some(FeatureClass::Revolve) => {
                    revolution_operation_of(record, &lane_names, form_padding, votes)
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
                    votes,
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
                let position = positions.of(record, votes);
                hole_positions.extend(position.map(|position| (record.id.clone(), position)));
            }
            if classify(record) == Some(FeatureClass::Loft) {
                let operands = lofts::operands(record, histories, lanes, votes);
                loft_operands.extend(operands.map(|operands| (record.id.clone(), operands)));
            }
            if classify(record) == Some(FeatureClass::Sweep) {
                let operands = sweeps::operands(record, histories, lanes, votes);
                sweeps.extend(operands.map(|operands| (record.id.clone(), operands)));
                let twist = sweeps::twist(record, histories, lanes, witnessed.exact_profiles);
                sweep_twists.extend(twist.map(|twist| (record.id.clone(), twist)));
                if sweep_joins(record, &lane_names, form_padding, votes) {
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
            let targets = holders().map(|lane| (lane, exact.hole_target(&lane.id, object)));
            if let Some(bodies) = votes.decided(&targets.collect::<Vec<_>>()) {
                let bodies = bodies.iter().copied().cloned().collect::<Vec<_>>();
                hole_targets.insert(record.id.clone(), bodies);
            }
            let scopes = holders().map(|lane| (lane, exact.hole_scope(&lane.id, object)));
            if let Some(&ids) = votes.decided(&scopes.collect::<Vec<_>>()) {
                hole_bodies.insert(record.id.clone(), ids.to_vec());
                let made = holders().map(|lane| (lane, makers(histories, lane, exact, ids)));
                if let Some(makers) = votes.decided(&made.collect::<Vec<_>>()) {
                    hole_makers.insert(record.id.clone(), makers.clone());
                }
            }
        }
        let mut revolutions = revolution_inputs(histories, lanes, part_version, votes);
        revolutions.add_walked_axes(histories, lanes, witnessed.exact_profiles, votes);
        Ok(Self {
            active_slot: votes.active(),
            hole_bodies,
            hole_makers,
            hole_targets,
            body_moves: move_body_translations(histories, lanes, votes),
            combines: combine_selections(histories, lanes, votes).0,
            drafts: draft_operands_of(histories, lanes, votes),
            face_moves: move_face_directions(histories, lanes, part_version, votes),
            hole_positions,
            hole_profiles,
            // One part has one active slot.
            active_slot: _,
            plane_frames,
            helix_fits: crate::resolved_features::helix::fitted(ctx, histories, lanes, votes)?,
            patterns: pattern_operands(nodes, histories, lanes, part_version, votes)?,
            end_specs: extrusion_end_specs(
                histories,
                lanes,
                &crate::design_read::WalkedStartTags::of(witnessed.exact_profiles)
                    .with_face_planes(ctx, lanes)?,
                length_unit,
                votes,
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
            split_lines: split_line_projections(histories, lanes, votes),
            sweeps,
            sweep_twists,
            lofts: loft_operands,
            sweep_paths: sweep_reference_paths(histories, lanes, votes),
            joined_sweeps,
        })
    }

    pub(in crate::design_v11) fn inherit(&mut self, base: &Self) {
        let held = &self.held;
        fill_absent(&mut self.hole_bodies, &base.hole_bodies, held);
        fill_absent(&mut self.hole_makers, &base.hole_makers, held);
        fill_absent(&mut self.hole_targets, &base.hole_targets, held);
        fill_absent(&mut self.hole_positions, &base.hole_positions, held);
        fill_absent(&mut self.hole_profiles, &base.hole_profiles, held);
        fill_absent(&mut self.plane_frames, &base.plane_frames, held);
        fill_absent(&mut self.helix_fits, &base.helix_fits, held);
        fill_absent(&mut self.patterns, &base.patterns, held);
        fill_absent(&mut self.split_lines, &base.split_lines, held);
        fill_absent(&mut self.lofts, &base.lofts, held);
        fill_absent(&mut self.sweep_paths, &base.sweep_paths, held);
        fill_absent(&mut self.drafts, &base.drafts, held);
        let absent = |record: &String| !held.contains(record);
        let joined = base.joined_sweeps.iter().filter(|record| absent(record));
        self.joined_sweeps.extend(joined.cloned());
        for (record, base) in base.body_moves.iter().filter(|(record, _)| absent(record)) {
            self.body_moves.entry(record.clone()).or_insert(*base);
        }
        for (record, base) in base.face_moves.iter().filter(|(record, _)| absent(record)) {
            self.face_moves.entry(record.clone()).or_insert(*base);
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
        self.sweep_twists.clone_from(&base.sweep_twists);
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
        // Destructure completely so adding a field forces an explicit choice here.
        let Self {
            hole_bodies,
            hole_makers,
            hole_targets,
            body_moves,
            combines,
            drafts,
            face_moves,
            hole_positions,
            hole_profiles,
            // One part has one active slot.
            active_slot: _,
            plane_frames,
            helix_fits,
            patterns,
            end_specs,
            operations,
            lane_operations,
            assumed_operations,
            form_11_cuts,
            // Cross-lane union of features present in any lane; used by `inherit`.
            held: _,
            // Per-configuration conflicts populated by `inherit` (read at `typed.rs:319`).
            unread: _,
            profiles,
            revolutions:
                RevolutionInputs {
                    // Cross-lane unique profile-feature-to-object-id map (`axes.rs:580-614`).
                    sources: _,
                    inputs,
                },
            // Shared immutable references, identical across base and every configuration.
            witnessed: _,
            split_lines,
            sweeps,
            sweep_twists,
            lofts,
            sweep_paths,
            joined_sweeps,
        } = other;
        self.hole_bodies.clone_from(hole_bodies);
        self.hole_makers.clone_from(hole_makers);
        self.hole_targets.clone_from(hole_targets);
        self.body_moves.clone_from(body_moves);
        self.combines.clone_from(combines);
        self.drafts.clone_from(drafts);
        self.face_moves.clone_from(face_moves);
        self.hole_positions.clone_from(hole_positions);
        self.hole_profiles.clone_from(hole_profiles);
        self.plane_frames.clone_from(plane_frames);
        self.helix_fits.clone_from(helix_fits);
        self.patterns.clone_from(patterns);
        self.end_specs.clone_from(end_specs);
        self.operations.clone_from(operations);
        self.lane_operations.clone_from(lane_operations);
        self.assumed_operations.clone_from(assumed_operations);
        self.form_11_cuts.clone_from(form_11_cuts);
        self.profiles.clone_from(profiles);
        self.revolutions.inputs.clone_from(inputs);
        self.split_lines.clone_from(split_lines);
        self.sweeps.clone_from(sweeps);
        self.sweep_twists.clone_from(sweep_twists);
        self.lofts.clone_from(lofts);
        self.sweep_paths.clone_from(sweep_paths);
        self.joined_sweeps.clone_from(joined_sweeps);
    }
}

/// Takes what `base` holds for the records that the lanes of `own` do not hold:
/// a record that they hold without a value has none.
fn fill_absent<V: Clone>(
    own: &mut HashMap<String, V>,
    base: &HashMap<String, V>,
    held: &HashSet<String>,
) {
    for (record, value) in base {
        if !held.contains(record) {
            own.entry(record.clone()).or_insert_with(|| value.clone());
        }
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
            active_slot: None,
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
            sweep_twists: HashMap::default(),
            lofts: HashMap::default(),
            sweep_paths: HashMap::default(),
            joined_sweeps: HashSet::default(),
        }
    }

    #[test]
    fn inherit_leaves_a_record_that_the_configuration_holds_without_a_value() {
        let exact = crate::resolved_features::profiles::ExactProfiles::default();
        let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
        let mut base = empty_objects(&exact, &patterns);
        let one_mm = [
            Length::new(1.0).unwrap(),
            Length::new(0.0).unwrap(),
            Length::new(0.0).unwrap(),
        ];
        for record in ["held", "absent"] {
            base.hole_bodies.insert(record.to_owned(), vec![7]);
            base.body_moves.insert(record.to_owned(), one_mm);
            base.face_moves
                .insert(record.to_owned(), cadmpeg_ir::scalar::UnitVector3::Z_AXIS);
            base.joined_sweeps.insert(record.to_owned());
        }
        let mut own = empty_objects(&exact, &patterns);
        own.held.insert("held".to_owned());
        own.inherit(&base);
        assert_eq!(own.hole_bodies.keys().collect::<Vec<_>>(), ["absent"]);
        assert_eq!(own.body_moves.keys().collect::<Vec<_>>(), ["absent"]);
        assert_eq!(own.face_moves.keys().collect::<Vec<_>>(), ["absent"]);
        assert_eq!(own.joined_sweeps.iter().collect::<Vec<_>>(), ["absent"]);
    }

    /// The base reads the lanes of all configurations, so its conflict is that of each of them.
    #[test]
    fn inherit_takes_the_twist_that_all_configurations_state() {
        use crate::carchive::reader::SweepTwist;
        use cadmpeg_ir::scalar::Angle;

        let exact = crate::resolved_features::profiles::ExactProfiles::default();
        let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
        let own_twist = SweepTwist::Angle(Angle::QUARTER_TURN);
        for all in [own_twist, SweepTwist::Conflicting] {
            let mut base = empty_objects(&exact, &patterns);
            base.sweep_twists.insert("sweep".to_owned(), all);
            let mut own = empty_objects(&exact, &patterns);
            own.sweep_twists.insert("sweep".to_owned(), own_twist);
            own.inherit(&base);
            assert_eq!(own.sweep_twists.get("sweep"), Some(&all));
            base.restate(&own);
            assert_eq!(base.sweep_twists.get("sweep"), Some(&all));
        }
    }

    #[test]
    fn restate_copies_body_moves_face_moves_and_drafts_from_active_configuration() {
        let exact = crate::resolved_features::profiles::ExactProfiles::default();
        let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
        let hole_feature = crate::test_support::records::history_feature(
            "hole-1",
            "Hole1",
            "HoleWzd",
            Some("moHoleFeature_c"),
        );
        let mut base = empty_objects(&exact, &patterns);
        base.held.insert("base-only".to_owned());
        base.unread.insert("base-unread".to_owned());
        base.revolutions.sources.insert("rev-1", 42);
        let mut active = empty_objects(&exact, &patterns);
        let one_mm = [
            Length::new(1.0).unwrap(),
            Length::new(0.0).unwrap(),
            Length::new(0.0).unwrap(),
        ];
        active.hole_bodies.insert("hole-1".to_owned(), vec![7]);
        active
            .hole_makers
            .insert("hole-1".to_owned(), vec!["boss-1".to_owned()]);
        active.hole_targets.insert("hole-1".to_owned(), Vec::new());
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
        active
            .hole_positions
            .insert("hole-1".to_owned(), &hole_feature);
        active
            .hole_profiles
            .insert("hole-1".to_owned(), &hole_feature);
        active
            .plane_frames
            .insert("lane-0".to_owned(), std::collections::HashMap::new());
        active.patterns.insert(
            "pat-1".to_owned(),
            crate::resolved_features::patterns::PatternOperands::default(),
        );
        active.operations.insert(
            "op-1".to_owned(),
            cadmpeg_ir::design::options::BooleanOp::Join,
        );
        active.lane_operations.insert(
            "op-1".to_owned(),
            cadmpeg_ir::design::options::BooleanOp::Cut,
        );
        active.assumed_operations.insert("op-1".to_owned());
        active.form_11_cuts.insert("cut-1".to_owned());
        active.profiles.insert("ext-1", "sk-1");
        active
            .split_lines
            .insert("spl-1".to_owned(), Some("dir-1".to_owned()));
        active.joined_sweeps.insert("sw-1".to_owned());
        active.held.insert("active-only".to_owned());
        active.unread.insert("active-unread".to_owned());
        active.revolutions.sources.insert("rev-1", 99);
        base.restate(&active);
        assert_eq!(base.hole_bodies.get("hole-1"), Some(&vec![7]));
        assert_eq!(
            base.hole_makers.get("hole-1"),
            Some(&vec!["boss-1".to_owned()])
        );
        assert!(base.hole_targets.contains_key("hole-1"));
        assert_eq!(base.body_moves.get("move-1"), Some(&one_mm));
        assert!(base.face_moves.contains_key("face-1"));
        assert!(base.drafts.contains_key("draft-1"));
        assert!(base.hole_positions.contains_key("hole-1"));
        assert!(base.hole_profiles.contains_key("hole-1"));
        assert!(base.plane_frames.contains_key("lane-0"));
        assert!(base.patterns.contains_key("pat-1"));
        assert_eq!(
            base.operations.get("op-1"),
            Some(&cadmpeg_ir::design::options::BooleanOp::Join)
        );
        assert_eq!(
            base.lane_operations.get("op-1"),
            Some(&cadmpeg_ir::design::options::BooleanOp::Cut)
        );
        assert!(base.assumed_operations.contains("op-1"));
        assert!(base.form_11_cuts.contains("cut-1"));
        assert_eq!(base.profiles.get("ext-1"), Some(&"sk-1"));
        assert_eq!(
            base.split_lines.get("spl-1"),
            Some(&Some("dir-1".to_owned()))
        );
        assert!(base.joined_sweeps.contains("sw-1"));
        // Cross-lane / per-config-only fields stay untouched by restate.
        assert!(base.held.contains("base-only"));
        assert!(!base.held.contains("active-only"));
        assert!(base.unread.contains("base-unread"));
        assert!(!base.unread.contains("active-unread"));
        assert_eq!(base.revolutions.sources.get("rev-1"), Some(&42));
    }
}

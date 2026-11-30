// SPDX-License-Identifier: Apache-2.0
//! What the lane objects of a part's features store, by history record.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::scalar::Length;

use crate::classification::{classify, FeatureClass};
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::direct_edits::{move_body_translations, move_face_directions};
use crate::resolved_features::drafts::{draft_operands_of, DraftOperands};
use crate::resolved_features::operations::{split_line_projections, sweep_joins};
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::resolved_features::sweeps::{self, SweepOperands};
use crate::resolved_features::terminations::{combine_selections, CombineSelection};

pub(in crate::design_v11) struct Objects {
    /// The translation of each body move.
    pub(in crate::design_v11) body_moves: BTreeMap<String, [Length; 3]>,
    pub(in crate::design_v11) combines: HashMap<String, CombineSelection>,
    pub(in crate::design_v11) drafts: HashMap<String, DraftOperands>,
    /// The direction of each face move.
    pub(in crate::design_v11) face_moves: BTreeMap<String, FeatureDirection3>,
    /// The split lines that project a sketch, each with the record of that
    /// sketch where one is established.
    pub(in crate::design_v11) split_lines: HashMap<String, Option<String>>,
    pub(in crate::design_v11) sweeps: HashMap<String, SweepOperands>,
    /// The sweeps whose lanes state that they join.
    pub(in crate::design_v11) joined_sweeps: HashSet<String>,
}

impl Objects {
    pub(super) fn read(
        histories: &[FeatureHistory],
        lanes: &[FeatureInputLane],
        form_padding: Option<usize>,
    ) -> Result<Self, CodecError> {
        let lane_names = lanes
            .iter()
            .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
            .collect::<Vec<_>>();
        let mut sweeps = HashMap::new();
        let mut joined_sweeps = HashSet::new();
        for record in histories.iter().flat_map(|history| &history.features) {
            if classify(record) == Some(FeatureClass::Sweep) {
                let operands = sweeps::operands(record, histories, lanes);
                sweeps.extend(operands.map(|operands| (record.id.clone(), operands)));
                if sweep_joins(record, &lane_names, form_padding) {
                    joined_sweeps.insert(record.id.clone());
                }
            }
        }
        Ok(Self {
            body_moves: move_body_translations(histories, lanes),
            combines: combine_selections(histories, lanes).0,
            drafts: draft_operands_of(histories, lanes)?,
            face_moves: move_face_directions(histories, lanes),
            split_lines: split_line_projections(histories, lanes),
            sweeps,
            joined_sweeps,
        })
    }
}

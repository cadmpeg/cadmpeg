// SPDX-License-Identifier: Apache-2.0
//! What the stages of a decode share: the opened package with its root
//! document and product graph, and the model that the stages write into.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::appearance::AppearanceCache;
use crate::container::{self, RepPayloadKind};
use crate::materials::{MaterialCatalog, MaterialStats};
use crate::xml::ModelInventory;
use crate::xml_util::increment_u64;

// resource-cap: MAX_PROBED_REP_MEMBERS = 4
const MAX_PROBED_REP_MEMBERS: usize = 256;

/// The source of one decode.
pub(crate) struct Package<'p, 'a> {
    /// The archive, absent for a standalone XML document.
    pub(crate) snapshot: Option<&'p ArchiveSnapshot<'a>>,
    /// Case-folded member index for `snapshot`.
    pub(crate) member_index: Option<&'p container::MemberIndex>,
    /// The archive member that holds the root document.
    pub(crate) root_member: Option<&'p str>,
    /// What the root document holds; empty when it could not be read.
    pub(crate) inventory: &'p ModelInventory,
    /// Where the references and instances of the root document are in the model.
    pub(crate) graph: &'p ProductGraphMaps,
    /// Member counts of the archive.
    pub(crate) counts: Option<&'p ArchiveMemberCounts>,
}

/// The model under construction.
pub(crate) struct Sink<'s> {
    pub(crate) ir: &'s mut CadIr,
    pub(crate) appearances: &'s mut AppearanceCache,
    pub(crate) losses: &'s mut Vec<LossNote>,
}

#[derive(Debug, Default)]
pub(crate) struct ProductGraphMaps {
    pub(crate) def_index_by_xml_id: BTreeMap<String, usize>,
    pub(crate) occ_index_by_xml_id: BTreeMap<String, usize>,
    pub(crate) root_def_index: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct ArchiveMemberCounts {
    pub(crate) total: u64,
    pub(crate) representations: u64,
    pub(crate) xml_3drep: u64,
    pub(crate) binary_tess_3drep: u64,
    pub(crate) unprobed_3drep: u64,
    pub(crate) cgr: u64,
    pub(crate) catpart: u64,
    pub(crate) catshape: u64,
    pub(crate) catproduct: u64,
    pub(crate) catdrawing: u64,
    pub(crate) catmaterial: u64,
    pub(crate) auxiliary_3dxml: u64,
    pub(crate) images: u64,
}

impl ArchiveMemberCounts {
    pub(crate) fn from_snapshot(
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: &ArchiveSnapshot<'_>,
        probe_payloads: bool,
    ) -> Result<Self, CodecError> {
        let mut counts = Self::default();
        let mut probed: usize = 0;

        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            increment_u64(&mut counts.total);
            let name = &entry.name;
            if container::has_extension(name, "3drep") {
                let mut is_xml_techrep = false;
                if probe_payloads {
                    if probed < MAX_PROBED_REP_MEMBERS {
                        probed = probed.checked_add(1).unwrap_or(probed);
                        match container::probe_rep_payload_kind(ctx, root, entry)? {
                            Some(RepPayloadKind::XmlTessellated) => {
                                increment_u64(&mut counts.xml_3drep);
                            }
                            Some(RepPayloadKind::XmlTechrep) => {
                                is_xml_techrep = true;
                            }
                            Some(
                                RepPayloadKind::BinaryCgr
                                | RepPayloadKind::BinaryUvr
                                | RepPayloadKind::BinaryOpaque,
                            ) => {
                                increment_u64(&mut counts.binary_tess_3drep);
                            }
                            None => {}
                        }
                    } else {
                        increment_u64(&mut counts.unprobed_3drep);
                    }
                }
                if !is_xml_techrep {
                    increment_u64(&mut counts.representations);
                }
            } else if container::has_extension(name, "cgr") {
                increment_u64(&mut counts.representations);
                increment_u64(&mut counts.cgr);
            } else if container::has_extension(name, "catpart") {
                increment_u64(&mut counts.catpart);
            } else if container::has_extension(name, "catshape") {
                increment_u64(&mut counts.catshape);
            } else if container::has_extension(name, "catproduct") {
                increment_u64(&mut counts.catproduct);
            } else if container::has_extension(name, "catdrawing") {
                increment_u64(&mut counts.catdrawing);
            } else if container::has_extension(name, "catmaterial") {
                increment_u64(&mut counts.catmaterial);
            } else if container::has_extension(name, "3dxml") {
                increment_u64(&mut counts.auxiliary_3dxml);
            } else if container::is_image_member(name) && !container::is_preview_image(name) {
                increment_u64(&mut counts.images);
            }
        }
        Ok(counts)
    }

    pub(crate) fn authored_payload_count(&self) -> u64 {
        sum_u64([
            self.catpart,
            self.catshape,
            self.catproduct,
            self.catdrawing,
        ])
    }

    pub(crate) fn binary_3drep_count(&self) -> u64 {
        self.binary_tess_3drep
    }

    pub(crate) fn opaque_tessellation_count(&self) -> u64 {
        sum_u64([self.cgr, self.binary_tess_3drep])
    }
}

/// Adds to a diagnostic counter. A counter that cannot hold the sum keeps its
/// value.
pub(crate) fn add_u64(counter: &mut u64, amount: u64) {
    *counter = counter.checked_add(amount).unwrap_or(*counter);
}

pub(crate) fn sum_u64<const N: usize>(values: [u64; N]) -> u64 {
    values
        .into_iter()
        .fold(0_u64, |acc, value| acc.checked_add(value).unwrap_or(acc))
}

#[derive(Debug, Default)]
pub(crate) struct TessellationStats {
    pub(crate) decoded_rep_decls: u64,
    pub(crate) decoded_rep_members: BTreeSet<String>,
    pub(crate) missing_or_failed_xml_reps: u64,
}

/// What the other stages need from this one.
#[derive(Default)]
pub(crate) struct Meshes {
    pub(crate) catalog: MaterialCatalog,
    pub(crate) materials: MaterialStats,
    pub(crate) representations: TessellationStats,
}

impl Meshes {
    /// Records representation members and declarations decoded by a later stage.
    pub(crate) fn note_decoded(&mut self, members: BTreeSet<String>, declarations: u64) {
        self.representations.decoded_rep_members.extend(members);
        add_u64(&mut self.representations.decoded_rep_decls, declarations);
    }
}

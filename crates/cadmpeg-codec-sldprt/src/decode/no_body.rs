// SPDX-License-Identifier: Apache-2.0
//! Whether the active configuration's own body section states that the part
//! has no body (spec §3.3).

use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
use cadmpeg_parasolid::stream::DescriptionKind;

use super::local_bodies_entries;
use crate::ascii_case::contains_ascii_case_insensitive;
use crate::container::{self, configuration_index, ContainerScan, Section};
use crate::parasolid::ExtractedStream;

/// Whether each partition and deltas stream of the active configuration reads
/// to its end without a BODY, and no section holds an imported body. `site` is
/// the site key of the active partition.
pub(super) fn is_stated(scan: &ContainerScan<'_>, site: &str) -> bool {
    let Some(active) = container::active_configuration_index(scan) else {
        return false;
    };
    scan.sections().all(|section| {
        if section.ps_probe_capped() {
            return false;
        }
        let name = section.name().unwrap_or("");
        if is_imported_bodies_name(name) {
            return lists_no_body(section);
        }
        let holds_bodies = section.site_key() == site
            || (configuration_index(name) == Some(active)
                && (is_deltas_name(name)
                    || container::is_partition_section(name)
                    || scan.is_configuration_body(name)));
        !holds_bodies || streams_state_no_body(section.ps_streams())
    })
}

fn streams_state_no_body(streams: &[ExtractedStream]) -> bool {
    !streams.is_empty()
        && streams.iter().all(|stream| {
            let stated = match crate::parasolid::stream_kind(&stream.header) {
                DescriptionKind::Deltas => DeltasRecords::states_no_body(&stream.payload),
                DescriptionKind::Partition
                | DescriptionKind::Plain
                | DescriptionKind::Mesh
                | DescriptionKind::Unresolved => PrimaryRecords::states_no_body(&stream.payload),
            };
            matches!(stated, Ok(true))
        })
}

fn is_imported_bodies_name(name: &str) -> bool {
    ["FeatureBodies", "LocalBodies"]
        .iter()
        .any(|part| contains_ascii_case_insensitive(name, part))
}

fn lists_no_body(section: Section<'_>) -> bool {
    section.ps_streams().is_empty()
        && local_bodies_entries(section.payload()).is_some_and(|entries| entries.is_empty())
}

fn is_deltas_name(name: &str) -> bool {
    contains_ascii_case_insensitive(name, "deltas")
        && !contains_ascii_case_insensitive(name, "ghost")
        && !contains_ascii_case_insensitive(name, "resolvedfeatures")
        && container::virtual_component_key(name).is_none()
}

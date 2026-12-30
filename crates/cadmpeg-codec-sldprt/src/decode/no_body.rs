// SPDX-License-Identifier: Apache-2.0
//! Whether the active configuration's own body section states that the part
//! has no body (spec §3.3).

use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
use cadmpeg_parasolid::stream::DescriptionKind;

use super::local_bodies_entries;
use crate::ascii_case::contains_ascii_case_insensitive;
use crate::container::{self, configuration_index, ContainerScan, Section};
use crate::parasolid::{ExtractedStream, StreamCarrier, WRAPPED_PAYLOAD_MAGIC};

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
        !holds_bodies || states_no_body(section)
    })
}

fn states_no_body(section: Section<'_>) -> bool {
    let streams = section.ps_streams();
    !streams.is_empty()
        && reads_each_wrapper(section)
        && streams.iter().all(stream_states_no_body)
}

/// Whether each wrapper that `section` stores gives a stream. The stream split
/// drops a chained section whose length does not fit its payload.
fn reads_each_wrapper(section: Section<'_>) -> bool {
    let wrapped = section
        .ps_streams()
        .iter()
        .filter(|stream| !matches!(stream.carrier, StreamCarrier::Direct))
        .count();
    memchr::memmem::find_iter(section.payload(), &WRAPPED_PAYLOAD_MAGIC).count() <= wrapped
}

fn stream_states_no_body(stream: &ExtractedStream) -> bool {
    match crate::parasolid::stream_kind(&stream.header) {
        DescriptionKind::Deltas => {
            matches!(DeltasRecords::states_no_body(&stream.payload), Ok(true))
        }
        DescriptionKind::Partition
        | DescriptionKind::Plain
        | DescriptionKind::Mesh
        | DescriptionKind::Unresolved => partition_states_no_body(&stream.payload),
    }
}

/// Whether `payload` states no body under field lists that its schema
/// establishes. Assumed field lists prove nothing about the stored nodes.
fn partition_states_no_body(payload: &[u8]) -> bool {
    matches!(PrimaryRecords::states_no_body(payload), Ok(true))
        && matches!(
            PrimaryRecords::read(payload),
            Ok(Some(records)) if records.assumed_schema().is_none()
        )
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

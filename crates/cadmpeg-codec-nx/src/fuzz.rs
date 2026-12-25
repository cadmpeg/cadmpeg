// SPDX-License-Identifier: Apache-2.0
//! `()`-returning wrappers over internal parsers for the `cadmpeg-fuzz` targets,
//! and the host profile the shared XT wrappers take.
//!
//! Each wrapper feeds arbitrary bytes to one internal parser and discards the
//! result. The contract is that no input may panic.

#![doc(hidden)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Desktop salvage ceilings for fuzz wrappers.
///
/// `DecodePolicy::service()` tightens collection and entity limits 8–16× and
/// would silently shrink coverage. Wrappers must not copy that profile.
fn fuzz_policy() -> DecodePolicy {
    DecodePolicy::default()
}

/// The NX fixed-record layout the shared XT fuzz entry points take.
///
/// The fuzz crate reads no NX layout constants of its own.
pub fn xt_layout() -> &'static dyn cadmpeg_parasolid::xt::record::FixedLayout {
    static LAYOUT: cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout =
        cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    &LAYOUT
}

/// The shared stream kind NX classifies these bytes as.
pub fn xt_kind(data: &[u8]) -> cadmpeg_parasolid::xt::XtKind {
    crate::parasolid::classify(data).xt_kind()
}

/// Exercise the NX deltas walker.
pub fn deltas(data: &[u8]) {
    drop(cadmpeg_parasolid::records::DeltasRecords::read(data));
}

/// Exercise NX object-model indexed section framing.
pub fn om(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let _ = (
        crate::om_tokens::ROOT_MARKER,
        crate::om_tokens::HOST_GLOBALS,
        crate::om_tokens::CLASS_NAME_PREFIX,
        crate::om_tokens::NUMBER_PREFIX,
        // `unit_for` reads text. Bytes that state no text are the refusal this
        // wrapper passes through: the lookup does not run for them and nothing
        // stands in for the text they do not state. The walkers below still
        // see the whole input.
        std::str::from_utf8(data)
            .ok()
            .map(crate::om_tokens::unit_for),
    );
    let mut at = 0;
    while let Some(token) = crate::om::compact::NullableCompactIndex::read(data, at) {
        at += token.raw().len();
    }
    let budget =
        cadmpeg_core::decode::WorkBudget::new(crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK);
    for section in crate::om::indexed_sections(data, &budget) {
        drop(section.numeric_expressions());
    }
    for section in crate::om::sections(data)? {
        drop(section.operation_body_references());
    }
    Ok(())
}

/// Exercise NX Parasolid stream extraction.
pub fn parasolid(data: &[u8]) {
    let arena = DecodeArena::new();
    let Ok((ctx, root)) = DecodeContext::from_root_bytes(data, &arena, &fuzz_policy()) else {
        return;
    };
    let Ok(container) = crate::container::scan_bytes(data.to_vec()) else {
        return;
    };
    if let Ok(streams) = crate::parasolid::extract_streams(&ctx, root, &container) {
        for stream in streams {
            let _ = stream.consumed;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn wrappers_accept_empty() {
        super::deltas(&[]);
        drop(super::om(&[]));
        super::parasolid(&[]);
    }

    #[test]
    fn deltas_wrapper_accepts_fixture() {
        let stream = crate::test_support::test_deltas::status_framed_deltas_stream();
        super::deltas(&stream);
    }

    #[test]
    fn om_wrapper_accepts_fixture() {
        drop(super::om(
            &crate::test_support::test_om::indexed_om_section(),
        ));
        drop(super::om(
            &crate::test_support::test_om::size_framed_om_section(),
        ));
    }

    #[test]
    fn geometry_wrappers_accept_fixture() {
        let stream = crate::test_support::test_streams::partition_stream();
        let graph = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, super::xt_layout());
        for node in graph.nodes() {
            // discarded-value: exercise the carrier readings without using their values.
            let _ = (
                node.point_position(),
                node.curve_geometry(),
                node.surface_geometry(),
            );
        }
    }

    #[test]
    fn intersection_wrapper_accepts_fixture() {
        use cadmpeg_parasolid::xt::carrier::intersection::{curves, ChartPointLayout};
        let stream =
            cadmpeg_parasolid::test_support::fixed_streams::charted_intersection_curve_topology_partition_stream(
            );
        if let Ok(curves) = curves(
            super::xt_layout(),
            &stream,
            super::xt_kind(&stream),
            ChartPointLayout::Xyz3,
        ) {
            for curve in curves {
                // discarded-value: exercise decoded curve fields without using their values.
                let _ = (curve.references, curve.pos);
            }
        }
    }

    #[test]
    fn nurbs_wrappers_accept_fixture() {
        use cadmpeg_parasolid::xt::carrier::nurbs;
        use cadmpeg_parasolid::xt::topology::Graph;
        let stream = cadmpeg_parasolid::test_support::fixed_streams::bspline_partition_stream();
        let layout = super::xt_layout();
        let graph = Graph::parse(&stream, layout);
        let parsed = nurbs::parse_with_graph(layout, &stream, &graph);
        drop(parsed.curves);
        drop(parsed.surfaces);
    }

    #[test]
    fn topology_wrapper_accepts_fixture() {
        use cadmpeg_parasolid::xt::node_kind::NodeKind;
        use cadmpeg_parasolid::xt::topology::{self, Graph};
        let stream = cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream();
        let layout = super::xt_layout();
        let graph = Graph::parse(&stream, layout);
        for node in graph.of_kind(NodeKind::Body) {
            // discarded-value: exercise this bounded node read without using its value.
            let _ = node.byte_at(0);
            // discarded-value: exercise this bounded scalar read without using its value.
            let _ = node.f64_at(0);
        }
        drop(topology::composite_curves(&stream, layout));
        drop(topology::declared_composite_curves(
            &stream,
            layout,
            super::xt_kind(&stream),
        ));
        drop(topology::blend_surfaces(&stream, layout));
        drop(topology::offset_surfaces(&stream, layout));
        drop(topology::surface_curves(&stream, layout));
        drop(topology::trimmed_curves(&stream, layout));
    }

    #[test]
    fn parasolid_wrapper_accepts_fixture() {
        let bytes = crate::test_support::test_prt::single_part_prt();
        super::parasolid(&bytes);
    }

    /// Bytes that state no text are an input the wrapper carries to every
    /// parser below it. Only the token lookup that reads text is skipped, and
    /// nothing stands in for the text the input does not state.
    #[test]
    fn om_accepts_bytes_that_state_no_text() {
        let bytes: Vec<u8> = vec![0xff, 0xfe, 0x80, 0x41, 0x00, 0xc3, 0x28];
        assert!(
            std::str::from_utf8(&bytes).is_err(),
            "the fixture must state no text"
        );
        drop(super::om(&bytes));
    }
}

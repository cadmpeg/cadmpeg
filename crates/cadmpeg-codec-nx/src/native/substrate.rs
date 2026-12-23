// SPDX-License-Identifier: Apache-2.0
//! Host helpers for the shared XT per-stream parse cache.
//!
//! The cache lives in `cadmpeg_parasolid::xt::graph`. This module keeps the NX
//! test helper that maps a container scan to its semantic stream bytes, and the
//! NURBS cache test whose fixture parses only under the NX fixed-record layout.

#[cfg(test)]
pub(crate) fn topology_streams<'a>(
    scan: &'a crate::decode::Scan<'_>,
) -> Result<Vec<&'a [u8]>, cadmpeg_core::CodecError> {
    let streams = crate::parasolid::xt_streams(&scan.streams);
    Ok(
        cadmpeg_parasolid::xt::graph::prepare_topology_streams(&streams)?
            .into_iter()
            .map(|stream| stream.source)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_parasolid::test_support::fixed_streams::bspline_partition_stream;
    use cadmpeg_parasolid::xt::graph::ParsedStreams;
    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;

    #[test]
    fn nurbs_geometry_is_parsed_for_the_selected_semantic_stream() {
        let stream = |file_offset| {
            let inflated = bspline_partition_stream();
            crate::parasolid::Stream {
                file_offset,
                consumed: u64::try_from(inflated.len()).expect("test stream length fits u64"),
                compressed: true,
                inflated,
                body: crate::parasolid::StreamBody::Parasolid {
                    subtype: cadmpeg_parasolid::xt::XtKind::Partition,
                    schema: Some(
                        cadmpeg_parasolid::OwnedSchemaToken::try_from("SCH_TEST_1_9999")
                            .expect("the fixture text is a schema token"),
                    ),
                },
                mesh_file: None,
            }
        };
        let scan = crate::decode::Scan {
            container: crate::container::Container {
                data: Vec::new().into(),
                layout: crate::container::test_modern_layout(0x06),
                entries: Vec::new(),
                fastload_table: None,
                indexed_section_layouts: std::sync::OnceLock::new(),
                om_section_cache: std::sync::OnceLock::new(),
            },
            streams: vec![stream(0), stream(1)],
            untyped: std::cell::RefCell::default(),
        };

        let xt_streams = crate::parasolid::xt_streams(&scan.streams);
        let parsed =
            ParsedStreams::parse(&xt_streams, &ParasolidFixedLayout).expect("test parsed streams");

        let expected = cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
            &ParasolidFixedLayout,
            parsed.stream(1).source,
            &parsed.stream(1).graph,
        );
        let actual = parsed.parse_nurbs(1, &ParasolidFixedLayout);
        assert_eq!(actual.surfaces.len(), expected.surfaces.len());
        assert_eq!(actual.curves.len(), expected.curves.len());
        assert_eq!(actual.pcurves.len(), expected.pcurves.len());
        assert!(!actual.surfaces.is_empty());
        assert!(!actual.curves.is_empty());
        assert_eq!(
            actual
                .surfaces
                .iter()
                .map(|surface| surface.pos)
                .collect::<Vec<_>>(),
            expected
                .surfaces
                .iter()
                .map(|surface| surface.pos)
                .collect::<Vec<_>>(),
        );
        assert_eq!(
            actual
                .curves
                .iter()
                .map(|curve| curve.pos)
                .collect::<Vec<_>>(),
            expected
                .curves
                .iter()
                .map(|curve| curve.pos)
                .collect::<Vec<_>>(),
        );
        assert_eq!(
            actual
                .pcurves
                .iter()
                .map(|pcurve| pcurve.pos)
                .collect::<Vec<_>>(),
            expected
                .pcurves
                .iter()
                .map(|pcurve| pcurve.pos)
                .collect::<Vec<_>>(),
        );
    }
}

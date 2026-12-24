#[test]
fn standard_topology_entity_limit_propagates_before_fallback() {
    // One retained carrier, four surfaces, four points, four vertices,
    // four faces, and one body, region, and shell precede the first edge.
    super::assert_standard_entity_refusal(
        &crate::test_support::test_container::tetrahedron_topology_catpart(),
        20,
    );
}

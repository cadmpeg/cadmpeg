#[test]
fn standard_topology_entity_limit_propagates_before_fallback() {
    super::assert_standard_entity_refusal(
        &crate::test_support::test_container::tetrahedron_topology_catpart(),
        20,
    );
}

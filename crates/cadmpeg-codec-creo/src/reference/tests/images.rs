#[test]
fn arc_z_zero_body_yields_no_circle() {
    let body = [0; 64];
    let cache = crate::scalar::ScalarCache::from_section(&body);
    let circle = super::super::arc_z_fields(&body, &cache, 1);
    assert!(circle.is_none());
}

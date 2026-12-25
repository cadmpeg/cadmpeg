use super::feature_bytes;
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::profile;
use crate::carchive::rules::rule;
use crate::test_support::carchive::read_object;
use cadmpeg_test_support::bytes::push_fields;

/// The bytes of a profile feature after its feature block: ten zero bytes and a null sketch pointer.
fn profile_bytes(version: u32) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    bytes.extend([0; 10]);
    bytes.extend([0, 0]);
    bytes
}

/// The spatial class takes the planar profile rule: both reads agree at every version.
#[test]
fn a_spatial_profile_feature_reads_as_a_profile_feature() {
    for version in [11000, 16000, 24000] {
        let bytes = profile_bytes(version);
        let spatial = rule("mo3DProfileFeature_c").expect("a rule for the spatial profile feature");
        let (result, end) = read_object(&bytes, Some(version), spatial);
        let (plane_result, plane_end) = read_object(&bytes, Some(version), |reader| {
            profile(reader, "moProfileFeature_c")
        });
        assert_eq!(result, plane_result, "{version}");
        assert_eq!(end, plane_end, "{version}");
    }
}

#[test]
fn a_spatial_profile_feature_with_a_short_zero_run_before_its_sketch_stops() {
    let mut bytes = feature_bytes(16000);
    push_fields(&mut bytes, "00*9 01 00 11*16");
    let spatial = rule("mo3DProfileFeature_c").expect("a rule for the spatial profile feature");
    let (result, _) = read_object(&bytes, Some(16000), spatial);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

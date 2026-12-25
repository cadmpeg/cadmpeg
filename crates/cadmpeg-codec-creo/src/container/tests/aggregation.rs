// SPDX-License-Identifier: Apache-2.0

#[test]
fn a_manufacturing_file_takes_the_name_of_its_one_model() {
    let name_of = |kind: &str, dependencies: &str| {
        let bytes = format!(
            "#UGC:2 {kind} 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
@P_object 1 0\n@depend 2 0\n@model_name 3 10\n0 1 ->\n1 2 ->\n{dependencies}\
#END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n"
        )
        .into_bytes();
        crate::container::scan_bytes_ok(bytes)
            .framing
            .model_name
            .map(|model| model.name)
    };
    let one = "2 3 CLAMP\n1 2 ->\n2 3 CLAMP\n";
    for kind in ["MFG_ASSEM", "MFG_ASSEM/PART_MFG"] {
        assert_eq!(name_of(kind, one).as_deref(), Some("CLAMP"));
        assert_eq!(name_of(kind, "2 3 CLAMP\n1 2 ->\n2 3 BOLT\n"), None);
    }
    assert_eq!(name_of("PART", one), None);
}

/// A legacy body whose one visible curve stores `samples` as its `crv_pnt_arr`.
fn legacy_curve_fixture(samples: &[[i32; 4]]) -> Vec<u8> {
    let words = samples
        .iter()
        .flatten()
        .map(|value| format!("{:016X}", f64::from(*value).to_bits()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
@Sld_VisGeom 1 0\n@active_geom 2 0\n@crv_array 3 0\n\
@crv_id 4 1\n@type 5 1\n@feat_id 6 1\n@crv_pnt_dir 7 1\n\
@crv_hdr_geom_ptr[0] 8 1\n@crv_hdr_geom_ptr[1] 9 1\n\
@next_crv_hdr_ptr[0] 10 1\n@next_crv_hdr_ptr[1] 11 1\n@crv_pnt_arr 12 2\n\
0 1 ->\n1 2 ->\n2 3 [1]\n3 3 ->\n\
4 4 21\n4 5 0\n4 6 7\n4 7 [2]\n$1,-1\n4 8 42\n4 9 43\n4 10 21\n4 11 21\n\
4 12 [{}][4]\n${words}\n\
#END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n",
        samples.len()
    )
    .into_bytes()
}

#[test]
fn legacy_curve_samples_reach_the_two_chart_paths() {
    let curves = crate::container::scan_bytes_ok(legacy_curve_fixture(&[
        [0, 1, 2, 3],
        [4, 5, 6, 7],
        [8, 9, 10, 11],
    ]))
    .curves;
    assert!(curves.stores_interior_samples(21));
    let [pcurve] = curves.pcurves.as_slice() else {
        panic!("one endpoint pair expected");
    };
    assert_eq!(pcurve.face_0_endpoints, [[0.0, 1.0], [8.0, 9.0]]);
    assert_eq!(pcurve.face_1_endpoints, [[2.0, 3.0], [10.0, 11.0]]);
    let [path] = curves.two_chart_pcurves.as_slice() else {
        panic!("one sampled path expected");
    };
    assert_eq!((path.curve_id, path.faces), (21, [42, 43]));
    assert_eq!(
        path.samples,
        [
            [[0.0, 1.0], [2.0, 3.0]],
            [[4.0, 5.0], [6.0, 7.0]],
            [[8.0, 9.0], [10.0, 11.0]],
        ]
    );
}

#[test]
fn legacy_curve_with_two_samples_stores_its_endpoints() {
    let curves =
        crate::container::scan_bytes_ok(legacy_curve_fixture(&[[0, 1, 2, 3], [4, 5, 6, 7]])).curves;
    assert!(curves.two_chart_pcurves.is_empty() && !curves.stores_interior_samples(21));
    let [pcurve] = curves.pcurves.as_slice() else {
        panic!("one endpoint pair expected");
    };
    assert_eq!(pcurve.face_0_endpoints, [[0.0, 1.0], [4.0, 5.0]]);
    assert_eq!(pcurve.face_1_endpoints, [[2.0, 3.0], [6.0, 7.0]]);
}

#[test]
fn legacy_curve_with_one_sample_has_no_path() {
    let curves = crate::container::scan_bytes_ok(legacy_curve_fixture(&[[0, 1, 2, 3]])).curves;
    assert_eq!(curves.topology_rows.len(), 1);
    assert!(curves.pcurves.is_empty() && curves.two_chart_pcurves.is_empty());
}

#[test]
fn section_owner_range_refuses_end_overflow() {
    let row = crate::feature::rows::FeatureRow {
        feature_id: 1,
        root_schema_class: None,
        stream_offset: 0,
        body: vec![0xeb, 0x04]
            .try_into()
            .expect("two fixture header bytes"),
        body_offset: usize::MAX - 1,
        offset: usize::MAX - 2,
    };
    assert!(matches!(
        crate::container::section_owner_ranges(&[], &[row]),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

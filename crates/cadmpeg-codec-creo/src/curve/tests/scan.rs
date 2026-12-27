// SPDX-License-Identifier: Apache-2.0

use crate::test_support::build_prt;
use crate::test_support::scan_visibgeom;
use crate::test_support::visibgeom_payload;
use crate::test_support::world;

use crate::container::{self};

#[test]
fn repeated_curve_rows_receive_source_offset_native_keys() {
    let mut payload = visibgeom_payload(0, 2);
    payload.extend_from_slice(b"topol_ref_data\0");
    payload.extend_from_slice(b"\x07\x08\x04\x01\xf6\x0a\x0b\x07\x07\0\0\xe3\xe1\xe3");
    payload.extend_from_slice(b"\x07\x08\x04\x01\xf6\x0c\x0d\x07\x07\0\0\xe3\xe1\xe3");
    let data = build_prt("c", &[("VisibGeom", payload)]);
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.curves.topology_rows.len(), 2);
    assert_eq!(
        scan.curves.topology_rows[0].id,
        scan.curves.topology_rows[1].id
    );
    let result = crate::test_support::decode_prt(&data);
    let rows = &result
        .ir()
        .native
        .namespace_any("creo")
        .expect("native namespace")
        .arenas()["curve_topology_rows"];
    assert_eq!(rows.len(), 2);
    for (native, source) in rows.iter().zip(&scan.curves.topology_rows) {
        assert_eq!(
            native.id(),
            format!("creo:visibgeom:curve_topology#7-{:020}", source.offset)
        );
    }
    assert_ne!(rows[0].id(), rows[1].id());
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn prototype_pcurve_binding_requires_unique_native_identity() {
    let pcurve = crate::curve::PrototypePcurveEndpoints {
        curve_id: 44,
        face_0_endpoints: [[0.0, 1.0], [1.0, 0.0]],
        face_1_endpoints: [[3.0, 0.0], [3.0, 1.0]],
        offset: 10,
    };
    let topology = crate::curve::CurvePrototypeTopology {
        curve_id: 44,
        faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
        next_edges: [44, 44],
        offset: 20,
    };

    assert!(crate::curve::bind_prototype_pcurves(
        &[pcurve.clone(), pcurve.clone()],
        std::slice::from_ref(&topology)
    )
    .is_empty());
    assert!(crate::curve::bind_prototype_pcurves(
        std::slice::from_ref(&pcurve),
        &[topology.clone(), topology]
    )
    .is_empty());
}

#[test]
fn numerical_ranges_fc05_circle_residual_scales_with_radius() {
    const RADIUS: f64 = 1.0 / 1_048_576.0;
    for (perturbation, accepted) in [(0.0, true), (5e-10, false)] {
        let mut payload = visibgeom_payload(0, 1);
        payload.extend_from_slice(b"topol_ref_data\0\x07\x09\x04\x01\xf6\xfc\x05");
        for [x, z, t] in [
            [RADIUS, 0., 0.],
            [0., RADIUS + perturbation, std::f64::consts::FRAC_PI_2],
            [-RADIUS, 0., std::f64::consts::PI],
            [0., -RADIUS, 3. * std::f64::consts::FRAC_PI_2],
        ] {
            for value in [3.0 + x, 3.0 + z, 2.0 + t, 2.] {
                world(&mut payload, value);
            }
        }
        payload.push(0xff);
        payload.extend_from_slice(b"\x0a\x0b\x07\x07\0\0\xe3\xe1\xe3");
        let scan = scan_visibgeom(payload);
        assert_eq!(!scan.curves.fc05_circles.is_empty(), accepted);
    }
}

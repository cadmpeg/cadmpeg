// SPDX-License-Identifier: Apache-2.0
//! POLYLINE writer tests.

use crate::test_support::polyline::{polyline_cube, polyline_cube_stream};

#[test]
fn a_polyline_curve_states_its_data_and_position_records() {
    let (stream, written) = polyline_cube_stream(0.0).expect("the polyline fixture");
    let records = crate::records::PrimaryRecords::read(&stream)
        .unwrap()
        .unwrap();
    let polyline = records.nodes().find(|node| node.kind() == 200).unwrap();
    let data = records
        .nodes()
        .find(|node| Some(node.index()) == polyline.pointer("data"))
        .unwrap();
    assert_eq!(data.kind(), 185);
    assert_eq!(data.integer("n_pvecs"), u32::try_from(written.len()).ok());
    assert_eq!(data.logical("closed"), Some(false));
    assert_eq!(data.real("base_parm"), Some(0.0));
    let values = records
        .nodes()
        .find(|node| Some(node.index()) == data.pointer("pvec"))
        .unwrap();
    assert_eq!(values.kind(), 85);
    assert_eq!(
        values.vectors("values").map(|v| v.len()),
        Some(written.len())
    );
}

#[test]
fn a_polyline_whose_parameters_do_not_step_by_one_is_refused() {
    let (mut ir, _) = polyline_cube(0.0).expect("the polyline fixture");
    for curve in &mut ir.geometry.curves {
        if let cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Polyline(polyline),
        ) = &mut curve.geometry
        {
            polyline
                .edit_samples(|samples| {
                    if let cadmpeg_ir::geometry::sampled::PolylineSamples::Parameterized {
                        vertices,
                    } = samples
                    {
                        vertices[2].parameter = 5.0;
                    }
                    Ok(())
                })
                .unwrap();
        }
    }
    let written =
        crate::xt::encode::write_transmit_stream(&ir, &crate::test_support::mesh::profile());
    assert!(matches!(
        written,
        Err(cadmpeg_core::CodecError::NotImplemented(_))
    ));
}

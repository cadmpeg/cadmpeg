// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::datum::definitions::Instruction;
use crate::test_support::datum_steps::{coordinate_entity, named_table, positional_table, XY};

const YZ: [f64; 12] = [0., 0., 1., 1., 0., 0., 0., 1., 0., 0., 0., 0.];

fn row(feature: u32, geometry: u32, values: [f64; 12], inputs: &[(u32, f64, Option<u32>)]) -> Row {
    Row {
        feature,
        class: 923,
        values,
        repeated: values,
        points: Vec::new(),
        boundary_assumed: false,
        parent_compatible: true,
        instructions: inputs
            .iter()
            .map(|&(kind, value, parent)| Instruction {
                kind,
                value,
                parent,
                geometry: Some(geometry),
                dimension: None,
                reference: None,
            })
            .collect(),
    }
}
fn checked(row: &Row, rows: &[Row]) -> Result<Vec<ConstructionInput>, Refusal> {
    let positions = rows
        .iter()
        .enumerate()
        .map(|(p, r)| (id(r.feature).unwrap(), p))
        .collect::<Vec<_>>();
    plane_inputs(
        row,
        rows,
        positions.len(),
        &positions,
        &crate::test_support::empty_container_scan(),
        25.4,
    )
}

#[test]
fn feat_defs_dtm_default_planes_check_every_axis_and_origin() {
    for (kind, values) in [
        (513, YZ),
        (514, [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.]),
        (515, XY),
    ] {
        let rows = definitions::rows(&named_table(values, kind));
        assert_eq!(rows.len(), 1);
        let r = rows.first().unwrap();
        assert!(matches!(
            checked(r, &rows).unwrap().as_slice(),
            [ConstructionInput {
                role: Some(InputRole {
                    relation: Relation::Coincident,
                    ..
                }),
                ..
            }]
        ));
        let mut wrong = r.clone();
        wrong.values[9] = 1.;
        wrong.repeated = wrong.values;
        assert!(matches!(
            checked(&wrong, &rows),
            Err(Refusal::Conflict { .. })
        ));
    }
}

#[test]
fn feat_defs_dtm_offset_keeps_the_stored_sign_and_scales_once() {
    let parent = row(1, 2, XY, &[(515, 0., None)]);
    for distance in [-3., 3.] {
        let mut values = XY;
        values[11] = distance;
        let child = row(3, 4, values, &[(503, distance, Some(2))]);
        let inputs = checked(&child, std::slice::from_ref(&parent)).unwrap();
        assert!(
            matches!(inputs.first().and_then(|i|i.value.as_ref()),Some(ScalarDimension::Length(Dimension::Literal(v))) if (v.get()-distance*25.4).abs()<1e-12)
        );
        let mut wrong = child.clone();
        wrong.values[11] = -distance;
        wrong.repeated = wrong.values;
        assert!(matches!(
            checked(&wrong, std::slice::from_ref(&parent)),
            Err(Refusal::Conflict { .. })
        ));
        let mut slid = child;
        slid.values[9] = 1.;
        slid.repeated = slid.values;
        assert!(matches!(
            checked(&slid, std::slice::from_ref(&parent)),
            Err(Refusal::Conflict { .. })
        ));
    }
}

#[test]
fn feat_defs_dtm_alignment_checks_both_signs_and_the_projected_origin() {
    let rows = [
        row(1, 2, XY, &[(515, 0., None)]),
        row(3, 4, YZ, &[(513, 0., None)]),
    ];
    for (kind, values) in [
        (511, XY),
        (510, [0., 1., 0., -1., 0., 0., 0., 0., 1., 0., 0., 0.]),
    ] {
        let child = row(5, 6, values, &[(509, 1., Some(2)), (kind, 1., Some(4))]);
        assert!(checked(&child, &rows).is_ok());
        for instruction in [0, 1] {
            let mut wrong = child.clone();
            wrong.instructions[instruction].value = -1.;
            assert!(matches!(
                checked(&wrong, &rows),
                Err(Refusal::Conflict { .. })
            ));
        }
        let mut slid = child;
        slid.values[9] = 3.;
        slid.repeated = slid.values;
        assert!(matches!(
            checked(&slid, &rows),
            Err(Refusal::Conflict { .. })
        ));
    }
}

#[test]
fn feat_defs_dtm_refuses_duplicate_tables_truncation_and_disagreeing_copies() {
    let bytes = named_table(XY, 515);
    assert!(definitions::rows(&[bytes.clone(), bytes.clone()].concat()).is_empty());
    for end in 0..bytes.len() {
        assert!(definitions::rows(&bytes[..end]).is_empty());
    }
    let mut r = definitions::rows(&bytes).remove(0);
    r.repeated[11] = 1.;
    assert!(stored(&r, 1.).is_none());
    assert!(matches!(checked(&r, &[]), Err(Refusal::Frame)));
}

#[test]
fn datum_axis_in_a_plane_checks_origin_and_direction() {
    let scan = crate::test_support::empty_container_scan();
    let positions = vec![
        (id(1).unwrap(), 0),
        (id(2).unwrap(), 1),
        (id(3).unwrap(), 2),
    ];
    let names = Names::new(&scan, positions.iter().map(|(f, _)| f));
    let parents = [
        row(1, 2, YZ, &[(513, 0., None)]),
        row(
            2,
            6,
            [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.],
            &[(514, 0., None)],
        ),
    ];
    let mut axis = row(3, 4, XY, &[(703, 0., Some(2)), (703, 0., Some(6))]);
    axis.class = 926;
    assert!(axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]).is_ok());
    axis.values[9] = 1.;
    axis.repeated = axis.values;
    assert_eq!(
        axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]),
        Err(Refusal::Conflict { kind: 703 })
    );
    axis.values = YZ;
    axis.repeated = YZ;
    assert_eq!(
        axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]),
        Err(Refusal::Conflict { kind: 703 })
    );
}

#[test]
fn datum_axis_of_a_cylinder_checks_the_line_without_replacing_its_stored_sense() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::test_support::surface_row(
        40,
        crate::surface::SurfaceKind::Cylinder,
        1,
        0,
    ));
    let order = [id(1).unwrap(), id(3).unwrap()];
    let names = Names::new(&scan, order.iter());
    let positions = order
        .iter()
        .cloned()
        .enumerate()
        .map(|(p, f)| (f, p))
        .collect::<Vec<_>>();
    let cylinders = [(40, [0.; 3], [0., 0., 1.])];
    let mut axis = row(
        3,
        4,
        [1., 0., 0., 0., -1., 0., 0., 0., -1., 0., 0., 2.],
        &[(702, 0., Some(40))],
    );
    axis.class = 926;
    let inputs = axis_inputs(&axis, &[], 1, &positions, &scan, &names, &cylinders).unwrap();
    assert!(matches!(
        inputs.first().and_then(|i| i.role.as_ref()),
        Some(InputRole {
            relation: Relation::AxisOf,
            ..
        })
    ));
    assert_eq!(
        stored(&axis, 1.).unwrap().z_axis,
        UnitVector3::Z_AXIS.reversed()
    );
    axis.values[9] = 1.;
    axis.repeated = axis.values;
    assert_eq!(
        axis_inputs(&axis, &[], 1, &positions, &scan, &names, &cylinders),
        Err(Refusal::Conflict { kind: 702 })
    );
}

#[test]
fn feat_defs_dtm_points_use_the_indexed_transform_and_refuse_a_wrong_repeat() {
    let mut values = XY;
    values[9] = 1.;
    values[10] = 2.;
    values[11] = 3.;
    let bytes = positional_table(
        931,
        values,
        &[
            (801, 0., Some(2)),
            (48, 1., Some(2)),
            (48, 2., Some(2)),
            (803, 0., None),
            (803, 0., None),
        ],
    );
    let rows = definitions::rows(&bytes);
    let r = rows
        .iter()
        .find(|r| r.class == 931)
        .expect("point definition");
    let points = point_values(r, 25.4).unwrap();
    let p = points.first().unwrap().as_raw();
    assert!((p.x - 25.4).abs() < 1e-12 && (p.y - 50.8).abs() < 1e-12 && (p.z - 76.2).abs() < 1e-12);
    let mut wrong = r.clone();
    wrong.repeated[9] = 4.;
    assert!(point_values(&wrong, 1.).is_none());
}

#[test]
fn act_entity_coordinate_system_checks_shape_handedness_and_axis_order() {
    for (values, assumed) in [
        (XY, false),
        ([0., 1., 0., -1., 0., 0., 0., 0., 1., 1., 2., 3.], true),
    ] {
        let bytes = coordinate_entity(values);
        let records = entities::coordinate_systems(&bytes);
        let r = records.first().unwrap();
        assert_eq!(r.feature, 3);
        let (frame, actual) = coordinate_frame(r.values.unwrap(), 25.4).unwrap();
        assert_eq!(actual, assumed);
        assert!((frame.origin.as_raw().x - values[9] * 25.4).abs() < 1e-12);
    }
    let mut left = XY;
    left[8] = -1.;
    assert!(coordinate_frame(left, 1.).is_none());
    let mut skew = XY;
    skew[1] = 0.5;
    assert!(coordinate_frame(skew, 1.).is_none());
    let mut b = coordinate_entity(XY);
    let at = b.windows(3).position(|b| b == b"\xf9\x04\x03").unwrap();
    b[at + 1] = 3;
    assert_eq!(
        entities::coordinate_systems(&b).first().unwrap().values,
        None
    );
}

#[test]
fn datum_instructions_refuse_unbound_dimensions_and_qualified_references() {
    let mut r = row(1, 2, XY, &[(515, 0., None)]);
    assert!(checked(&r, &[]).is_ok());
    r.instructions.first_mut().unwrap().dimension = Some(9);
    assert_eq!(checked(&r, &[]), Err(Refusal::Dimension { id: 9 }));
    r.instructions.first_mut().unwrap().dimension = None;
    r.instructions.first_mut().unwrap().reference = Some(7);
    assert_eq!(checked(&r, &[]), Err(Refusal::Reference { id: 7 }));
}

#[test]
fn feat_defs_dtm_axis_incidence_refuses_a_nonzero_unread_offset() {
    let scan = crate::test_support::empty_container_scan();
    let positions = vec![
        (id(1).unwrap(), 0),
        (id(2).unwrap(), 1),
        (id(3).unwrap(), 2),
    ];
    let names = Names::new(&scan, positions.iter().map(|(f, _)| f));
    let parents = [
        row(1, 2, YZ, &[(513, 0., None)]),
        row(
            2,
            6,
            [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.],
            &[(514, 0., None)],
        ),
    ];
    let mut axis = row(3, 4, XY, &[(703, 0., Some(2)), (703, 0., Some(6))]);
    axis.class = 926;
    assert!(axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]).is_ok());
    axis.instructions.first_mut().unwrap().value = 1.;
    assert_eq!(
        axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]),
        Err(Refusal::Conflict { kind: 703 })
    );
}

#[test]
fn feat_defs_dtm_planes_refuse_disagreeing_output_identifiers_and_assumed_boundaries() {
    let mut plane = row(5, 6, XY, &[(509, 1., Some(2)), (511, 1., Some(4))]);
    let parents = [
        row(1, 2, XY, &[(515, 0., None)]),
        row(3, 4, YZ, &[(513, 0., None)]),
    ];
    assert!(checked(&plane, &parents).is_ok());
    plane.instructions.last_mut().unwrap().geometry = Some(7);
    assert_eq!(checked(&plane, &parents), Err(Refusal::Combination));
    plane.instructions.last_mut().unwrap().geometry = Some(6);
    plane.boundary_assumed = true;
    assert_eq!(checked(&plane, &parents), Err(Refusal::Combination));
}

#[test]
fn feat_defs_dtm_projection_keeps_a_construction_geometry_frame_on_conflict() {
    use crate::test_support::datum_steps::{datum_row, plane_table};
    use crate::test_support::{build_prt, decode_prt};
    for (carrier, geometry_unread) in [
        (None, false),
        (Some(false), false),
        (Some(true), false),
        (Some(false), true),
        (Some(true), true),
    ] {
        let authoritative = carrier.is_some();
        let bytes = build_prt(
            "c",
            &[
                ("AllFeatur", datum_row(5, 923)),
                ("FeatDefsDtm", plane_table(5, XY, &[(515, 0., None)])),
            ],
        );
        let mut scan = crate::container::scan_bytes_ok(bytes.clone());
        if let Some(visible) = carrier {
            let rows = if visible {
                &mut scan.surfaces.rows
            } else {
                &mut scan.surfaces.nonvisible_rows
            };
            rows.push(crate::test_support::surface_row(
                6,
                crate::surface::SurfaceKind::Plane,
                5,
                0,
            ));
        }
        let (mut ir, _, _) = decode_prt(&bytes).into_parts();
        let placed = PlaneValue {
            origin: FinitePoint3::new(Point3::new(0., 0., 2.)).unwrap(),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        };
        let feature = ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == id(5).unwrap())
            .unwrap();
        let FeatureOperation::Datum(datum) = &mut feature.definition.operation else {
            panic!("plane datum");
        };
        let DatumElement::Plane(construction) = &mut datum.element else {
            panic!("plane element");
        };
        construction.resolved = (!geometry_unread).then_some(placed);
        let names = Names::new(&scan, ir.design.features.iter().map(|f| &f.id));
        let mut losses = Vec::new();
        project(
            &scan,
            &SourceUnitCarriers::default(),
            &names,
            &mut ir,
            &mut losses,
        );
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id == id(5).unwrap())
            .unwrap();
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("plane datum");
        };
        let DatumElement::Plane(construction) = &datum.element else {
            panic!("plane element");
        };
        assert_eq!(
            construction.resolved.as_ref().unwrap().origin.as_raw().z,
            if authoritative && !geometry_unread {
                2.
            } else {
                0.
            }
        );
        assert_eq!(
            losses
                .iter()
                .any(|l| l.code == CreoLossCode::FeatureDatumSourcesDiffer.kind()),
            authoritative && !geometry_unread
        );
        assert_eq!(
            matches!(
                construction
                    .inputs
                    .first()
                    .and_then(|i| i.reference.as_ref()),
                Some(InputReference::Picks(OrderedSelection {
                    picks: Picks::Unread,
                    ..
                }))
            ),
            authoritative
        );
    }
}

#[test]
fn feat_defs_dtm_one_plane_does_not_define_a_complete_axis() {
    let scan = crate::test_support::empty_container_scan();
    let positions = vec![(id(1).unwrap(), 0), (id(3).unwrap(), 1)];
    let names = Names::new(&scan, positions.iter().map(|(f, _)| f));
    let parents = [row(1, 2, YZ, &[(513, 0., None)])];
    let mut axis = row(3, 4, XY, &[(703, 0., Some(2))]);
    axis.class = 926;
    assert_eq!(
        axis_inputs(&axis, &parents, 1, &positions, &scan, &names, &[]),
        Err(Refusal::Combination)
    );
}

#[test]
fn feat_defs_dtm_a_parent_that_conflicts_with_its_carrier_gives_no_live_link() {
    let mut parent = row(1, 2, XY, &[(515, 0., None)]);
    let mut values = XY;
    values[11] = 3.;
    let child = row(3, 4, values, &[(503, 3., Some(2))]);
    assert!(checked(&child, std::slice::from_ref(&parent)).is_ok());
    parent.parent_compatible = false;
    assert_eq!(
        checked(&child, std::slice::from_ref(&parent)),
        Err(Refusal::Parent {
            kind: 503,
            geometry: Some(2)
        })
    );
}

#[test]
fn datum_axis_inputs_must_name_one_output_geometry() {
    let scan = crate::test_support::empty_container_scan();
    let positions = [
        (id(1).unwrap(), 0),
        (id(2).unwrap(), 1),
        (id(3).unwrap(), 2),
    ];
    let names = Names::new(&scan, positions.iter().map(|(f, _)| f));
    let parents = [
        row(1, 2, YZ, &[(513, 0., None)]),
        row(
            2,
            6,
            [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.],
            &[(514, 0., None)],
        ),
    ];
    let mut axis = row(3, 4, XY, &[(703, 0., Some(2)), (703, 0., Some(6))]);
    axis.class = 926;
    assert!(axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]).is_ok());
    axis.instructions.last_mut().unwrap().geometry = Some(7);
    assert_eq!(
        axis_inputs(&axis, &parents, 2, &positions, &scan, &names, &[]),
        Err(Refusal::Combination)
    );
}

#[test]
fn datum_parent_identifiers_must_not_name_another_surface() {
    let rows = [row(1, 2, XY, &[(515, 0., None)])];
    let positions = [(id(1).unwrap(), 0)];
    for visible in [false, true] {
        let mut scan = crate::test_support::empty_container_scan();
        assert!(parent(&rows, 2, 1, &positions, &scan).is_some());
        let surfaces = if visible {
            &mut scan.surfaces.rows
        } else {
            &mut scan.surfaces.nonvisible_rows
        };
        surfaces.push(crate::test_support::surface_row(
            2,
            crate::surface::SurfaceKind::Plane,
            9,
            0,
        ));
        assert!(parent(&rows, 2, 1, &positions, &scan).is_none());
    }
}

#[test]
fn an_existing_coordinate_frame_survives_an_absent_or_unread_entity_frame() {
    use crate::test_support::datum_steps::datum_row;
    use crate::test_support::{build_prt, decode_prt};
    for (count, entity_values) in [(0, XY), (1, XY), (2, XY), (1, [0.; 12]), (2, [0.; 12])] {
        let bytes = build_prt(
            "c",
            &[
                ("AllFeatur", datum_row(3, 979)),
                (
                    "ActEntity",
                    coordinate_entity(entity_values).repeat(count.max(1)),
                ),
            ],
        );
        let mut scan = crate::container::scan_bytes_ok(bytes.clone());
        if count == 0 {
            scan.framing.sections.retain(|s| s.name() != "ActEntity");
        }
        let (mut ir, _, _) = decode_prt(&bytes).into_parts();
        let mut values = XY;
        *values.get_mut(9).unwrap() = 7.;
        let placed = coordinate_frame(values, 1.).unwrap().0;
        let feature = ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == id(3).unwrap())
            .unwrap();
        feature.definition.operation = datum(
            DatumElement::Frame(unread(Some(placed))),
            NativeOptions::new(),
            NativeOptions::new(),
        );
        let names = Names::new(&scan, ir.design.features.iter().map(|f| &f.id));
        let mut losses = Vec::new();
        project(
            &scan,
            &SourceUnitCarriers::default(),
            &names,
            &mut ir,
            &mut losses,
        );
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id == id(3).unwrap())
            .unwrap();
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("datum");
        };
        let DatumElement::Frame(frame) = &datum.element else {
            panic!("frame");
        };
        assert_eq!(
            frame.resolved.as_ref().map(|f| f.origin.as_raw().x),
            match count {
                0 => Some(7.),
                1 if entity_values == XY => Some(0.),
                1 => Some(7.),
                _ => None,
            }
        );
    }
}

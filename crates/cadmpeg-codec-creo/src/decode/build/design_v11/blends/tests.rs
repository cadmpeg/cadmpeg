// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::design::ops::dressup::{BlendControls, Chamfer, ChamferSet, Fillet, FilletSection};
use cadmpeg_ir::design::selection::Ordered;
use cadmpeg_ir::design::selection::Picks;

fn feature(id: u32) -> FeatureId {
    FeatureId::mint(format!("{FEATURE}{id}")).expect("feature")
}

fn operation(chamfer: bool) -> FeatureOperation {
    if chamfer {
        FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                size: Some(ChamferSize::Distance(Dimension::Literal(
                    PositiveLength::new(99.0).expect("prior measured size"),
                ))),
                ..ChamferSet::new(selections::unread())
            }],
            ..Chamfer::new(BlendControls::default())
        }))
    } else {
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: selections::unread(),
                section: FilletSection {
                    size: Some(FilletSize::Radius(Dimension::Literal(
                        PositiveLength::new(99.0).expect("prior measured size"),
                    ))),
                    ..FilletSection::new()
                },
                spine: None,
                hold: [None, None],
            }],
            ..Fillet::new(BlendControls::default())
        }))
    }
}

#[test]
fn input_reference_requires_one_topology_row_and_an_earlier_owner() {
    let mut scan = crate::test_support::empty_container_scan();
    let order = [feature(4), feature(7)];
    let row = crate::test_support::curve_topology_row(12, 4, [20, 21]);
    scan.curves.topology_rows.push(row.clone());
    let names = Names::new(&scan, order.iter());
    let picks = input_edges::<Ordered>(&scan, &feature(7), &[12], &names).expect("one input edge");
    assert!(
        matches!(&picks.picks, Picks::Named(picks) if picks.as_slice().len() == 1 && picks.as_slice().first().expect("pick").native == Some(super::super::names::native(12)))
    );
    assert_eq!(
        input_edges::<Ordered>(&scan, &feature(4), &[12], &names),
        None
    );
    assert_eq!(
        input_edges::<Ordered>(&scan, &feature(7), &[13], &names),
        None
    );
    scan.curves.topology_rows.clear();
    scan.curves.nonvisible_topology_rows.push(row.clone());
    let names = Names::new(&scan, order.iter());
    let picks =
        input_edges::<Ordered>(&scan, &feature(7), &[12], &names).expect("historical input edge");
    assert!(
        matches!(&picks.picks, Picks::Named(picks) if matches!(&picks.as_slice().first().expect("pick").target, PickTarget::Native { within: Some(NativeOwner::Feature(owner)) } if *owner == feature(4)))
    );
    scan.curves.topology_rows.push(row);
    let names = Names::new(&scan, order.iter());
    assert_eq!(
        input_edges::<Ordered>(&scan, &feature(7), &[12], &names),
        None
    );
}

#[test]
fn an_input_reference_can_name_the_labelled_first_row_of_a_curve_array() {
    let mut scan = crate::test_support::empty_container_scan();
    let order = [feature(4), feature(7)];
    let labelled = |feature_id| crate::curve::CurvePrototype {
        id: 12,
        type_byte: 0,
        feature_id,
        directions: None,
        offset: 0,
    };
    scan.curves.nonvisible_prototypes.push(labelled(Some(4)));
    let names = Names::new(&scan, order.iter());
    let picks =
        input_edges::<Ordered>(&scan, &feature(7), &[12], &names).expect("labelled input edge");
    assert!(
        matches!(&picks.picks, Picks::Named(picks) if matches!(&picks.as_slice().first().expect("pick").target, PickTarget::Native { within: Some(NativeOwner::Feature(owner)) } if *owner == feature(4)))
    );

    scan.curves
        .topology_rows
        .push(crate::test_support::curve_topology_row(12, 4, [20, 21]));
    assert_eq!(
        input_edges::<Ordered>(&scan, &feature(7), &[12], &names),
        None
    );

    scan.curves.topology_rows.clear();
    scan.curves.nonvisible_prototypes = vec![labelled(None)];
    assert_eq!(
        input_edges::<Ordered>(&scan, &feature(7), &[12], &names),
        None
    );
}

#[test]
fn stored_sizes_reach_both_design_operations_and_conflicts_emit_a_loss() {
    let prototype = b"\xe3\xe0\x01type\0\x08\xe0\x01dim_type\0\x03\xe0\x01feat_id\0\x07\xe0\x01attr_arr\0\xf8\x00\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0\x2f\x14\x00";
    for chamfer in [false, true] {
        for (tail, conflict) in [(b"\x2f\x14\x00".as_slice(), false), (b"\x2f\x18\x00", true)] {
            let mut prototype = prototype.to_vec();
            let kind = if chamfer { 9 } else { 3 };
            let label = b"\xe0\x01dim_type\0";
            let at = cadmpeg_core::bytes::find(&prototype, label).expect("kind");
            *prototype.get_mut(at + label.len()).expect("kind slot") = kind;
            let later = [b"\xe3\x08".as_slice(), &[kind, 7, 0xe3], tail].concat();
            let bytes = crate::test_support::dim_array(
                b"",
                &[
                    crate::test_support::DimSlot::Prototype(&prototype),
                    crate::test_support::DimSlot::Later(&later),
                ],
            )
            .0;
            let mut scan = crate::test_support::empty_container_scan();
            scan.features.dimensions = dimensions::dimensions(&bytes);
            let mut ir = CadIr::empty();
            ir.design
                .features
                .push(super::super::feature(feature(7), operation(chamfer), None));
            let names = Names::new(&scan, [feature(4), feature(7)].iter());
            let mut losses = Vec::new();
            project(&scan, &mut ir, &names, &mut losses);
            let item = ir.design.features.first().expect("blend");
            let value = match &item.definition.operation {
                FeatureOperation::Fillet(fillet) => match fillet.sets.first().expect("set") {
                    FilletSet::Edges { section, .. } => {
                        section.size.as_ref().map(|size| match size {
                            FilletSize::Radius(Dimension::Literal(value)) => value.get(),
                            _ => panic!("literal"),
                        })
                    }
                    _ => panic!("edges"),
                },
                FeatureOperation::Chamfer(chamfer) => chamfer
                    .sets
                    .first()
                    .expect("set")
                    .size
                    .as_ref()
                    .map(|size| match size {
                        ChamferSize::Distance(Dimension::Literal(value)) => value.get(),
                        _ => panic!("literal"),
                    }),
                _ => panic!("blend"),
            };
            assert_eq!(value, if conflict { None } else { Some(5.0) });
            assert_eq!(
                losses
                    .iter()
                    .any(|note| note.code == CreoLossCode::FeatureBlendSizeUnresolved.kind()),
                conflict
            );
            assert_eq!(
                losses
                    .iter()
                    .filter(|note| note.code == CreoLossCode::FeatureChamferDistanceAssumed.kind())
                    .count(),
                usize::from(chamfer && !conflict)
            );
        }
    }
}

#[test]
fn stored_reference_walk_uses_normalized_nd_section_names() {
    let labelled = b"\xe0\x00edge_refs\0\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xe1";
    let payload = [b"\x07\x90\x01\xe3\xf6\x83\x91\xe1".as_slice(), labelled].concat();
    let bytes = crate::test_support::build_prt("test", &[("ND:0:AllFeatur:1", payload)]);
    let mut scan = crate::container::scan_bytes_ok(bytes);
    let section = scan
        .framing
        .sections
        .iter()
        .find(|section| section.name() == "AllFeatur")
        .expect("normalized section");
    let region = section_region(&scan.framing.data, section).expect("section bytes");
    scan.features.rows = crate::feature::rows::rows(
        region,
        &std::collections::BTreeSet::from([7]),
        section.offset(),
    );
    assert_eq!(stored_edges(&scan, 7), Some((Some(vec![12]), None)));
    assert_eq!(stored_edges(&scan, 8), None);
    let order = [feature(4), feature(7)];
    let names = Names::new(&scan, order.iter());
    let mut selection = selections::unread::<cadmpeg_ir::design::selection::Ordered>();
    let mut losses = Vec::new();
    project_edges(&scan, &feature(7), &names, &mut losses, 7, &mut selection);
    assert!(matches!(selection.picks, Picks::Unread));
    assert_eq!(
        losses.first().expect("unresolved edge").code,
        CreoLossCode::FeatureBlendEdgesUnresolved.kind()
    );
}

#[test]
fn stored_size_scales_to_millimetres() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.principal_unit = Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond);
    let mut losses = Vec::new();
    let size = constant_size(
        &scan,
        RoundDimensionRadius::Constant(cadmpeg_ir::scalar::PositiveReal::new(0.5).expect("radius")),
        &feature(7),
        &mut losses,
    )
    .expect("scaled");
    assert!((size.get() - 12.7).abs() < 1e-12);
    assert!(losses.is_empty());
    let huge = RoundDimensionRadius::Constant(
        cadmpeg_ir::scalar::PositiveReal::new(f64::MAX).expect("finite"),
    );
    assert_eq!(constant_size(&scan, huge, &feature(7), &mut losses), None);
    assert_eq!(
        losses.first().expect("overflow loss").code,
        CreoLossCode::FeatureBlendSizeUnresolved.kind()
    );
}

const BOUNDARIES: &[u8] = b"\xe0\x00contours\0\xf8\x02\xf7\x44\xfb\xe2\
    \xe0\x01p_srf\0\x0a\xe0\x01srf_id\0\x0a\
    \xe0\x00removed\0\xf8\x01\xf7\x46\xfb\xe2\
    \xe0\x01edges\0\xf8\x01\x0c\xe0\x01first_edge_id\0\x0c\
    \xe0\x01trv\0\x01\xe0\x01prev_cntr_id\0\xf6\
    \xe0\x02envlp\0\xf9\x02\x02\x18\xe6\
    \xe0\x00inserted\0\xf2\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\
    \x14\x14\x01\xf6\x18\xe6\
    \xf3\xf7\x44\xe2\x0b\x0b\xf8\x01\xf7\x46\xfb\xe2\xf7\x48\
    \x0c\x0c\x01\xf6\x18\xe6\
    \xf2\xf7\x47\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\
    \x15\x15\x01\xf6\x18\xe6\xf4\x04\xf7\x49\xe1";

fn projected_sources(stored: Option<u8>, boundaries: &[u8]) -> (Selection<Ordered>, Vec<LossNote>) {
    let mut payload = b"\x07\x90\x01\xe3\xf6\x83\x91\xe1".to_vec();
    payload.extend_from_slice(boundaries);
    if let Some(id) = stored {
        payload.extend_from_slice(b"\xe0\x00edge_refs\0\xf8\x01\xf7\x50\xfb\xe2\xf7\x51");
        payload.extend_from_slice(&[id, 1, 0xe1]);
    }
    let bytes = crate::test_support::build_prt("test", &[("AllFeatur", payload)]);
    let mut scan = crate::container::scan_bytes_ok(bytes);
    let section = scan
        .framing
        .sections
        .iter()
        .find(|section| section.name() == "AllFeatur")
        .expect("section");
    scan.features.rows = crate::feature::rows::rows(
        section_region(&scan.framing.data, section).expect("payload"),
        &std::collections::BTreeSet::from([7]),
        section.offset(),
    );
    scan.curves.topology_rows.extend([
        crate::test_support::curve_topology_row(12, 4, [10, 11]),
        crate::test_support::curve_topology_row(13, 4, [10, 11]),
    ]);
    let order = [feature(4), feature(7)];
    let names = Names::new(&scan, order.iter());
    let mut edges = input_edges(&scan, &feature(7), &[13], &names).expect("prior selection");
    let mut losses = Vec::new();
    project_edges(&scan, &feature(7), &names, &mut losses, 7, &mut edges);
    (edges, losses)
}

fn native_edges(edges: &Selection<Ordered>) -> Vec<cadmpeg_ir::design::names::NativeName> {
    let Picks::Named(picks) = &edges.picks else {
        panic!("named edges");
    };
    picks
        .as_slice()
        .iter()
        .filter_map(|pick| pick.native.clone())
        .collect()
}

#[test]
fn boundary_selection_charges_one_assumption_and_stored_selection_charges_none() {
    let (inferred, losses) = projected_sources(None, BOUNDARIES);
    assert_eq!(native_edges(&inferred), [super::super::names::native(12)]);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [CreoLossCode::FeatureBlendEdgesInferred.kind()]
    );
    let (stored, losses) = projected_sources(Some(12), BOUNDARIES);
    assert_eq!(native_edges(&stored), [super::super::names::native(12)]);
    assert!(losses.is_empty());
}

#[test]
fn contradictory_boundaries_keep_the_stored_input_edge_and_charge_a_conflict() {
    let (edges, losses) = projected_sources(Some(13), BOUNDARIES);
    assert_eq!(native_edges(&edges), [super::super::names::native(13)]);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [CreoLossCode::FeatureBlendEdgesConflict.kind()]
    );
    let (edges, losses) = projected_sources(Some(13), b"");
    assert_eq!(native_edges(&edges), [super::super::names::native(13)]);
    assert!(losses.is_empty());
}

#[test]
fn no_readable_source_clears_the_old_selection_and_charges_unresolved() {
    for bytes in [
        b"".as_slice(),
        BOUNDARIES
            .get(..BOUNDARIES.len().checked_sub(8).expect("cutoff"))
            .expect("prefix"),
    ] {
        let (edges, losses) = projected_sources(None, bytes);
        assert!(matches!(edges.picks, Picks::Unread));
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [CreoLossCode::FeatureBlendEdgesUnresolved.kind()]
        );
    }
}

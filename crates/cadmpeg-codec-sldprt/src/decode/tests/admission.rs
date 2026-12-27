// SPDX-License-Identifier: Apache-2.0
//! Container admission, strict-mode, and resource-limit decode tests.

use std::io::Cursor;

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::add_solidworks_version;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::container::synthetic_sldprt;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::ir::strict_options;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[track_caller]
fn assert_service_decodes(source: Vec<u8>, mut options: DecodeOptions) {
    options.policy = cadmpeg_core::decode::DecodePolicy::service();
    SldprtCodec
        .decode(&mut Cursor::new(source), &options)
        .expect("decode the fixture");
}

#[test]
fn neutral_brep_constructor_refuses_entity_limit_before_insertion() {
    use cadmpeg_core::decode::ResourceDimension;

    let source = sldprt_with_body(&triangle_body());
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 2;
    let error = SldprtCodec
        .decode(&mut Cursor::new(source.clone()), &options)
        .expect_err("neutral B-rep constructor must be admitted");
    assert!(
        matches!(error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities),
        "{error:?}"
    );

    assert_service_decodes(source, options);
}

#[test]
fn decode_refuses_when_max_entities_is_zero_before_ir_build() {
    use cadmpeg_core::decode::ResourceDimension;

    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 0;
    let error = SldprtCodec
        .decode(&mut Cursor::new(synthetic_sldprt()), &options)
        .expect_err("max_entities=0 must refuse at container admission");
    assert!(
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
        ),
        "{error:?}"
    );
}

#[test]
fn decode_keeps_container_stream_and_model_entity_admission_additive() {
    use cadmpeg_core::decode::ResourceDimension;

    let fixture = sldprt_with_body_and_history(&triangle_body());
    let scan = crate::test_support::container::scan(&fixture);
    let container_entities = scan.blocks.len()
        + scan.compound_streams.len()
        + scan.directory.len()
        + scan.cache_cells.len();
    let stream_entities = crate::decode::active_body_streams(&scan).len();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(fixture.clone()), &DecodeOptions::default())
        .expect("decode triangle body");
    let ir = decoded.ir();
    let design_entities = ir.design.entity_count() + ir.design.scopes.len();
    let model_entities = ir.entity_count() - design_entities;
    assert!(container_entities > 0);
    assert!(stream_entities > 0);
    assert!(model_entities > 0);
    assert!(design_entities > 0);

    let refusal = |max_entities: usize| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = cadmpeg_core::decode::u64_from_index(max_entities);
        SldprtCodec
            .decode(&mut Cursor::new(fixture.clone()), &options)
            .expect_err("container, stream, model, and design cardinalities must remain additive")
    };
    let refused_entities = |error: &cadmpeg_ir::DecodeFailure| {
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
        )
    };
    let previous_undercount = (container_entities + stream_entities).max(model_entities);
    let error = refusal(previous_undercount);
    assert!(refused_entities(&error), "{error:?}");
    let error =
        refusal(container_entities + stream_entities + model_entities + design_entities - 1);
    assert!(refused_entities(&error), "{error:?}");

    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = cadmpeg_core::decode::u64_from_index(
        container_entities + stream_entities + model_entities + design_entities,
    );
    SldprtCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect("the exact additive entity limit must admit the fixture");
}

#[test]
fn the_appearance_of_a_material_counts_against_the_entity_limit() {
    use crate::test_support::parasolid;
    use cadmpeg_core::decode::{u64_from_index, ResourceDimension};

    let mut body = parasolid::triangle_sheet(&[parasolid::owned_triangle(0, 700, 0.0)]);
    parasolid::face_color_definition(&mut body);
    parasolid::record_face_color(&mut body, 700, 10, 900, [0.25, 0.5, 0.75]);
    let fixture = crate::test_support::appearance::sldprt_with_body_and_material(
        &body.stream_body(),
        "Steel",
        [32, 64, 128],
    );
    let scan = crate::test_support::container::scan(&fixture);
    let decode = |max_entities: u64| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = max_entities;
        SldprtCodec.decode(&mut Cursor::new(&fixture), &options)
    };
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&fixture), &DecodeOptions::default())
        .expect("decode a body with a material");
    let ir = decoded.ir();
    assert!(!ir.model.appearances.is_empty());
    assert!(!ir.model.appearance_bindings.is_empty());
    let entities = scan.blocks.len()
        + scan.compound_streams.len()
        + scan.directory.len()
        + scan.cache_cells.len()
        + crate::decode::active_body_streams(&scan).len()
        + ir.entity_count()
        + ir.design.scopes.len();
    decode(u64_from_index(entities)).expect("the exact limit admits the fixture");
    let error = decode(u64_from_index(entities - 1)).expect_err("one entity over the limit");
    assert!(
        matches!(
            &error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
        ),
        "{error:?}"
    );
}

#[test]
fn strict_accepts_operator_requested_container_only() {
    let fixture = synthetic_sldprt();
    let mut options = strict_options();
    options.demand = cadmpeg_core::decode::DecodeDepth::Container.into();
    SldprtCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect("strict container-only decode is accepted");
}

#[test]
fn a_container_decode_states_no_model_record() {
    for fixture in [
        crate::test_support::container::sldprt_with_body_and_envelope(&triangle_body()),
        sldprt_with_body_and_history(&triangle_body()),
    ] {
        let full = SldprtCodec
            .decode(&mut Cursor::new(&fixture), &DecodeOptions::default())
            .expect("full decode");
        assert!(full.ir().entity_count() > 0);
        let container = SldprtCodec
            .decode(
                &mut Cursor::new(&fixture),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("container decode");
        for class in ArenaClass::ALL {
            assert_eq!(container.ir().populated_arena(class), None, "{class}");
        }
        assert!(container.ir().source.is_some());
    }
}

#[test]
fn a_pinned_decode_admits_unrepresentable_geometry_and_records_its_loss_codes() {
    use crate::loss::SldprtLossCode;
    use cadmpeg_ir::report::loss::LossTaxonomy;

    let fixture = synthetic_sldprt();

    let salvaged = SldprtCodec
        .decode(&mut Cursor::new(fixture.clone()), &DecodeOptions::default())
        .expect("salvage decode keeps the partial result");
    assert!(!salvaged.report().geometry_transferred());
    assert!(salvaged
        .report()
        .losses
        .iter()
        .any(|note| note.code.taxonomy() == LossTaxonomy::GeometryNotTransferred));
    assert!(salvaged
        .report()
        .losses
        .iter()
        .any(|note| note.code.taxonomy() == LossTaxonomy::TopologyNotTransferred));
    let pinned = SldprtCodec
        .decode(&mut Cursor::new(fixture), &strict_options())
        .expect("no SLDPRT code pins a strict floor");
    assert!(pinned
        .report()
        .losses
        .iter()
        .any(|note| note.code == SldprtLossCode::GeometryParasolidNotTransferred.kind()));
}

#[test]
fn a_pinned_decode_keeps_a_partition_whose_entity_records_build_no_geometry() {
    use crate::loss::SldprtLossCode;
    use cadmpeg_ir::unknown::part::{gives_up, record_undecoded_kind};

    let mut body = crate::test_support::parasolid::entity51(1, 10, 0, &[]);
    body.extend([0; 8]);
    let mut fixture = outer_header();
    fixture.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &body),
    ));
    add_solidworks_version(&mut fixture, 13100);

    let salvaged = SldprtCodec
        .decode(&mut Cursor::new(fixture.clone()), &DecodeOptions::default())
        .expect("a salvage decode admits the given-up partition");
    assert!(!salvaged.report().geometry_transferred());
    let losses = &salvaged.report().losses;
    assert!(!losses.iter().any(|note| [
        SldprtLossCode::GeometryParasolidNotTransferred.kind(),
        SldprtLossCode::TopologyGraphNotTransferred.kind()
    ]
    .contains(&note.code)));
    let [site] = losses
        .iter()
        .filter(|note| gives_up(&note.code))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one give-up names the partition site: {losses:#?}");
    };
    assert_eq!(site.code, record_undecoded_kind());
    assert!(site.message.starts_with("part parasolid-site "));
    assert!(!site.message.contains("sldprt:file:"));

    let pinned = SldprtCodec
        .decode(&mut Cursor::new(fixture), &strict_options())
        .expect("a pinned decode keeps a partition it does not build");
    assert!(pinned
        .report()
        .losses
        .iter()
        .any(|note| note.code == record_undecoded_kind()));
}

#[test]
fn strict_accepts_tolerable_gauge_substitution_geometry() {
    let mut fixture = sldprt_with_body_and_history(&triangle_body());
    add_solidworks_version(&mut fixture, 13100);
    let strict = SldprtCodec
        .decode(&mut Cursor::new(fixture), &strict_options())
        .expect("strict decode accepts a tolerable-loss geometry result");
    assert!(strict.report().geometry_transferred());
    assert!(strict
        .report()
        .losses
        .iter()
        .all(|note| !strict_options().strictness.refuses(note, false)));
}

#[test]
fn a_pinned_decode_admits_and_reports_a_residual_parasolid_schema() {
    use crate::loss::SldprtLossCode;

    let mut fixture = outer_header();
    fixture.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_TEST_1_9999", &triangle_body()),
    ));
    add_solidworks_version(&mut fixture, 13100);

    let salvaged = SldprtCodec
        .decode(&mut Cursor::new(fixture.clone()), &DecodeOptions::default())
        .expect("salvage decode admits the residual kernel layer");
    assert!(salvaged.report().geometry_transferred());
    assert!(salvaged.report().losses.iter().any(|note| {
        note.code == SldprtLossCode::KernelDialectUnverified.kind()
            && note.message.contains("SCH_TEST_1_9999")
    }));

    let pinned = SldprtCodec
        .decode(&mut Cursor::new(fixture), &strict_options())
        .expect("a residual kernel layer pins no strict floor");
    assert!(pinned
        .report()
        .losses
        .iter()
        .any(|note| note.code == SldprtLossCode::KernelDialectUnverified.kind()));
}

#[test]
fn configuration_source_index_allocation_rejects_exhaustion() {
    let mut used = std::collections::HashSet::from([u32::MAX]);
    let mut next = u32::MAX;
    let error = crate::writer::reserve_configuration_index(&mut used, &mut next).unwrap_err();
    assert!(matches!(error, cadmpeg_core::CodecError::NotImplemented(_)));
}

mod projections;

mod chart_parameters;
mod surface_solver;

#[test]
fn an_embedded_document_body_is_not_an_active_body_stream() {
    let body = crate::test_support::parasolid::triangle_body();
    let mut fixture = sldprt_with_body(&body);
    fixture.extend(make_block(
        0x20,
        "ImportedComp/Pin.SLDPRT",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &body),
    ));
    let scan = crate::test_support::container::scan(&fixture);
    let streams = crate::decode::active_body_streams(&scan);
    assert_eq!(streams.len(), 1);
    assert_eq!(
        streams[0].source_stream().as_str(),
        "Contents/Config-0-Partition"
    );
}

fn untyped_marks(
    source: Vec<u8>,
    depth: cadmpeg_core::decode::DecodeDepth,
) -> Vec<(String, Vec<ArenaClass>)> {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &options)
        .expect("decode");
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(result);
    decoded
        .source_fidelity()
        .retained_records()
        .iter()
        .filter(|(_, record)| !record.untyped().is_empty())
        .map(|(id, record)| {
            (
                id.as_str().to_owned(),
                record.untyped().iter().copied().collect(),
            )
        })
        .collect()
}

#[test]
fn a_body_stream_kept_without_decoding_is_untyped_model_content() {
    assert_eq!(
        untyped_marks(
            sldprt_with_body(&triangle_body()),
            cadmpeg_core::decode::DecodeDepth::Container
        ),
        [("sldprt:file:block#8".to_owned(), vec![ArenaClass::Model])]
    );
}

#[test]
fn only_a_record_of_unknown_content_family_is_untyped_after_a_full_decode() {
    let source = sldprt_with_body(&triangle_body());
    assert!(untyped_marks(source.clone(), cadmpeg_core::decode::DecodeDepth::default()).is_empty());
    let mut with_opaque = source;
    with_opaque.extend(make_block(
        0x41,
        "Contents/Opaque",
        b"\x01\x02 not a known payload",
    ));
    let marked = untyped_marks(with_opaque, cadmpeg_core::decode::DecodeDepth::default());
    assert_eq!(marked.len(), 1, "{marked:?}");
    assert_eq!(marked[0].1, [ArenaClass::Model, ArenaClass::Design]);
}

// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{names, scope, Document, Stated, SCOPE, STREAM};
use crate::design_v11::parameters::OwnerPlace;
use crate::records::feature::mesh_sources::DesignMeshSource;
use crate::records::feature::scope::DesignFeatureKind;
use crate::test_support::real;

const BODY: u32 = 80;

/// A mesh operation whose source group lists `bodies`.
fn document(settings: DesignMeshSettings, bodies: &[u32]) -> Document {
    let mut scope = scope(DesignFeatureKind::native(settings.scope_kind()));
    scope.mesh_operation = Some(DesignMeshOperation {
        prefix_word: None,
        input_geometry: Some(20),
        output_geometry: Some(30),
        settings,
        deviations: Vec::new(),
    });
    scope.mesh_sources = vec![DesignMeshSource {
        wrapper: None,
        group: Some(8),
        declared_count: u32::try_from(bodies.len()).ok(),
        members: bodies.iter().map(|body| body + 100).collect(),
        bodies: bodies.to_vec(),
        complete: true,
    }];
    Document::new([scope])
}

/// Give the last parameter of `document` the owner record `record`.
fn place(mut document: Document, record: u32) -> Document {
    let ordinal = document.parameters.len() - 1;
    let native = format!("{STREAM}:design-parameter#{ordinal}");
    document.parameters[ordinal].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        OwnerPlace {
            list: (STREAM.to_owned(), SCOPE),
            ordinal: u32::try_from(ordinal).unwrap(),
            owner_index: record,
            evaluated: real(0.0),
        },
    );
    document
}

/// A reduce that selects `target`. Its tolerance is 0.1 mm, its proportion
/// 25 percent and its face count 100.
fn reduce(target: u32) -> Document {
    let settings = DesignMeshSettings::Reduce {
        tolerance_owner: Some(11),
        distribution: 1,
        proportion_owner: Some(12),
        target,
        face_count_owner: Some(13),
    };
    let document = document(settings, &[BODY]);
    let document = place(
        document.parameter("Tolerance", LENGTH, ParameterValue::Number(real(0.1))),
        11,
    );
    let document = place(
        document.parameter("Proportion", REAL, ParameterValue::Number(real(25.0))),
        12,
    );
    place(
        document.parameter(
            "Face Count",
            ValueKind::Integer,
            ParameterValue::Integer(100),
        ),
        13,
    )
}

fn feature(stated: &Stated) -> &MeshFeature {
    let FeatureOperation::Mesh(mesh) = &stated.operation else {
        panic!("expected a mesh operation")
    };
    mesh
}

fn keys(options: &NativeOptions) -> Vec<&str> {
    options
        .keys()
        .map(cadmpeg_ir::design::names::CodecName::as_str)
        .collect()
}

#[test]
fn a_reduce_states_the_selected_target_and_keeps_the_other_two() {
    for (target, settings) in [
        (0, ["f3d:face_count", "f3d:mesh_reduce_percentage"]),
        (1, ["f3d:face_count", "f3d:tolerance"]),
        (2, ["f3d:mesh_reduce_percentage", "f3d:tolerance"]),
    ] {
        let document = reduce(target);
        let stated = document.stated();
        assert!(stated.complete());
        let mesh = feature(&stated);
        assert_eq!(names(&mesh.source), [i64::from(BODY)]);
        let id = |at: usize| document.parameters[at].id.clone();
        let expected = match target {
            0 => ReduceTarget::Deviation(Dimension::Parameter(id(0))),
            1 => ReduceTarget::Proportion(Dimension::Literal(Fraction::new(0.25).unwrap())),
            _ => ReduceTarget::FaceCount(Dimension::Parameter(id(2))),
        };
        assert_eq!(
            mesh.kind,
            MeshKind::Reduce {
                target: Some(expected)
            }
        );
        assert_eq!(keys(&mesh.source_settings), settings);
        assert_eq!(
            mesh.native_options[&cadmpeg_ir::codec_name!("f3d:mesh_distribution")],
            selector(1)
        );
    }
}

#[test]
fn a_reduce_of_an_unknown_target_or_without_its_owner_leaves_the_target_out() {
    let unknown = reduce(3).stated();
    assert!(unknown.marked && unknown.lost("the reduction target"));
    assert_eq!(
        feature(&unknown).native_options[&cadmpeg_ir::codec_name!("f3d:mesh_reduce_target")],
        selector(3)
    );
    let settings = DesignMeshSettings::Reduce {
        tolerance_owner: None,
        distribution: 0,
        proportion_owner: None,
        target: 0,
        face_count_owner: None,
    };
    let unowned = document(settings, &[BODY]).stated();
    assert!(unowned.marked && unowned.lost("the reduction target"));
    assert_eq!(feature(&unowned).kind, MeshKind::Reduce { target: None });
}

#[test]
fn a_smooth_states_a_smoothness_from_zero_to_one() {
    let smooth = |value: f64| {
        let settings = DesignMeshSettings::Smooth {
            smoothness_owner: Some(11),
        };
        place(
            document(settings, &[BODY]).parameter(
                "Smoothness",
                REAL,
                ParameterValue::Number(real(value)),
            ),
            11,
        )
    };
    let read = smooth(0.5);
    let stated = read.stated();
    assert!(stated.complete());
    assert_eq!(
        feature(&stated).kind,
        MeshKind::Smooth {
            smoothness: Some(Dimension::Parameter(read.parameters[0].id.clone()))
        }
    );
    let outside = smooth(50.0).stated();
    assert!(outside.marked && outside.lost("the smoothness"));
    assert_eq!(
        feature(&outside).kind,
        MeshKind::Smooth { smoothness: None }
    );
    assert_eq!(keys(&feature(&outside).native_options), ["f3d:smoothness"]);
}

#[test]
fn a_reverse_normals_and_a_remove_state_each_source_body() {
    for (settings, kind) in [
        (DesignMeshSettings::ReverseNormals, MeshKind::ReverseNormals),
        (DesignMeshSettings::Remove, MeshKind::Remove),
    ] {
        let stated = document(settings, &[BODY, 81]).stated();
        assert!(stated.complete());
        assert_eq!(names(&feature(&stated).source), [80, 81]);
        assert_eq!(feature(&stated).kind, kind);
    }
}

#[test]
fn an_incomplete_source_group_and_a_nonstandard_field_are_reported() {
    let mut document = document(DesignMeshSettings::Remove, &[BODY, 0]);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.mesh_sources[0].complete = false;
    let stated = document.stated();
    assert!(stated.marked && stated.lost("every source mesh body"));
    assert_eq!(names(&feature(&stated).source), [i64::from(BODY)]);

    let scope = &mut document.records.design_parameter_scopes[0];
    scope.mesh_sources[0].complete = true;
    let operation = scope.mesh_operation.as_mut().unwrap();
    operation.deviations = vec![("zero byte".to_owned(), 1)];
    let stated = document.stated();
    assert!(stated.marked && stated.lost("the nonstandard scope fields"));
}

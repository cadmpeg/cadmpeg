// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{
    datum, entity, group, names, noted_with, picks, place_last_parameter, reference, scope,
    work_plane, Document, Stated,
};
use crate::records::feature::mesh_sources::DesignMeshSource;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::real;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};

const BODY: u32 = 80;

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
        selections: vec![Some(WHOLE_BODY); bodies.len()],
        complete: true,
    }];
    Document::new([scope])
}

fn place(document: Document, record: u32) -> Document {
    place_last_parameter(document, record, 0.0)
}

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
fn a_source_member_of_another_selection_form_keeps_the_feature_native() {
    let whole = document(DesignMeshSettings::Remove, &[BODY]).stated();
    assert!(whole.noted(F3dLossCode::MeshSourceWholeBodyAssumed));
    for selection in [None, Some([1, 3]), Some([2, 2])] {
        let mut document = document(DesignMeshSettings::Remove, &[BODY, 81]);
        let scope = &mut document.records.design_parameter_scopes[0];
        scope.mesh_sources[0].selections[1] = selection;
        let stated = document.stated();
        assert!(!matches!(stated.operation, FeatureOperation::Mesh(_)));
        assert!(stated.lost("the part of a mesh body that a source member selects"));
        assert!(!stated.noted(F3dLossCode::MeshSourceWholeBodyAssumed));
    }
}

#[test]
fn a_face_count_target_states_an_integer_parameter() {
    let mut document = reduce(2);
    document.parameters[2].kind = Some(REAL);
    document.parameters[2].value = Some(ParameterValue::Number(real(100.0)));
    let native = document.parameters[2].native_ref.clone().unwrap();
    document.places.get_mut(native.as_str()).unwrap().evaluated = real(100.0);
    let unread = document.stated();
    assert!(unread.lost("the reduction target"));

    let reduce = Feature {
        id: document.id(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: unread.operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: cadmpeg_ir::native::native_record_id(
            document.records.design_parameter_scopes[0].id.clone(),
        ),
    };
    pattern::type_counts(
        &[reduce],
        &document.records.design_parameter_scopes,
        &mut document.parameters,
        &document.places,
    );
    assert_eq!(
        document.parameters[2].value,
        Some(ParameterValue::Integer(100))
    );
    let stated = document.stated();
    assert_eq!(
        feature(&stated).kind,
        MeshKind::Reduce {
            target: Some(ReduceTarget::FaceCount(Dimension::Parameter(
                document.parameters[2].id.clone()
            )))
        }
    );
}

fn number(document: Document, role: &str, kind: ValueKind, value: f64, record: u32) -> Document {
    let document = document.parameter(role, kind, ParameterValue::Number(real(value)));
    place_last_parameter(document, record, value)
}

fn option<'a>(options: &'a NativeOptions, name: &str) -> Option<&'a NativeOption> {
    options
        .iter()
        .find_map(|(key, option)| (key.as_str() == name).then_some(option))
}

fn bound(document: &Document, at: usize) -> cadmpeg_ir::design::ids::ParameterId {
    document.parameters[at].id.clone()
}

/// A remesh to a density of 0.3 or, with `target` 1, to an edge length.
fn remesh(target: u32, edge_length: f64, shape: Option<f64>) -> Document {
    let settings = DesignMeshSettings::Remesh {
        density_owner: (target == BY_DENSITY).then_some(11),
        preserve_sharp_edges: true,
        distribution: u32::from(shape.is_none()),
        shape_preservation_owner: shape.map(|_| 13),
        preserve_boundaries: false,
        edge_length_owner: (target != BY_DENSITY).then_some(12),
        target,
    };
    let document = document(settings, &[BODY]);
    let document = if target == BY_DENSITY {
        number(document, "Density", REAL, 0.3, 11)
    } else {
        number(document, "Target Edge Length", LENGTH, edge_length, 12)
    };
    match shape {
        Some(shape) => number(document, "Shape Preservation", REAL, shape, 13),
        None => document,
    }
}

#[test]
fn a_remesh_states_its_edge_length_or_keeps_its_density() {
    let document = remesh(BY_EDGE_LENGTH, 5.0, Some(0.5));
    let stated = document.stated();
    assert!(stated.complete());
    let mesh = feature(&stated);
    assert_eq!(
        mesh.kind,
        MeshKind::Remesh {
            edge_length: Some(Dimension::Parameter(bound(&document, 0))),
            shape: Some(Dimension::Parameter(bound(&document, 1))),
        }
    );
    for (name, value) in [
        ("f3d:mesh_distribution", selector(0)),
        ("f3d:mesh_remesh_target", selector(1)),
        ("f3d:mesh_preserve_sharp_edges", flag(1)),
        ("f3d:mesh_preserve_boundaries", flag(0)),
    ] {
        assert_eq!(option(&mesh.native_options, name), Some(&value), "{name}");
    }

    let document = remesh(BY_DENSITY, 0.0, None);
    let stated = document.stated();
    assert!(stated.complete());
    let mesh = feature(&stated);
    assert_eq!(
        mesh.kind,
        MeshKind::Remesh {
            edge_length: None,
            shape: None,
        }
    );
    assert_eq!(
        option(&mesh.native_options, "f3d:mesh_density"),
        Some(&NativeOption::Real(Dimension::Parameter(bound(
            &document, 0
        ))))
    );
}

/// A combine of the target body with two tool bodies in two groups.
fn combine(operation: u32, algorithm: Option<u32>, keep_tools: u8) -> Document {
    let settings = DesignMeshSettings::Combine {
        operation,
        algorithm,
        keep_tools,
    };
    let mut document = document(settings, &[BODY]);
    let sources = &mut document.records.design_parameter_scopes[0].mesh_sources;
    for body in [92, 91] {
        sources.push(DesignMeshSource {
            group: Some(body + 200),
            declared_count: Some(1),
            members: vec![body + 100],
            bodies: vec![body],
            selections: vec![Some(WHOLE_BODY)],
            complete: true,
            ..Default::default()
        });
    }
    document
}

#[test]
fn a_combine_states_its_target_its_tools_in_order_and_its_operation() {
    for (operation, expected) in [
        (0, Some(BooleanOp::Join)),
        (1, Some(BooleanOp::Cut)),
        (2, Some(BooleanOp::Intersect)),
        (3, None),
    ] {
        for algorithm in [Some(1), None] {
            let stated = combine(operation, algorithm, 1).stated();
            assert!(stated.complete());
            assert_eq!(
                stated.noted(F3dLossCode::MeshCombineVersionAssumed),
                algorithm.is_none()
            );
            assert_eq!(
                noted_with(
                    &stated,
                    F3dLossCode::FeatureDesignOperandNative,
                    "the combine operation has the stored selector"
                ),
                expected.is_none()
            );
            let mesh = feature(&stated);
            assert_eq!(names(&mesh.source), [i64::from(BODY)]);
            let MeshKind::Combine { tools, op } = &mesh.kind else {
                panic!("expected a combine")
            };
            assert_eq!(names(tools), [92, 91]);
            assert_eq!(*op, expected);
            assert_eq!(
                option(&mesh.native_options, "f3d:mesh_combine_operation"),
                expected.is_none().then(|| selector(operation)).as_ref()
            );
            assert_eq!(
                option(&mesh.native_options, "f3d:mesh_combine_algorithm"),
                algorithm.map(selector).as_ref()
            );
            assert_eq!(
                option(&mesh.native_options, "f3d:mesh_combine_keep_tools"),
                Some(&flag(1))
            );
        }
    }
}

/// A plane cut whose construction group 100 selects the work plane 601.
fn plane_cut(cut: u32, fill: u32, side: u8, matrix: [f64; 16]) -> Document {
    let settings = DesignMeshSettings::PlaneCut {
        cut,
        matrix: matrix.map(real),
        fill,
        side,
        plane_group: Some(100),
        output_group: None,
    };
    let mut document = document(settings, &[BODY]);
    document
        .records
        .design_parameter_scopes
        .push(work_plane(601));
    document
        .groups([group(2, 100, &[101], DesignOperandRole::BODIES_A)])
        .entities([entity(101, 600, None)])
}

#[test]
fn a_plane_cut_states_its_plane_its_kept_side_and_its_fill() {
    for (cut, side, expected) in [
        (0, 0, MeshCut::Trim { flip: Some(false) }),
        (0, 1, MeshCut::Trim { flip: Some(true) }),
        (1, 0, MeshCut::SplitBodies),
    ] {
        for (fill, closed) in [
            (0, Some(MeshFill::Open)),
            (1, Some(MeshFill::Minimal)),
            (2, None),
        ] {
            let stated = plane_cut(cut, fill, side, IDENTITY).stated();
            assert!(stated.complete());
            assert!(!stated.noted(F3dLossCode::MeshCutSideAssumed));
            assert_eq!(
                noted_with(
                    &stated,
                    F3dLossCode::FeatureDesignOperandNative,
                    "the fill has the stored selector"
                ),
                closed.is_none()
            );
            let mesh = feature(&stated);
            assert_eq!(names(&mesh.source), [i64::from(BODY)]);
            let MeshKind::PlaneCut {
                plane: Some(plane),
                cut: Some(cut),
                fill: held,
            } = &mesh.kind
            else {
                panic!("expected a plane cut")
            };
            assert_eq!(
                picks(reference(&plane.inputs[0]))[0].target,
                datum(&work_plane(601))
            );
            assert!(plane.resolved.is_some());
            assert_eq!(*cut, expected);
            assert_eq!(*held, closed);
            assert_eq!(
                option(&mesh.native_options, "f3d:mesh_fill_type"),
                closed.is_none().then(|| selector(fill)).as_ref()
            );
            assert_eq!(option(&mesh.native_options, "f3d:plane_cut_matrix"), None);
        }
    }
}

/// The stored matrix moves the selected plane by a rule that is not read.
#[test]
fn a_moved_cutting_plane_is_no_neutral_plane() {
    let mut matrix = IDENTITY;
    matrix[11] = 2.5;
    let stated = plane_cut(0, 1, 0, matrix).stated();
    assert!(stated.marked && stated.lost("the cutting plane, which the stored matrix moves"));
    assert!(!stated.noted(F3dLossCode::MeshCutSideAssumed));
    let mesh = feature(&stated);
    assert!(matches!(mesh.kind, MeshKind::PlaneCut { plane: None, .. }));
    let Some(NativeOption::List(components)) = option(&mesh.native_options, "f3d:plane_cut_matrix")
    else {
        panic!("expected the matrix")
    };
    assert_eq!(components.len(), 16);
    assert_eq!(
        components[11],
        NativeOption::Real(Dimension::Literal(real(2.5)))
    );
    let Some(NativeOption::OrderedSelection(plane)) =
        option(&mesh.native_options, "f3d:plane_cut_plane")
    else {
        panic!("expected the selected plane")
    };
    assert_eq!(picks(plane)[0].target, datum(&work_plane(601)));
}

#[test]
fn the_kept_side_of_a_plane_that_is_no_work_plane_is_assumed() {
    let mut moved = IDENTITY;
    moved[11] = 2.5;
    for (matrix, stands) in [(IDENTITY, true), (moved, false)] {
        for (side, flip) in [(0, false), (1, true)] {
            let mut trim = plane_cut(0, 1, side, matrix);
            trim.records.design_parameter_scopes.truncate(1);
            let stated = trim.stated();
            assert!(stated.noted(F3dLossCode::MeshCutSideAssumed));
            let MeshKind::PlaneCut { plane, cut, .. } = &feature(&stated).kind else {
                panic!("expected a plane cut")
            };
            assert_eq!(plane.is_some(), stands);
            assert_eq!(*cut, Some(MeshCut::Trim { flip: Some(flip) }));
        }
    }
    let mut unread = plane_cut(0, 1, 2, moved);
    unread.records.design_parameter_scopes.truncate(1);
    assert!(!unread.stated().noted(F3dLossCode::MeshCutSideAssumed));
    let mut split = plane_cut(1, 1, 0, IDENTITY);
    split.records.design_parameter_scopes.truncate(1);
    assert!(!split.stated().noted(F3dLossCode::MeshCutSideAssumed));
}

#[test]
fn a_selector_without_a_neutral_form_is_a_loss_that_names_it() {
    for (cut, side, text) in [
        (2, 0, "the cut has the stored selector 2"),
        (0, 2, "the kept side has the stored selector 2"),
    ] {
        let stated = plane_cut(cut, 1, side, IDENTITY).stated();
        assert!(noted_with(
            &stated,
            F3dLossCode::FeatureDesignOperandNative,
            text
        ));
    }
}

#[test]
fn a_remesh_without_its_parameters_names_the_value_of_its_target() {
    for (target, edge_length, operand) in [
        (BY_DENSITY, 0.0, "the density"),
        (2, 5.0, "the edge length"),
    ] {
        let mut unread = remesh(target, edge_length, None);
        unread.places.clear();
        assert!(unread.stated().lost(operand));
    }
}

#[test]
fn a_reduce_names_an_owner_of_another_target_that_holds_no_parameter() {
    let mut document = reduce(2);
    assert!(document.stated().complete());
    document.parameters.remove(0);
    let stated = document.stated();
    assert!(stated.marked && stated.lost("the tolerance"));
    assert!(matches!(
        feature(&stated).kind,
        MeshKind::Reduce {
            target: Some(ReduceTarget::FaceCount(_))
        }
    ));
}

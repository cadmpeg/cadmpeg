// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{
    datum, entity, group, names, noted_with, picks, place_last_parameter, reference, scope,
    work_plane, Document, Stated,
};
use crate::records::feature::mesh_sources::DesignMeshSource;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::real;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};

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
        selections: vec![Some(WHOLE_BODY); bodies.len()],
        complete: true,
    }];
    Document::new([scope])
}

/// Give the last parameter of `document` the owner record `record`.
fn place(document: Document, record: u32) -> Document {
    place_last_parameter(document, record, 0.0)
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

/// A null output reference keeps the mesh geometry, which the operation does
/// not state. A remove stores no geometry reference.
#[test]
fn an_operation_that_makes_no_mesh_is_reported() {
    let without_output = |mut document: Document| {
        let scope = &mut document.records.design_parameter_scopes[0];
        scope.mesh_operation.as_mut().unwrap().output_geometry = None;
        document.stated()
    };
    let smooth = DesignMeshSettings::Smooth {
        smoothness_owner: None,
    };
    for operation in [
        reduce(1),
        document(smooth, &[BODY]),
        document(DesignMeshSettings::ReverseNormals, &[BODY]),
    ] {
        assert!(!operation.stated().lost("the mesh that the operation makes"));
        let stated = without_output(operation);
        assert!(stated.marked && stated.lost("the mesh that the operation makes"));
        assert_eq!(names(&feature(&stated).source), [i64::from(BODY)]);
    }
    assert!(without_output(document(DesignMeshSettings::Remove, &[BODY])).complete());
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

/// The native parameter stores its count as a number.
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

#[test]
fn a_repair_keeps_its_rebuild_settings_as_options_only_where_it_rebuilds() {
    let repair = |method: u32| {
        let settings = DesignMeshSettings::Repair {
            density_owner: Some(11),
            offset_owner: Some(12),
            rebuild_mode: 2,
            method,
        };
        let document = number(document(settings, &[BODY]), "Density", REAL, 32.0, 11);
        number(document, "Offset", LENGTH, 1.0, 12)
    };
    let rebuild = [
        "f3d:mesh_rebuild_density",
        "f3d:mesh_rebuild_mode",
        "f3d:mesh_rebuild_offset",
    ];
    for method in 0..5 {
        let held = repair(method);
        let stated = held.stated();
        assert!(stated.complete());
        let mesh = feature(&stated);
        assert_eq!(mesh.kind, MeshKind::Repair);
        assert_eq!(
            option(&mesh.native_options, "f3d:mesh_repair_method"),
            Some(&selector(method))
        );
        let options = if method == REBUILD {
            assert!(mesh.source_settings.is_empty());
            &mesh.native_options
        } else {
            assert_eq!(mesh.native_options.len(), 1);
            &mesh.source_settings
        };
        assert!(rebuild.iter().all(|key| option(options, key).is_some()));
        assert_eq!(
            option(options, "f3d:mesh_rebuild_offset"),
            Some(&NativeOption::Length(Dimension::Parameter(bound(&held, 1))))
        );
    }
    let mut unread = repair(REBUILD);
    unread.places.clear();
    let stated = unread.stated();
    assert!(
        stated.marked && stated.lost("the rebuild density") && stated.lost("the rebuild offset")
    );
    let mut unread = repair(0);
    unread.places.clear();
    assert!(unread.stated().lost("the rebuild density"));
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

#[test]
fn a_remesh_reports_the_values_that_it_does_not_state() {
    let shape = remesh(BY_EDGE_LENGTH, 5.0, Some(50.0)).stated();
    assert!(shape.marked && shape.lost("the shape preservation"));
    assert!(option(&feature(&shape).native_options, "f3d:shape_preservation").is_some());
    let length = remesh(BY_EDGE_LENGTH, 0.0, None).stated();
    assert!(length.marked && length.lost("the edge length"));
    assert!(option(&feature(&length).native_options, "f3d:mesh_edge_length").is_some());
    let target = remesh(2, 5.0, None).stated();
    assert!(target.marked && target.lost("the remesh target"));
    assert!(option(&feature(&target).native_options, "f3d:mesh_edge_length").is_some());
    let mut unread = remesh(BY_DENSITY, 0.0, None);
    unread.places.clear();
    assert!(unread.stated().lost("the density"));
    let mut unread = remesh(2, 5.0, None);
    unread.places.clear();
    assert!(unread.stated().lost("the edge length"));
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

#[test]
fn a_combine_reports_an_unread_tool_and_a_result_in_another_component() {
    let mut document = combine(0, Some(0), 0);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.mesh_sources[1] = DesignMeshSource::default();
    let operation = scope.mesh_operation.as_mut().unwrap();
    operation.output_geometry = operation.input_geometry;
    let stated = document.stated();
    assert!(stated.marked && stated.lost("every one of the tool mesh bodies"));
    assert!(stated.lost("the component that receives the result"));
    let MeshKind::Combine { tools, .. } = &feature(&stated).kind else {
        panic!("expected a combine")
    };
    assert_eq!(names(tools), [91]);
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

#[test]
fn a_plane_cut_keeps_the_selectors_that_have_no_neutral_form() {
    let faces = plane_cut(2, 1, 0, IDENTITY).stated();
    assert!(noted_with(
        &faces,
        F3dLossCode::FeatureDesignOperandNative,
        "the cut has the stored selector 2"
    ));
    let mesh = feature(&faces);
    assert!(matches!(
        mesh.kind,
        MeshKind::PlaneCut {
            plane: Some(_),
            cut: None,
            fill: None
        }
    ));
    assert_eq!(
        option(&mesh.native_options, "f3d:mesh_cut_type"),
        Some(&selector(2))
    );
    assert_eq!(
        option(&mesh.source_settings, "f3d:mesh_fill_type"),
        Some(&selector(1))
    );

    let side = plane_cut(0, 1, 2, IDENTITY).stated();
    assert!(noted_with(
        &side,
        F3dLossCode::FeatureDesignOperandNative,
        "the kept side has the stored selector 2"
    ));
    let mesh = feature(&side);
    assert!(matches!(
        mesh.kind,
        MeshKind::PlaneCut {
            cut: Some(MeshCut::Trim { flip: None }),
            ..
        }
    ));
    assert_eq!(
        option(&mesh.native_options, "f3d:plane_cut_side"),
        Some(&selector(2))
    );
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
fn a_conversion_states_each_input_body_and_its_method() {
    for (method, expected) in [
        (3, MeshConversion::Faceted),
        (
            1,
            MeshConversion::Native(cadmpeg_core::nonblank_literal!("f3d:mesh_convert_method")),
        ),
    ] {
        let mut document = document(DesignMeshSettings::Convert { method }, &[BODY]);
        let scope = &mut document.records.design_parameter_scopes[0];
        let mut second = scope.mesh_sources[0].clone();
        second.bodies = vec![81];
        scope.mesh_sources.push(second);
        scope.mesh_operation.as_mut().unwrap().output_geometry = None;
        let stated = document.stated();
        assert!(stated.complete());
        let mesh = feature(&stated);
        assert_eq!(names(&mesh.source), [80, 81]);
        assert_eq!(
            option(&mesh.native_options, "f3d:mesh_convert_method"),
            (method != FACETED).then(|| selector(method)).as_ref()
        );
        assert_eq!(
            mesh.kind,
            MeshKind::Convert {
                method: Some(expected)
            }
        );
    }
}

#[test]
fn a_shell_and_a_separation_keep_their_values_under_a_native_kind() {
    let settings = DesignMeshSettings::Shell {
        thickness_owner: Some(11),
    };
    let shell = number(document(settings, &[BODY]), "Thickness", LENGTH, 2.0, 11);
    let stated = shell.stated();
    assert!(stated.complete());
    let mesh = feature(&stated);
    assert_eq!(names(&mesh.source), [i64::from(BODY)]);
    assert_eq!(
        mesh.kind,
        MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:MeshShell"))
    );
    assert_eq!(
        option(&mesh.native_options, "f3d:mesh_shell_thickness"),
        Some(&NativeOption::Length(Dimension::Parameter(bound(
            &shell, 0
        ))))
    );

    let settings = DesignMeshSettings::Separate {
        multiple_bodies: 0,
        keep_body: 1,
        separation: 1,
    };
    let mut separation = document(settings, &[BODY]);
    let scope = &mut separation.records.design_parameter_scopes[0];
    scope.mesh_operation.as_mut().unwrap().output_geometry = None;
    let stated = separation.stated();
    assert!(stated.complete());
    let mesh = feature(&stated);
    assert_eq!(
        mesh.kind,
        MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:MeshSeparate"))
    );
    for (name, value) in [
        ("f3d:mesh_separate_type", selector(1)),
        ("f3d:mesh_separate_multiple_bodies", flag(0)),
        ("f3d:mesh_separate_keep_body", flag(1)),
    ] {
        assert_eq!(option(&mesh.native_options, name), Some(&value), "{name}");
    }
}

fn located(value: u32) -> crate::records::identity::Located<u32> {
    crate::records::identity::Located { value, offset: 0 }
}

/// The stored fields of a generation with two bounds and no listed group.
fn face_groups_of_one_mesh() -> DesignMeshFaceGroups {
    DesignMeshFaceGroups {
        bound_owners: vec![Some(12), Some(13)],
        method_code: Some(located(1)),
        related_mesh: Some(located(30)),
        source_mesh: Some(located(20)),
        group_count: Some(located(0)),
        ..Default::default()
    }
}

/// A generation on `bodies` whose parameters have the owner records 12 and 13.
fn face_group_generation(stored: DesignMeshFaceGroups, bodies: &[u32]) -> Document {
    let mut scope = scope(DesignScopePayload::GenerateFaceGroups(Some(stored)));
    if !bodies.is_empty() {
        scope.mesh_sources = document(DesignMeshSettings::Remove, bodies)
            .records
            .design_parameter_scopes
            .remove(0)
            .mesh_sources
            .clone();
    }
    let document = Document::new([scope]);
    let document = number(document, "Boundary Tolerance", LENGTH, 0.01, 12);
    let mut document = number(document, "Another Bound", REAL, 0.02, 13);
    document.parameters[1].name = Some(cadmpeg_core::nonblank_literal!("d3"));
    document
}

#[test]
fn a_face_group_generation_reports_the_stored_facts_that_it_does_not_state() {
    let whole = face_groups_of_one_mesh();
    let without_output = DesignMeshFaceGroups {
        related_mesh: None,
        ..whole.clone()
    };
    let with_groups = DesignMeshFaceGroups {
        group_count: Some(located(2)),
        ..whole.clone()
    };
    let without_count = DesignMeshFaceGroups {
        group_count: None,
        ..whole.clone()
    };
    let with_unread_bound = DesignMeshFaceGroups {
        bound_owners: vec![Some(12), Some(13), Some(14)],
        ..whole.clone()
    };
    let with_foreign_bound = DesignMeshFaceGroups {
        bound_owners: vec![Some(12), Some(13), None],
        ..whole
    };
    for (stored, operand) in [
        (without_output, "the mesh that the operation makes"),
        (with_groups, "the face groups that the scope lists"),
        (without_count, "the face groups that the scope lists"),
        (with_unread_bound, "a bound of the face groups"),
        (with_foreign_bound, "a bound of the face groups"),
    ] {
        let stated = face_group_generation(stored, &[BODY]).stated();
        assert!(stated.marked && stated.lost(operand), "{operand}");
        let mesh = feature(&stated);
        assert_eq!(names(&mesh.source), [i64::from(BODY)]);
        assert_eq!(
            keys(&mesh.native_options),
            [
                "f3d:d3",
                "f3d:mesh_face_group_boundary_tolerance",
                "f3d:mesh_face_group_method",
            ]
        );
    }
}

#[test]
fn a_face_group_generation_keeps_its_bounds_under_a_native_kind() {
    let generation = |bodies: &[u32]| face_group_generation(face_groups_of_one_mesh(), bodies);
    let held = generation(&[BODY]);
    let stated = held.stated();
    assert!(stated.complete());
    let mesh = feature(&stated);
    assert_eq!(names(&mesh.source), [i64::from(BODY)]);
    assert_eq!(
        mesh.kind,
        MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:GenerateFaceGroups"))
    );
    assert_eq!(
        option(&mesh.native_options, "f3d:mesh_face_group_method"),
        Some(&selector(1))
    );
    assert_eq!(
        option(
            &mesh.native_options,
            "f3d:mesh_face_group_boundary_tolerance"
        ),
        Some(&NativeOption::Length(Dimension::Parameter(bound(&held, 0))))
    );
    assert_eq!(
        option(&mesh.native_options, "f3d:d3"),
        Some(&NativeOption::Real(Dimension::Parameter(bound(&held, 1))))
    );
    assert!(!matches!(
        generation(&[]).stated().operation,
        FeatureOperation::Mesh(_)
    ));
}

#[test]
fn an_incomplete_source_group_and_a_nonstandard_field_are_reported() {
    let mut document = document(DesignMeshSettings::Remove, &[BODY, 0]);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.mesh_sources[0].complete = false;
    let stated = document.stated();
    assert!(stated.marked && stated.lost("every one of the source mesh bodies"));
    assert_eq!(names(&feature(&stated).source), [i64::from(BODY)]);

    let scope = &mut document.records.design_parameter_scopes[0];
    scope.mesh_sources[0].complete = true;
    let operation = scope.mesh_operation.as_mut().unwrap();
    operation.deviations = vec![("zero byte".to_owned(), 1)];
    let stated = document.stated();
    assert!(stated.marked && stated.lost("the nonstandard scope fields"));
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

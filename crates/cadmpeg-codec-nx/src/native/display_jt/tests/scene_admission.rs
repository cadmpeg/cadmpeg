// SPDX-License-Identifier: Apache-2.0

fn base_node(
    id: String,
    element: &str,
    object_id: u32,
) -> crate::native::display_jt::DisplayJtBaseNodeData {
    crate::native::display_jt::DisplayJtBaseNodeData {
        id,
        element: element.into(),
        object_type_id: [0; 16].into(),
        object_id,
        version: 1,
        flags: 0,
        attribute_object_ids: Vec::new(),
        family_data_byte_len: 0,
        family_data_sha256: "00".repeat(32).try_into().expect("valid digest"),
        source_offset: 0,
    }
}

fn single_node_scene(
    base: &crate::native::display_jt::DisplayJtBaseNodeData,
) -> crate::native::display_jt::JtSceneGraph<'_> {
    use std::collections::{BTreeMap, HashMap};

    crate::native::display_jt::JtSceneGraph {
        by_object: BTreeMap::from([(7, base)]),
        parents: BTreeMap::new(),
        instance_ids: BTreeMap::new(),
        transforms: HashMap::new(),
        materials: HashMap::new(),
    }
}

#[test]
fn jt_node_path_refuses_nesting_without_erasing_resource_error() {
    use std::collections::BTreeSet;

    let base = base_node("base".into(), "scene", 7);
    let lookup = single_node_scene(&base);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| {
            policy.limits.max_recursion_depth = 0;
        },
        |ctx| {
            let error = crate::native::display_jt::resolve_display_jt_node_paths(
                ctx,
                7,
                &lookup,
                &mut BTreeSet::new(),
                &cadmpeg_core::decode::WorkBudget::new(
                    crate::native::display_jt::MAX_JT_NODE_PATH_VISITS,
                ),
            )
            .err()
            .expect("node path exceeds the nesting limit");
            assert!(matches!(
                error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
                        && limit.operation == "resolve JT node path"
            ));
        },
    );
}

fn tessellate_scene(
    levels: u32,
    with_vertex_header: bool,
    leading_mesh_header: Option<&str>,
) -> (usize, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use super::super::{
        DisplayJtCompressedElement, DisplayJtCompressedVertexRecordsHeader, DisplayJtGroupNodeData,
        DisplayJtPolygonMesh, DisplayJtPolygonMeshWire, DisplayJtShapeLodBinding,
        DisplayJtShapeLodElement, DisplayJtTriStripShapeNode, DisplayJtVertexCoordinateArrayHeader,
        DisplayJtVertexCoordinates,
    };
    use cadmpeg_jt::elements::{JtArea, JtBounds, JtVertexVersion};
    use cadmpeg_jt::packets::QuantizedRange;

    let mesh = |id: &str, coordinate_header: &str| {
        DisplayJtPolygonMesh::try_from(DisplayJtPolygonMeshWire {
            id: id.into(),
            topology: "topology".into(),
            coordinate_header: coordinate_header.into(),
            polygons: vec![vec![0, 1, 2]],
            vertex_attribute_indices: vec![vec![None; 3]],
            polygon_groups: vec![0],
            polygon_flags: vec![0],
            source_offset: 0,
        })
        .expect("valid mesh")
    };
    let meshes = leading_mesh_header
        .map(|header| mesh("leading-mesh", header))
        .into_iter()
        .chain([mesh("mesh", "coordinate-header")])
        .collect::<Vec<_>>();
    let coordinates = DisplayJtVertexCoordinates {
        id: "coordinates".into(),
        header: "coordinate-header".into(),
        points_m: vec![
            super::finite([0.0, 0.0, 0.0]),
            super::finite([1.0, 0.0, 0.0]),
            super::finite([0.0, 1.0, 0.0]),
        ],
        coordinate_hash: 0,
        byte_len: 4,
        source_offset: 0,
    };
    let header = DisplayJtVertexCoordinateArrayHeader {
        id: "coordinate-header".into(),
        element: "shape-element".into(),
        unique_vertex_count: 3,
        component_count: 3,
        component_ranges: [QuantizedRange::ZERO; 3],
        component_quantization_bits: [0; 3].into(),
        compressed_components_byte_len: 4,
        compressed_components_sha256: "00".repeat(32).try_into().expect("valid digest"),
        source_offset: 0,
    };
    let shape_element = DisplayJtShapeLodElement {
        id: "shape-element".into(),
        segment: "shape-segment".into(),
        ordinal: 0,
        object_type_id: [0; 16].into(),
        object_id: 7,
        object_base_type: crate::native::ConstU8,
        body_byte_len: 0,
        body_sha256: "00".repeat(32).try_into().expect("valid digest"),
        source_offset: 0,
    };
    let binding = DisplayJtShapeLodBinding {
        id: "binding".into(),
        scene_segment: "scene-segment".into(),
        table_version: 1,
        shape_node_object_id: 9,
        key_object_id: 1,
        key: "JT_LLPROP_SHAPEIMPL".into(),
        value_object_id: 2,
        state_flags: 0,
        property_version: 1,
        shape_segment: "shape-segment".into(),
        payload_object_id: 7,
        reserved_value: 1,
        source_offset: 0,
    };
    let shape_node = DisplayJtTriStripShapeNode {
        id: "shape-node".into(),
        base_node: "base-9".into(),
        object_id: 9,
        reserved_bounds: JtBounds::try_from([[0.0; 3]; 2]).expect("valid bounds"),
        untransformed_bounds: JtBounds::try_from([[0.0; 3]; 2]).expect("valid bounds"),
        area: JtArea::new(0.0).expect("valid area"),
        vertex_count_range: [0, 0],
        node_count_range: [0, 0],
        polygon_count_range: [0, 0],
        memory_byte_len: 0,
        compression_level: 0.0.try_into().expect("valid level"),
        vertex_version: JtVertexVersion::One,
        vertex_bindings: 2,
        vertex_quantization_bits: 0,
        normal_quantization_factor: 0,
        texture_quantization_bits: 0,
        color_quantization_bits: 0,
        source_offset: 0,
    };
    let compressed = DisplayJtCompressedElement {
        id: "scene-element".into(),
        segment: "scene-segment".into(),
        segment_type: 1,
        ordinal: 0,
        object_type_id: [0; 16].into(),
        object_base_type: 2,
        object_id: 9,
        body_byte_len: 0.try_into().expect("valid len"),
        body_sha256: "00".repeat(32).try_into().expect("valid digest"),
        inflated_offset: 0,
        source_offset: 0,
    };
    let mut base_nodes = vec![base_node("base-9".into(), "scene-element", 9)];
    let mut group_nodes = Vec::new();
    let mut children = vec![9];
    for level in 0..levels {
        let pair = [100 + 2 * level, 101 + 2 * level];
        for object_id in pair {
            base_nodes.push(base_node(
                format!("base-{object_id}"),
                "scene-element",
                object_id,
            ));
            group_nodes.push(DisplayJtGroupNodeData {
                id: format!("group-{object_id}"),
                base_node: format!("base-{object_id}"),
                object_id,
                version: 1,
                child_object_ids: children.clone(),
                family_data_byte_len: 0,
                family_data_sha256: "00".repeat(32).try_into().expect("valid digest"),
                source_offset: 0,
            });
        }
        children = pair.to_vec();
    }
    let vertex_header = DisplayJtCompressedVertexRecordsHeader {
        id: "vertex-header".into(),
        element: "shape-element".into(),
        vertex_bindings: 2,
        vertex_quantization_bits: 0,
        normal_quantization_factor: 0,
        texture_quantization_bits: 0,
        color_quantization_bits: 0,
        topological_vertex_count: 3,
        vertex_attribute_count: 0,
        compressed_arrays_byte_len: 0,
        compressed_arrays_sha256: "00".repeat(32).try_into().expect("valid digest"),
        source_offset: 0,
    };
    let inputs = crate::native::display_jt::DisplayJtTessellationInputs {
        meshes: &meshes,
        coordinates: std::slice::from_ref(&coordinates),
        normals: &[],
        colors: &[],
        texture_coordinates: &[],
        vertex_flags: &[],
        vertex_headers: if with_vertex_header {
            std::slice::from_ref(&vertex_header)
        } else {
            &[]
        },
        coordinate_headers: std::slice::from_ref(&header),
        shape_elements: std::slice::from_ref(&shape_element),
        bindings: std::slice::from_ref(&binding),
        shape_nodes: std::slice::from_ref(&shape_node),
        base_nodes: &base_nodes,
        group_nodes: &group_nodes,
        instance_nodes: &[],
        transforms: &[],
        materials: &[],
        compressed_elements: std::slice::from_ref(&compressed),
    };
    let mut losses = Vec::new();
    let tessellations = crate::test_support::with_decode_context(|ctx| {
        crate::native::display_jt::display_jt_tessellations(ctx, &inputs, &mut losses)
    })
    .expect("a skipped tessellation is not an error");
    (tessellations.len(), losses)
}

#[test]
fn jt_tessellations_report_the_visit_bound_as_a_scan_loss() {
    let (tessellations, losses) = tessellate_scene(2, true, None);
    assert_eq!(tessellations, 4);
    assert!(losses.is_empty());

    let (tessellations, losses) = tessellate_scene(16, true, None);
    assert_eq!(tessellations, 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::NxLossCode::SourceScanBounded.kind()
    );
    assert!(losses[0]
        .message
        .contains(&crate::native::display_jt::MAX_JT_NODE_PATH_VISITS.to_string()));
}

#[test]
fn jt_tessellations_report_a_bounded_shape_node_once() {
    let (tessellations, losses) = tessellate_scene(16, true, Some("coordinate-header"));
    assert_eq!(tessellations, 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::NxLossCode::SourceScanBounded.kind()
    );
}

#[test]
fn jt_v2_material_emits_display_color_unresolved_loss() {
    let material = crate::native::display_jt::DisplayJtMaterialAttribute {
        id: "mat-v2".into(),
        element: "scene-element".into(),
        object_id: 99,
        state_flags: 0,
        field_inhibit_flags: 0,
        version: cadmpeg_jt::elements::JtMaterialVersion::try_from((2, Some(0.5))).unwrap(),
        data_flags: 0,
        ambient: crate::native::display_jt::jt_rgba_from_wire([0.1, 0.2, 0.3, 1.0]).unwrap(),
        diffuse: crate::native::display_jt::jt_rgba_from_wire([0.4, 0.5, 0.6, 1.0]).unwrap(),
        specular: crate::native::display_jt::jt_rgba_from_wire([0.7, 0.8, 0.9, 1.0]).unwrap(),
        emission: crate::native::display_jt::jt_rgba_from_wire([0.0, 0.0, 0.0, 1.0]).unwrap(),
        shininess: cadmpeg_jt::elements::JtShininess::new(16.0).unwrap(),
        source_offset: 0,
    };
    let inputs = crate::native::display_jt::DisplayJtTessellationInputs {
        meshes: &[],
        coordinates: &[],
        normals: &[],
        colors: &[],
        texture_coordinates: &[],
        vertex_flags: &[],
        vertex_headers: &[],
        coordinate_headers: &[],
        shape_elements: &[],
        bindings: &[],
        shape_nodes: &[],
        base_nodes: &[],
        group_nodes: &[],
        instance_nodes: &[],
        transforms: &[],
        materials: std::slice::from_ref(&material),
        compressed_elements: &[],
    };
    let mut losses = Vec::new();
    let tessellations = crate::test_support::with_decode_context(|ctx| {
        crate::native::display_jt::display_jt_tessellations(ctx, &inputs, &mut losses)
    })
    .unwrap();
    assert!(tessellations.is_empty());
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::NxLossCode::DisplayColorUnresolved.kind()
            && loss.message.contains("JT version-2")
    }));
}

#[test]
fn jt_tessellations_report_an_unresolved_mesh_as_dropped() {
    let (tessellations, losses) = tessellate_scene(2, false, None);
    assert_eq!(tessellations, 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::NxLossCode::DisplayJtTessellationsDropped.kind()
    );
    assert!(losses[0].message.contains("polygon mesh mesh"));
}

#[test]
fn jt_tessellations_skip_only_the_unresolved_mesh() {
    let (tessellations, losses) = tessellate_scene(2, true, Some("missing-header"));
    assert_eq!(tessellations, 4);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::NxLossCode::DisplayJtTessellationsDropped.kind()
    );
    assert!(losses[0].message.contains("polygon mesh leading-mesh"));
}

#[test]
fn jt_scene_graph_deduplicates_repeated_child_edges_in_one_group() {
    use super::super::{
        DisplayJtCompressedElement, DisplayJtGroupNodeData, DisplayJtTessellationInputs,
        JtSceneGraph,
    };
    use std::collections::{BTreeSet, HashMap};

    let group_base = base_node("group-base".into(), "elem-group", 1);
    let shape_base = base_node("shape-base".into(), "elem-shape", 2);
    let base_nodes = [group_base, shape_base];
    let group_node = DisplayJtGroupNodeData {
        id: "group".into(),
        base_node: "group-base".into(),
        object_id: 1,
        version: 1,
        child_object_ids: vec![2, 2],
        family_data_byte_len: 0,
        family_data_sha256: "00".repeat(32).try_into().expect("valid digest"),
        source_offset: 0,
    };
    let elem = |id: &str, object_id: u32| DisplayJtCompressedElement {
        id: id.into(),
        segment: "scene".into(),
        segment_type: 1,
        ordinal: object_id,
        object_type_id: [0; 16].into(),
        object_base_type: 1,
        object_id,
        body_byte_len: 0.try_into().expect("valid len"),
        body_sha256: "00".repeat(32).try_into().expect("valid digest"),
        inflated_offset: 0,
        source_offset: 0,
    };
    let compressed = [elem("elem-group", 1), elem("elem-shape", 2)];
    let elements: HashMap<&str, &DisplayJtCompressedElement> =
        compressed.iter().map(|e| (e.id.as_str(), e)).collect();
    let inputs = DisplayJtTessellationInputs {
        meshes: &[],
        coordinates: &[],
        normals: &[],
        colors: &[],
        texture_coordinates: &[],
        vertex_flags: &[],
        vertex_headers: &[],
        coordinate_headers: &[],
        shape_elements: &[],
        bindings: &[],
        shape_nodes: &[],
        base_nodes: &base_nodes,
        group_nodes: std::slice::from_ref(&group_node),
        instance_nodes: &[],
        transforms: &[],
        materials: &[],
        compressed_elements: &compressed,
    };
    let scene = JtSceneGraph::new("scene", &inputs, &elements).expect("scene graph");
    let paths = crate::test_support::with_decode_context(|ctx| {
        scene
            .node_paths(
                ctx,
                2,
                &cadmpeg_core::decode::WorkBudget::new(
                    crate::native::display_jt::MAX_JT_NODE_PATH_VISITS,
                ),
            )
            .unwrap()
            .unwrap()
    });
    let node_paths: Vec<&[u32]> = paths.iter().map(|p| p.node_path.as_slice()).collect();
    let unique: BTreeSet<&[u32]> = node_paths.iter().copied().collect();
    assert_eq!(
        unique.len(),
        node_paths.len(),
        "duplicate node paths: {node_paths:?}"
    );
}

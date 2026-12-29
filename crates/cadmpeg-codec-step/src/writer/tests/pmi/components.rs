// SPDX-License-Identifier: Apache-2.0
//! Annotations of parts and of their instances in an assembly.

use super::{
    annotation, charged, cube, face, references, round_trips, target, write, CadIr, PmiAnnotation,
    StepLossCode, StepSchema, Value,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

pub(super) const PART: &str = "test:model:product-definition#part";
pub(super) const ROOT: &str = "test:model:product-definition#root";

pub(super) fn occurrence_id(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("identity")
}

pub(super) fn assembly(annotations: Vec<PmiAnnotation>) -> CadIr {
    let mut ir = cube(annotations);
    let part_id = ProductDefinitionId::mint(PART).expect("identity");
    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    part.label = Some("part".into());
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    let root_id = ProductDefinitionId::mint(ROOT).expect("identity");
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.label = Some("root".into());
    root.occurrences = vec![occurrence_id("one"), occurrence_id("two")];
    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = ["one", "two"]
        .into_iter()
        .zip([0.0, 50.0])
        .map(|(name, x)| {
            let mut rows = Transform::identity().affine_rows();
            rows[0][3] = x;
            let placement = Transform::affine(rows).expect("finite");
            let mut occurrence =
                Occurrence::new(occurrence_id(name), part_id.clone(), Some(placement));
            occurrence.name = Some(name.into());
            occurrence
        })
        .collect();
    ir
}

pub(super) fn within(occurrence: &str, name: &str) -> Value {
    let mut target = face(name);
    target["path"] = cadmpeg_core::json!([{
        "occurrence": {"kind": "occurrence", "value": occurrence_id(occurrence).to_string()}
    }]);
    target
}

pub(super) fn flatness(key: &str, targets: &Value) -> PmiAnnotation {
    annotation(
        key,
        targets,
        &cadmpeg_core::json!({
            "kind": "geometric_tolerance",
            "tolerance": {"kind": "flatness"},
            "magnitude": {"value": 0.1, "quantity": "length"},
            "modifiers": [],
            "zones": [],
        }),
    )
}

pub(super) fn location(key: &str, targets: &Value) -> PmiAnnotation {
    annotation(
        key,
        targets,
        &cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "location"},
            "modifiers": [],
            "first_side": 1,
        }),
    )
}

#[test]
fn a_target_in_an_instance_reads_back() {
    round_trips(&assembly(vec![
        flatness("part", &cadmpeg_core::json!([face("top")])),
        flatness("one", &cadmpeg_core::json!([within("one", "top")])),
        flatness(
            "two",
            &cadmpeg_core::json!([within("two", "top"), within("two", "left")]),
        ),
        flatness("again", &cadmpeg_core::json!([within("one", "top")])),
        location(
            "across",
            &cadmpeg_core::json!([within("one", "top"), within("two", "top")]),
        ),
        location(
            "within",
            &cadmpeg_core::json!([within("one", "top"), within("one", "top")]),
        ),
    ]));
}

#[test]
fn one_face_in_two_instances_reads_back() {
    round_trips(&assembly(vec![flatness(
        "both",
        &cadmpeg_core::json!([within("one", "top"), within("two", "top")]),
    )]));
}

#[test]
fn a_datum_in_an_instance_reads_back() {
    round_trips(&assembly(vec![
        annotation(
            "A",
            &cadmpeg_core::json!([within("one", "bottom")]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
        flatness(
            "same feature",
            &cadmpeg_core::json!([within("one", "bottom")]),
        ),
    ]));
}

#[test]
fn a_tolerance_and_a_note_of_a_product_read_back() {
    let product = |id: &str| cadmpeg_core::json!([{"entity": {"kind": "product", "product": id}}]);
    let note = cadmpeg_core::json!({
        "kind": "presentation",
        "text": "note",
        "placement": {"kind": "plane", "value": {"plane": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}},
        "semantics": [],
        "curves": [],
        "assets": [],
    });
    round_trips(&assembly(vec![
        flatness("root-tolerance", &product(ROOT)),
        flatness("part-tolerance", &product(PART)),
        annotation("part-note", &product(PART), &note),
    ]));
}

/// An assembly of two instances, `left` and `right`, of the assembly of two
/// instances of the cube.
fn nested(annotations: Vec<PmiAnnotation>) -> CadIr {
    const GROUP: &str = "test:model:product-definition#group";
    let mut ir = assembly(annotations);
    let group_id = ProductDefinitionId::mint(GROUP).expect("identity");
    let root = &mut ir.model.product_definitions[1];
    let held = std::mem::replace(
        &mut root.occurrences,
        vec![occurrence_id("left"), occurrence_id("right")],
    );
    let mut group = ProductDefinition::new(group_id.clone(), Storage::Embedded);
    group.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
    group.label = Some("group".into());
    group.occurrences = held;
    ir.model.product_definitions.insert(0, group);
    let placed = ["left", "right"].into_iter().zip([0.0, 200.0]);
    let placed = placed.map(|(name, y)| {
        let mut rows = Transform::identity().affine_rows();
        rows[1][3] = y;
        let placement = Transform::affine(rows).expect("finite");
        let mut occurrence =
            Occurrence::new(occurrence_id(name), group_id.clone(), Some(placement));
        occurrence.name = Some(name.into());
        occurrence
    });
    ir.model.occurrences.extend(placed);
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

/// `target` with the path through the instances `names`, from the root.
fn through(mut target: Value, names: &[&str]) -> Value {
    let steps = names.iter().map(|name| {
        cadmpeg_core::json!({
            "occurrence": {"kind": "occurrence", "value": occurrence_id(name).to_string()}
        })
    });
    target["path"] = steps.collect::<Vec<_>>().into();
    target
}

#[test]
fn a_target_in_an_instance_of_an_instance_reads_back() {
    let top = |names: &[&str]| through(face("top"), names);
    let ir = nested(vec![
        flatness("left one", &cadmpeg_core::json!([top(&["left", "one"])])),
        flatness("again", &cadmpeg_core::json!([top(&["left", "one"])])),
        flatness("right one", &cadmpeg_core::json!([top(&["right", "one"])])),
        flatness("in the group", &cadmpeg_core::json!([within("one", "top")])),
        location(
            "across",
            &cadmpeg_core::json!([top(&["left", "two"]), top(&["right", "two"])]),
        ),
        annotation(
            "A",
            &cadmpeg_core::json!([through(face("bottom"), &["right", "two"])]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    let paths = [
        ("left", "one"),
        ("right", "one"),
        ("left", "two"),
        ("right", "two"),
    ];
    assert_eq!(
        text.matches("MULTI_LEVEL_REFERENCE_DESIGNATOR(").count(),
        paths.len(),
        "{text}"
    );
}

/// The path of a length is of the assembly where its edges are in an instance,
/// at each depth.
#[test]
fn a_length_along_the_edges_of_an_instance_reads_back() {
    let length = |key: &str, names: &[&str]| {
        let edges = ["4", "5"].map(|edge| through(target("edge", edge), names));
        let definition = cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "curve_length", "path": edges.to_vec()},
            "nominal": {
                "kind": "literal",
                "value": {"value": 2.0 * 10.0, "quantity": "length"},
            },
            "modifiers": [],
        });
        let on = cadmpeg_core::json!([through(face("top"), names)]);
        annotation(key, &on, &definition)
    };
    round_trips(&nested(vec![
        length("in the group", &["one"]),
        length("in the root", &["right", "two"]),
    ]));
}

/// A path whose second instance is not in the definition that the first one
/// places has no item, and no other annotation is on the aspect that would
/// stand for it.
#[test]
fn a_path_that_its_instances_do_not_connect_is_not_written() {
    let mut deep = within("one", "top");
    let step = deep["path"][0].clone();
    deep["path"].as_array_mut().expect("path").push(step);
    let ir = assembly(vec![flatness("deep", &cadmpeg_core::json!([deep]))]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(
        matches!(
            charged(&report)[..],
            [(StepLossCode::PmiAnnotationNotWritten, message)]
                if message.contains("none of the targets") && message.contains("deep")
        ),
        "{:#?}",
        charged(&report)
    );
    assert!(!text.contains("SHAPE_ASPECT"), "{text}");
}

const BASE: &str = "test:model:product-definition#base";
const COVER: &str = "test:model:product-definition#cover";

fn face_in(prefix: &str, name: &str) -> Value {
    cadmpeg_core::json!({"entity": {"kind": "face", "face": format!("{prefix}face#{name}")}})
}

fn placed_face(occurrence: &str, prefix: &str, name: &str) -> Value {
    let mut target = face_in(prefix, name);
    target["path"] = cadmpeg_core::json!([{
        "occurrence": {"kind": "occurrence", "value": occurrence_id(occurrence).to_string()}
    }]);
    target
}

/// Remaps every `synthetic:cube:` identifier in a cloned unit cube fixture to `prefix`.
fn remap_cube_ids(value: &mut Value, prefix: &str) {
    match value {
        Value::String(text) => {
            if let Some(rest) = text.strip_prefix("synthetic:cube:") {
                *text = format!("{prefix}{rest}");
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| remap_cube_ids(item, prefix)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| remap_cube_ids(field, prefix)),
        _ => {}
    }
}

fn append_cloned_cube(ir: &mut CadIr, prefix: &str) -> cadmpeg_ir::ids::BodyId {
    let other = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let mut geometry =
        cadmpeg_core::serde_erase::json::to_value(&other.geometry).expect("geometry json");
    remap_cube_ids(&mut geometry, prefix);
    let geometry: cadmpeg_ir::brep::Topology =
        cadmpeg_core::serde_erase::json::from_value(geometry).expect("remapped geometry");
    let body_id = geometry.bodies[0].id.clone();
    ir.geometry.points.extend(geometry.points);
    ir.geometry.points.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.curves.extend(geometry.curves);
    ir.geometry.curves.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.surfaces.extend(geometry.surfaces);
    ir.geometry.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.vertices.extend(geometry.vertices);
    ir.geometry.vertices.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.edges.extend(geometry.edges);
    ir.geometry.edges.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.coedges.extend(geometry.coedges);
    ir.geometry.coedges.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.loops.extend(geometry.loops);
    ir.geometry.loops.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.faces.extend(geometry.faces);
    ir.geometry.faces.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.shells.extend(geometry.shells);
    ir.geometry.shells.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.regions.extend(geometry.regions);
    ir.geometry.regions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.bodies.extend(geometry.bodies);
    ir.geometry.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    body_id
}

/// An assembly with `base` and two instances (`cover_1`, `cover_2`) of `cover`.
/// Both parts have faces with identical local names (`top`, `front`, `bottom`).
fn base_and_two_covers(annotations: Vec<PmiAnnotation>, order: &[&str]) -> CadIr {
    let mut ir = cube(annotations);
    let base_body = ir.geometry.bodies[0].id.clone();
    let cover_body = append_cloned_cube(&mut ir, "synthetic:cover:");

    let base_id = ProductDefinitionId::mint(BASE).expect("identity");
    let mut base = ProductDefinition::new(base_id.clone(), Storage::Embedded);
    base.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    base.label = Some("base".into());
    base.bodies = vec![base_body];

    let cover_id = ProductDefinitionId::mint(COVER).expect("identity");
    let mut cover = ProductDefinition::new(cover_id.clone(), Storage::Embedded);
    cover.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    cover.label = Some("cover".into());
    cover.bodies = vec![cover_body];

    let root_id = ProductDefinitionId::mint(ROOT).expect("identity");
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.label = Some("assembly".into());
    root.occurrences = order.iter().map(|name| occurrence_id(name)).collect();

    ir.model.product_definitions = vec![base, cover, root];
    ir.model.occurrences = order
        .iter()
        .map(|&name| {
            let (prototype, z) = match name {
                "base" => (base_id.clone(), 0.0),
                "cover_1" => (cover_id.clone(), 20.0),
                "cover_2" => (cover_id.clone(), 50.0),
                other => panic!("unexpected occurrence {other}"),
            };
            let mut rows = Transform::identity().affine_rows();
            rows[2][3] = z;
            let placement = Transform::affine(rows).expect("finite");
            let mut occurrence = Occurrence::new(occurrence_id(name), prototype, Some(placement));
            occurrence.name = Some(name.into());
            occurrence
        })
        .collect();
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

fn gap_dimension(targets: &Value) -> PmiAnnotation {
    annotation(
        "gap",
        targets,
        &cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "location"},
            "nominal": {"kind": "literal", "value": {"value": 0.30, "quantity": "length"}},
            "tolerance": {"kind": "deviations", "value": {"lower": -0.05, "upper": 0.05}},
            "modifiers": [],
            "first_side": 1,
        }),
    )
}

fn plane_at(z: f64) -> Value {
    cadmpeg_core::json!({
        "kind": "plane",
        "value": {
            "plane": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, z]]
        }
    })
}

fn view_presentation(key: &str, semantic_key: &str, z: f64) -> PmiAnnotation {
    annotation(
        key,
        &cadmpeg_core::json!([]),
        &cadmpeg_core::json!({
            "kind": "presentation",
            "text": "0.30",
            "placement": plane_at(z),
            "form": {"kind": "dimension", "anchors": []},
            "semantics": [super::id(semantic_key)],
            "curves": [],
            "assets": [],
        }),
    )
}

fn owner_product_of_aspect(exchange: &super::Exchange, aspect_id: u64) -> String {
    let parameters = super::rules::aspect(exchange.records().get(aspect_id).expect("aspect"))
        .expect("shape aspect");
    let shape_id = references(&parameters[2])[0];
    super::rules::product(exchange, shape_id)
}

fn occurrence_z(ir: &CadIr, occ: &cadmpeg_ir::ids::OccurrenceId) -> f64 {
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|row| &row.id == occ)
        .expect("occurrence");
    occurrence.transform.expect("transform").affine_rows()[2][3]
}

fn target_occurrence(
    target: &cadmpeg_ir::references::InstanceTarget<cadmpeg_ir::pmi::PmiTarget>,
) -> cadmpeg_ir::ids::OccurrenceId {
    match &target.path.as_ref().expect("path").0[0].occurrence {
        cadmpeg_ir::design::selection::StepRef::Occurrence(id) => id.clone(),
        other @ cadmpeg_ir::design::selection::StepRef::Native(_) => {
            panic!("expected occurrence step: {other:?}")
        }
    }
}

fn occurrence_name<'a>(ir: &'a CadIr, occ: &cadmpeg_ir::ids::OccurrenceId) -> Option<&'a str> {
    ir.model
        .occurrences
        .iter()
        .find(|row| &row.id == occ)
        .and_then(|row| row.name.as_deref())
}

#[test]
fn cross_component_gap_dimension_round_trips_in_all_ap242_editions() {
    let gap = gap_dimension(&cadmpeg_core::json!([
        placed_face("base", "synthetic:cube:", "top"),
        placed_face("cover_2", "synthetic:cover:", "top"),
    ]));
    let ir = base_and_two_covers(
        vec![
            gap,
            view_presentation("view 1", "gap", 10.0),
            view_presentation("view 2", "gap", 30.0),
        ],
        &["base", "cover_1", "cover_2"],
    );
    super::admitted(&ir);

    for schema in super::EDITIONS {
        let (text, report) = write(&ir, schema);
        assert_eq!(charged(&report), [], "{schema:?}");
        let exchange = super::parse(&text);

        let locations = exchange
            .entities("DIMENSIONAL_LOCATION")
            .collect::<Vec<_>>();
        assert_eq!(locations.len(), 1, "{schema:?}\n{text}");
        let (loc_id, loc_rec) = locations[0];
        let loc_params = &loc_rec.partials.first().parameters;
        let first_aspect = references(&loc_params[2])[0];
        let second_aspect = references(&loc_params[3])[0];
        assert_eq!(
            owner_product_of_aspect(&exchange, first_aspect),
            "assembly",
            "{schema:?}"
        );
        assert_eq!(
            owner_product_of_aspect(&exchange, second_aspect),
            "assembly",
            "{schema:?}"
        );

        let mut tolerance_values = Vec::new();
        for (_, record) in exchange.records() {
            if let Some(tol) = record
                .partials
                .iter()
                .find(|partial| partial.name == "TOLERANCE_VALUE")
            {
                let lower = super::rules::value(&exchange, references(&tol.parameters[0])[0]);
                let upper = super::rules::value(&exchange, references(&tol.parameters[1])[0]);
                tolerance_values.push((lower, upper));
            }
        }
        assert_eq!(tolerance_values.len(), 1, "{schema:?}\n{text}");
        assert!((tolerance_values[0].0 - (-0.05)).abs() < 1.0e-12);
        assert!((tolerance_values[0].1 - 0.05).abs() < 1.0e-12);

        let dim_links = exchange
            .entities("DRAUGHTING_MODEL_ITEM_ASSOCIATION")
            .filter(|(_, record)| references(&record.partials.first().parameters[2]) == [loc_id])
            .collect::<Vec<_>>();
        assert_eq!(dim_links.len(), 2, "{schema:?}\n{text}");
        for (_, rel) in exchange.entities("MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP") {
            let rep_id = references(&rel.partials.first().parameters[2])[0];
            let sdr = exchange
                .entities("SHAPE_DEFINITION_REPRESENTATION")
                .find(|(_, sdr)| references(&sdr.partials.first().parameters[1]) == [rep_id])
                .expect("shape definition representation");
            let shape_id = references(&sdr.1.partials.first().parameters[0])[0];
            assert_eq!(super::rules::product(&exchange, shape_id), "assembly");
        }

        let back = super::read(&text);
        let dims = back
            .model
            .pmi
            .iter()
            .filter(|row| matches!(row.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_)))
            .collect::<Vec<_>>();
        assert_eq!(dims.len(), 1, "{schema:?}");
        let dim = dims[0];
        let cadmpeg_ir::pmi::PmiDefinition::Dimension(def) = &dim.definition else {
            panic!("expected dimension");
        };
        assert_eq!(def.first_side, std::num::NonZeroU32::new(1));
        let nominal = def.literal_nominal().expect("nominal").value.get();
        assert!((nominal - 0.30).abs() < 1.0e-12);
        let Some(cadmpeg_ir::design::parameter::Tolerance::Deviations(dev)) = &def.tolerance else {
            panic!("expected deviations: {:?}", def.tolerance);
        };
        assert!(((nominal + dev.lower.get()) - 0.25).abs() < 1.0e-12);
        assert!(((nominal + dev.upper.get()) - 0.35).abs() < 1.0e-12);

        assert_eq!(dim.targets.len(), 2);
        let occ0 = target_occurrence(&dim.targets[0]);
        let occ1 = target_occurrence(&dim.targets[1]);
        assert_eq!(occurrence_name(&back, &occ0), Some("base"));
        assert!((occurrence_z(&back, &occ0) - 0.0).abs() < 1.0e-12);
        assert_eq!(occurrence_name(&back, &occ1), Some("cover_2"));
        assert!((occurrence_z(&back, &occ1) - 50.0).abs() < 1.0e-12);

        let presentations = back
            .model
            .pmi
            .iter()
            .filter_map(|row| match &row.definition {
                cadmpeg_ir::pmi::PmiDefinition::Presentation(p) => Some(p),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(presentations.len(), 2, "{schema:?}");
        for presentation in presentations {
            assert_eq!(
                presentation.semantics.as_slice(),
                std::slice::from_ref(&dim.id),
                "{schema:?}"
            );
        }
    }
}

#[test]
fn reversed_component_declaration_order_keeps_binding_on_cover_2() {
    let gap = gap_dimension(&cadmpeg_core::json!([
        placed_face("base", "synthetic:cube:", "top"),
        placed_face("cover_2", "synthetic:cover:", "top"),
    ]));
    // Reversed declaration order in CADIR.
    let reversed_ir = base_and_two_covers(vec![gap.clone()], &["cover_2", "cover_1", "base"]);
    super::admitted(&reversed_ir);
    let (reversed_text, report) = write(&reversed_ir, StepSchema::Ap242Edition3);
    assert_eq!(charged(&report), []);
    let back = super::read(&reversed_text);
    let dim = back
        .model
        .pmi
        .iter()
        .find(|row| matches!(row.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_)))
        .expect("gap dimension");
    let occ1 = target_occurrence(&dim.targets[1]);
    assert_eq!(occurrence_name(&back, &occ1), Some("cover_2"));
    assert!((occurrence_z(&back, &occ1) - 50.0).abs() < 1.0e-12);

    // Reversed NAUO line order in raw Part 21 text.
    let normal_ir = base_and_two_covers(vec![gap], &["base", "cover_1", "cover_2"]);
    let (normal_text, report) = write(&normal_ir, StepSchema::Ap242Edition3);
    assert_eq!(charged(&report), []);
    let lines = normal_text.lines().collect::<Vec<_>>();
    let nauo_indices = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE("))
        .map(|(idx, _)| idx)
        .collect::<Vec<_>>();
    assert_eq!(nauo_indices.len(), 3);
    let mut swapped = lines.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let originals = nauo_indices
        .iter()
        .map(|&idx| swapped[idx].clone())
        .collect::<Vec<_>>();
    for (slot, line) in nauo_indices.iter().zip(originals.into_iter().rev()) {
        swapped[*slot] = line;
    }
    let back = super::read(&swapped.join("\n"));
    let dim = back
        .model
        .pmi
        .iter()
        .find(|row| matches!(row.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_)))
        .expect("gap dimension");
    let occ1 = target_occurrence(&dim.targets[1]);
    assert_eq!(occurrence_name(&back, &occ1), Some("cover_2"));
    assert!((occurrence_z(&back, &occ1) - 50.0).abs() < 1.0e-12);
}

#[test]
fn deleted_cover_2_reports_missing_endpoint_without_rebinding() {
    let gap = gap_dimension(&cadmpeg_core::json!([
        placed_face("base", "synthetic:cube:", "top"),
        placed_face("cover_2", "synthetic:cover:", "top"),
    ]));

    // Write path: cover_2 removed from assembly.
    let mut missing_ir = base_and_two_covers(vec![gap.clone()], &["base", "cover_1", "cover_2"]);
    let deleted = occurrence_id("cover_2");
    missing_ir.model.occurrences.retain(|row| row.id != deleted);
    missing_ir.model.product_definitions[2]
        .occurrences
        .retain(|id| id != &deleted);
    let (text, report) = write(&missing_ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("DIMENSIONAL_LOCATION("), "{text}");
    let losses = charged(&report);
    assert!(
        matches!(
            &losses[..],
            [(StepLossCode::PmiAnnotationNotWritten, message)]
                if message.contains(&super::id("gap"))
                    && message.contains("second side")
                    && message.contains(ROOT)
                    && message.contains("cover_2")
        ),
        "{losses:#?}"
    );

    // Read path (1): NAUO line for cover_2 removed from valid AP242 STEP text.
    // The parser omits the dependent COMPONENT_PATH_SHAPE_ASPECT and dimension
    // with `record.unreadable` naming the unresolved reference, never rebinding.
    let valid_ir = base_and_two_covers(vec![gap], &["base", "cover_1", "cover_2"]);
    let (valid_text, _) = write(&valid_ir, StepSchema::Ap242Edition3);
    let removed_line = valid_text
        .lines()
        .find(|line| line.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE(") && line.contains("'cover_2'"))
        .expect("cover_2 NAUO line");
    let removed_id = removed_line
        .split('=')
        .next()
        .expect("entity ref")
        .trim()
        .to_owned();
    let edited = valid_text
        .lines()
        .filter(|line| *line != removed_line)
        .collect::<Vec<_>>()
        .join("\n");
    let decoded = super::decode_source(edited);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code.local_code() == "record.unreadable"
                && loss
                    .message
                    .contains(&format!("unresolved instance reference {removed_id}"))
        }),
        "{:#?}",
        decoded.report().losses
    );
    assert!(
        !decoded
            .ir()
            .model
            .pmi
            .iter()
            .any(|row| matches!(row.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_))),
        "dimension must not rebind to cover_1 when cover_2 is deleted"
    );

    // Read path (2): NAUO for cover_2 is syntactically present but undecoded
    // (for example, pointing to an unresolved definition), so the reader keeps
    // the original dimension with a native path step and reports
    // `pmi.aspect-unresolved` naming both requirement and missing occurrence.
    let parts = removed_line.split(',').collect::<Vec<_>>();
    let parent_ref = parts[3];
    let child_ref = parts[4];
    let replaced_line = removed_line.replace(
        &format!(",{parent_ref},{child_ref},"),
        &format!(",{child_ref},{child_ref},"),
    );
    let cycle_edited = valid_text.replace(removed_line, &replaced_line);
    let decoded = super::decode_source(cycle_edited);
    let unresolved = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::PmiAspectUnresolved.kind())
        .collect::<Vec<_>>();
    assert!(
        unresolved.iter().any(|loss| {
            loss.message.contains("dimension #") && loss.message.contains(&removed_id)
        }),
        "removed_id={removed_id}\nall_losses={:#?}",
        decoded.report().losses
    );
    let dims = decoded
        .ir()
        .model
        .pmi
        .iter()
        .filter(|row| matches!(row.definition, cadmpeg_ir::pmi::PmiDefinition::Dimension(_)))
        .collect::<Vec<_>>();
    assert_eq!(dims.len(), 1);
    let dim = dims[0];
    assert_eq!(dim.targets.len(), 2);
    assert!(matches!(
        &dim.targets[1].path.as_ref().expect("path").0[0].occurrence,
        cadmpeg_ir::design::selection::StepRef::Native(_)
    ));
    let occ0 = target_occurrence(&dim.targets[0]);
    assert_eq!(occurrence_name(decoded.ir(), &occ0), Some("base"));
}

#[test]
fn cross_component_position_tolerance_with_datum_system_round_trips() {
    let datum_a = annotation(
        "datum-a",
        &cadmpeg_core::json!([placed_face("base", "synthetic:cube:", "bottom")]),
        &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
    );
    let datum_b = annotation(
        "datum-b",
        &cadmpeg_core::json!([placed_face("base", "synthetic:cube:", "front")]),
        &cadmpeg_core::json!({"kind": "datum", "identification": "B"}),
    );
    let system = annotation(
        "drf-ab",
        &cadmpeg_core::json!([]),
        &cadmpeg_core::json!({
            "kind": "datum_system",
            "references": [
                {
                    "datum": super::id("datum-a"),
                    "precedence": 1,
                    "modifiers": [{"kind": "maximum_material_requirement"}],
                },
                {
                    "datum": super::id("datum-b"),
                    "precedence": 2,
                    "modifiers": [],
                },
            ],
        }),
    );
    let pos_tol = annotation(
        "pos-cover-2",
        &cadmpeg_core::json!([placed_face("cover_2", "synthetic:cover:", "top")]),
        &cadmpeg_core::json!({
            "kind": "geometric_tolerance",
            "tolerance": {"kind": "position"},
            "magnitude": {"value": 0.2, "quantity": "length"},
            "datum_system": super::id("drf-ab"),
            "modifiers": [{"kind": "maximum_material_requirement"}],
            "zones": [{
                "form": {"kind": "cylindrical_or_circular"},
                "projections": [{
                    "boundaries": [placed_face("cover_2", "synthetic:cover:", "front")],
                    "end": [placed_face("cover_2", "synthetic:cover:", "top")],
                    "length": 5.0,
                }],
            }],
        }),
    );
    let ir = base_and_two_covers(
        vec![datum_a, datum_b, system, pos_tol],
        &["base", "cover_1", "cover_2"],
    );
    super::admitted(&ir);

    for schema in super::EDITIONS {
        let (text, report) = write(&ir, schema);
        assert_eq!(charged(&report), [], "{schema:?}");
        let exchange = super::parse(&text);
        for entity in ["DATUM", "DATUM_SYSTEM"] {
            for (id, _) in exchange.entities(entity) {
                assert_eq!(
                    owner_product_of_aspect(&exchange, id),
                    "assembly",
                    "{schema:?} {entity} #{id}"
                );
            }
        }
        let pos_records = exchange.entities("POSITION_TOLERANCE").collect::<Vec<_>>();
        assert_eq!(pos_records.len(), 1, "{schema:?}\n{text}");
        let tol_aspect = references(
            &pos_records[0]
                .1
                .partials
                .iter()
                .find(|partial| partial.name == "GEOMETRIC_TOLERANCE")
                .expect("gt")
                .parameters[3],
        )[0];
        assert_eq!(
            owner_product_of_aspect(&exchange, tol_aspect),
            "assembly",
            "{schema:?}"
        );

        let back = super::read(&text);
        let tol = back
            .model
            .pmi
            .iter()
            .find(|row| row.name.as_deref() == Some("pos-cover-2"))
            .expect("position tolerance");
        let cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
            tolerance,
            magnitude,
            datum_system,
            modifiers,
            zones,
            ..
        } = &tol.definition
        else {
            panic!("expected geometric tolerance");
        };
        assert_eq!(
            *tolerance,
            cadmpeg_ir::pmi::GeometricToleranceKind::Position
        );
        assert!((magnitude.expect("mag").get().value.get() - 0.2).abs() < 1.0e-12);
        assert_eq!(
            modifiers,
            &[cadmpeg_ir::pmi::modifiers::ToleranceModifier::MaximumMaterialRequirement]
        );
        assert_eq!(zones.len(), 1);
        assert_eq!(
            zones[0].form,
            cadmpeg_ir::pmi::zones::ToleranceZoneForm::CylindricalOrCircular
        );
        assert_eq!(zones[0].projections.len(), 1);
        assert!((zones[0].projections[0].length.get() - 5.0).abs() < 1.0e-12);
        for target in zones[0].projections[0]
            .boundaries
            .iter()
            .chain(&zones[0].projections[0].end)
        {
            let occ = target_occurrence(target);
            assert_eq!(occurrence_name(&back, &occ), Some("cover_2"));
        }

        assert_eq!(tol.targets.len(), 1);
        let target_occ = target_occurrence(&tol.targets[0]);
        assert_eq!(occurrence_name(&back, &target_occ), Some("cover_2"));
        assert!((occurrence_z(&back, &target_occ) - 50.0).abs() < 1.0e-12);

        let ds_id = datum_system.as_ref().expect("datum system");
        let ds = back
            .model
            .pmi
            .iter()
            .find(|row| &row.id == ds_id)
            .expect("datum system annotation");
        let cadmpeg_ir::pmi::PmiDefinition::DatumSystem { references: refs } = &ds.definition
        else {
            panic!("expected datum system");
        };
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].precedence.get(), 1);
        assert_eq!(refs[1].precedence.get(), 2);
        assert_eq!(
            refs[0].modifiers,
            [cadmpeg_ir::pmi::modifiers::DatumModifier::MaximumMaterialRequirement]
        );
        assert!(refs[1].modifiers.is_empty());
        let datum_of = |index: usize| {
            back.model
                .pmi
                .iter()
                .find(|row| row.id == refs[index].datum)
                .expect("datum")
        };
        for (index, label) in [(0, "A"), (1, "B")] {
            let datum = datum_of(index);
            assert!(matches!(
                &datum.definition,
                cadmpeg_ir::pmi::PmiDefinition::Datum { identification: Some(id) } if id.as_str() == label
            ));
            let occ = target_occurrence(&datum.targets[0]);
            assert_eq!(occurrence_name(&back, &occ), Some("base"));
        }
    }

    // Negative case: unqualified part-level datum on `base` with assembly-level
    // tolerance on `cover_2` fails closed instead of writing a cross-shape link.
    let mismatch_ir = base_and_two_covers(
        vec![
            annotation(
                "base-datum-a",
                &cadmpeg_core::json!([face_in("synthetic:cube:", "bottom")]),
                &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
            ),
            annotation(
                "base-drf",
                &cadmpeg_core::json!([]),
                &cadmpeg_core::json!({
                    "kind": "datum_system",
                    "references": [{"datum": super::id("base-datum-a"), "precedence": 1, "modifiers": []}],
                }),
            ),
            annotation(
                "pos-mismatch",
                &cadmpeg_core::json!([placed_face("cover_2", "synthetic:cover:", "top")]),
                &cadmpeg_core::json!({
                    "kind": "geometric_tolerance",
                    "tolerance": {"kind": "position"},
                    "magnitude": {"value": 0.2, "quantity": "length"},
                    "datum_system": super::id("base-drf"),
                    "modifiers": [],
                    "zones": [],
                }),
            ),
        ],
        &["base", "cover_1", "cover_2"],
    );
    let (mismatch_text, mismatch_report) = write(&mismatch_ir, StepSchema::Ap242Edition3);
    assert!(!mismatch_text.contains("POSITION_TOLERANCE("));
    assert!(
        charged(&mismatch_report).iter().any(|(code, message)| {
            *code == StepLossCode::PmiAnnotationNotWritten
                && message.contains(&super::id("pos-mismatch"))
                && message.contains(&super::id("base-drf"))
                && message.contains(BASE)
                && message.contains(ROOT)
        }),
        "{:#?}",
        charged(&mismatch_report)
    );
}

#[test]
fn unqualified_multi_definition_gap_dimension_reports_conflict() {
    let gap = gap_dimension(&cadmpeg_core::json!([
        face_in("synthetic:cube:", "top"),
        face_in("synthetic:cover:", "top"),
    ]));
    let ir = base_and_two_covers(vec![gap], &["base", "cover_1", "cover_2"]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("DIMENSIONAL_LOCATION("));
    assert!(
        matches!(
            &charged(&report)[..],
            [(StepLossCode::PmiAnnotationNotWritten, message)]
                if message.contains("several product definitions")
                    && message.contains(&super::id("gap"))
                    && message.contains(BASE)
                    && message.contains(COVER)
        ),
        "{:#?}",
        charged(&report)
    );
}

#[test]
fn unsupported_profiles_report_cross_component_requirements_and_endpoints() {
    let gap = gap_dimension(&cadmpeg_core::json!([
        placed_face("base", "synthetic:cube:", "top"),
        placed_face("cover_2", "synthetic:cover:", "top"),
    ]));
    let datum_a = annotation(
        "datum-a",
        &cadmpeg_core::json!([placed_face("base", "synthetic:cube:", "bottom")]),
        &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
    );
    let system = annotation(
        "drf-a",
        &cadmpeg_core::json!([]),
        &cadmpeg_core::json!({
            "kind": "datum_system",
            "references": [{"datum": super::id("datum-a"), "precedence": 1, "modifiers": []}],
        }),
    );
    let pos_tol = annotation(
        "pos-cover-2",
        &cadmpeg_core::json!([placed_face("cover_2", "synthetic:cover:", "top")]),
        &cadmpeg_core::json!({
            "kind": "geometric_tolerance",
            "tolerance": {"kind": "position"},
            "magnitude": {"value": 0.2, "quantity": "length"},
            "datum_system": super::id("drf-a"),
            "modifiers": [],
            "zones": [],
        }),
    );
    let ir = base_and_two_covers(
        vec![gap, datum_a, system, pos_tol],
        &["base", "cover_1", "cover_2"],
    );
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        let (text, report) = write(&ir, schema);
        assert!(!text.contains("DIMENSIONAL_LOCATION("), "{schema:?}");
        assert!(!text.contains("POSITION_TOLERANCE("), "{schema:?}");
        assert!(!text.contains("COMPONENT_PATH_SHAPE_ASPECT("), "{schema:?}");
        let losses = charged(&report);
        assert!(
            losses.iter().any(|(code, message)| {
                *code == StepLossCode::PmiAnnotationNotWritten
                    && message.contains(&super::id("gap"))
                    && message.contains("synthetic:cube:face#top")
                    && message.contains("synthetic:cover:face#top")
                    && message.contains("occurrence#base")
                    && message.contains("occurrence#cover_2")
            }),
            "{schema:?}: {losses:#?}"
        );
        assert!(
            losses.iter().any(|(code, message)| {
                *code == StepLossCode::PmiAnnotationNotWritten
                    && message.contains(&super::id("pos-cover-2"))
                    && message.contains("synthetic:cover:face#top")
                    && message.contains("occurrence#cover_2")
                    && message.contains("synthetic:cube:face#bottom")
                    && message.contains("occurrence#base")
            }),
            "{schema:?}: {losses:#?}"
        );
    }
}

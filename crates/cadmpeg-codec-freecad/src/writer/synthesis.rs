// SPDX-License-Identifier: Apache-2.0
//! Schema-4 export from neutral bodies and product structure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, EncodeInput, ExportBody, NativeDispositions,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;

pub(super) fn dropped(losses: &mut Vec<LossNote>, id: &str, reason: &str) {
    losses.push(
        FreecadLossCode::WriterRecordOmitted.note(format!("FCStd export omits {id}: {reason}")),
    );
}

pub(super) fn value(
    tag: &str,
    attributes: &[(&str, String)],
    children: Vec<FcstdPropertyValue>,
) -> FcstdPropertyValue {
    FcstdPropertyValue::element(
        tag,
        attributes
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
        children,
    )
}

pub(super) fn label(
    builder: &mut FcstdDocumentBuilder,
    object: &str,
    text: &str,
) -> Result<(), CodecError> {
    builder.add_property(
        object,
        "Label",
        "App::PropertyString",
        vec![FcstdPropertyValue::attribute("String", "value", text)],
    )?;
    Ok(())
}

pub(super) fn group(
    builder: &mut FcstdDocumentBuilder,
    object: &str,
    children: &[String],
) -> Result<(), CodecError> {
    builder.add_property(
        object,
        "Group",
        "App::PropertyLinkList",
        vec![value(
            "LinkList",
            &[("count", children.len().to_string())],
            children
                .iter()
                .map(|name| FcstdPropertyValue::attribute("Link", "value", name))
                .collect(),
        )],
    )?;
    Ok(())
}

/// The `PropertyPlacement` value of a proper rigid transform.
pub(super) fn placement_value(transform: Transform) -> Result<FcstdPropertyValue, CodecError> {
    if !transform.is_proper_rigid() {
        return Err(CodecError::NotImplemented(
            "FCStd placement requires a proper rigid transform".to_owned(),
        ));
    }
    let rows = transform.affine_rows();
    let trace = rows[0][0] + rows[1][1] + rows[2][2];
    let quaternion = if trace > 0.0 {
        let scale = (trace + 1.0).sqrt() * 2.0;
        [
            (rows[2][1] - rows[1][2]) / scale,
            (rows[0][2] - rows[2][0]) / scale,
            (rows[1][0] - rows[0][1]) / scale,
            scale / 4.0,
        ]
    } else {
        let dominant = if rows[0][0] > rows[1][1] && rows[0][0] > rows[2][2] {
            0
        } else if rows[1][1] > rows[2][2] {
            1
        } else {
            2
        };
        let next = (dominant + 1) % 3;
        let last = (dominant + 2) % 3;
        let scale =
            (1.0 + rows[dominant][dominant] - rows[next][next] - rows[last][last]).sqrt() * 2.0;
        let mut quaternion = [0.0; 4];
        quaternion[dominant] = scale / 4.0;
        quaternion[next] = (rows[next][dominant] + rows[dominant][next]) / scale;
        quaternion[last] = (rows[last][dominant] + rows[dominant][last]) / scale;
        quaternion[3] = (rows[last][next] - rows[next][last]) / scale;
        quaternion
    };
    let attributes = ["Px", "Py", "Pz", "Q0", "Q1", "Q2", "Q3"]
        .into_iter()
        .zip([
            rows[0][3],
            rows[1][3],
            rows[2][3],
            quaternion[0],
            quaternion[1],
            quaternion[2],
            quaternion[3],
        ])
        .map(|(key, number)| (key, number.to_string()))
        .collect::<Vec<_>>();
    Ok(value("PropertyPlacement", &attributes, vec![]))
}

pub(super) fn placement(
    builder: &mut FcstdDocumentBuilder,
    object: &str,
    property: &str,
    transform: Transform,
) -> Result<(), CodecError> {
    builder.add_property(
        object,
        property,
        "App::PropertyPlacement",
        vec![placement_value(transform)?],
    )?;
    Ok(())
}

/// The `App::Origin` feature types and roles, in the order `App::Origin`
/// lists them, with the rotation of each origin feature.
pub(super) const ORIGIN: [(&str, &str, [f64; 4]); 7] = [
    ("App::Line", "X_Axis", [0.0, 0.0, 0.0, 1.0]),
    (
        "App::Line",
        "Y_Axis",
        [0.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2],
    ),
    (
        "App::Line",
        "Z_Axis",
        [0.0, -FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2],
    ),
    ("App::Plane", "XY_Plane", [0.0, 0.0, 0.0, 1.0]),
    (
        "App::Plane",
        "XZ_Plane",
        [FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2],
    ),
    ("App::Plane", "YZ_Plane", [0.5, 0.5, 0.5, 0.5]),
    ("App::Point", "Origin", [0.0, 0.0, 0.0, 1.0]),
];
const FRAC_1_SQRT_2: f64 = std::f64::consts::FRAC_1_SQRT_2;

pub(super) fn quaternion_placement(rotation: [f64; 4]) -> FcstdPropertyValue {
    value(
        "PropertyPlacement",
        &[
            ("Px", "0".into()),
            ("Py", "0".into()),
            ("Pz", "0".into()),
            ("Q0", rotation[0].to_string()),
            ("Q1", rotation[1].to_string()),
            ("Q2", rotation[2].to_string()),
            ("Q3", rotation[3].to_string()),
        ],
        vec![],
    )
}

/// The `App::Origin` that `FreeCAD` requires of an `App::Part`.
fn part_origin(builder: &mut FcstdDocumentBuilder, part: &str) -> Result<(), CodecError> {
    let origin = format!("{part}_Origin");
    builder.add_object(&origin, "App::Origin")?;
    let mut features = Vec::new();
    for (type_name, role, rotation) in ORIGIN {
        let feature = format!("{part}_{type_name}_{role}").replace("::", "_");
        builder.add_object(&feature, type_name)?;
        builder.add_property(
            &feature,
            "Role",
            "App::PropertyString",
            vec![FcstdPropertyValue::attribute("String", "value", role)],
        )?;
        builder.add_property(
            &feature,
            "Placement",
            "App::PropertyPlacement",
            vec![quaternion_placement(rotation)],
        )?;
        features.push(FcstdPropertyValue::attribute("Link", "value", &feature));
    }
    builder.add_property(
        &origin,
        "OriginFeatures",
        "App::PropertyLinkList",
        vec![value(
            "LinkList",
            &[("count", features.len().to_string())],
            features,
        )],
    )?;
    builder.add_property(
        part,
        "Origin",
        "App::PropertyLink",
        vec![FcstdPropertyValue::attribute("Link", "value", &origin)],
    )?;
    Ok(())
}

pub(super) fn plan(input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    let ir = input.ir;
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut losses = Vec::new();
    let mut held = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    let mut gui = String::new();
    let history = super::design::applies(ir);
    for (index, body) in ir.geometry.bodies.iter().enumerate() {
        let written = match super::topology::body(ir, body) {
            Ok(result) => result,
            Err(error) => {
                dropped(&mut losses, body.id.as_str(), &error.to_string());
                continue;
            }
        };
        held.extend(written.held);
        losses.extend(
            written
                .assumed
                .into_iter()
                .map(|message| FreecadLossCode::WriterIntervalAssumed.note(message)),
        );
        let bytes = written.bytes;
        let name = format!("Body{index}");
        builder.add_object(&name, "Part::Feature")?;
        let body_label = body.name.as_deref().unwrap_or(&name);
        if history {
            label(
                &mut builder,
                &name,
                &format!("{body_label} (stored geometry)"),
            )?;
        } else {
            label(&mut builder, &name, body_label)?;
        }
        let file = format!("{name}.brp");
        builder.add_property(
            &name,
            "Shape",
            "Part::PropertyPartShape",
            vec![FcstdPropertyValue::attribute("Part", "file", &file)],
        )?;
        builder.add_side_entry(file, bytes)?;
        if let Some(transform) = body.transform {
            placement(&mut builder, &name, "Placement", transform)?;
        }
        let color = body
            .color
            .unwrap_or(cadmpeg_ir::topology::Color::from_rgba8(204, 204, 204, 255));
        let mut channels = [0_u32; 3];
        for (target, source) in
            channels
                .iter_mut()
                .zip([color.r.get(), color.g.get(), color.b.get()])
        {
            *target = u32::from(
                cadmpeg_core::convert::truncate_f64_to_u8((source * 255.0).round()).ok_or_else(
                    || CodecError::Malformed("color channel exceeds byte range".to_owned()),
                )?,
            );
            if f64::from(*target) / 255.0 != source {
                dropped(
                    &mut losses,
                    body.id.as_str(),
                    "color component precision below one byte",
                );
            }
        }
        let packed = (channels[0] << 24) | (channels[1] << 16) | (channels[2] << 8) | 255;
        write!(gui, "<ViewProvider name=\"{name}\"><Properties Count=\"3\"><Property name=\"ShapeColor\" type=\"App::PropertyColor\"><PropertyColor value=\"{packed}\"/></Property><Property name=\"Transparency\" type=\"App::PropertyPercent\"><Integer value=\"{}\"/></Property><Property name=\"Visibility\" type=\"App::PropertyBool\"><Bool value=\"{}\"/></Property></Properties></ViewProvider>",(1.0-color.a.get())*100.0,body.visible.unwrap_or(true) && !history).map_err(|error| CodecError::Malformed(error.to_string()))?;
        bodies.insert(body.id.clone(), name);
    }
    let design = super::design::write(ir, &mut builder, &mut losses)?;
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| (definition.id.clone(), format!("Product{index}")))
        .collect::<BTreeMap<_, _>>();
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .map(|(index, occurrence)| (occurrence.id.clone(), format!("Occurrence{index}")))
        .collect::<BTreeMap<_, _>>();
    for definition in &ir.model.product_definitions {
        let name = &definitions[&definition.id];
        builder.add_object(name, "App::Part")?;
        label(
            &mut builder,
            name,
            definition
                .label
                .as_deref()
                .or(definition.source_name.as_deref())
                .unwrap_or(name),
        )?;
        let owns_history = definition.bodies.iter().any(|id| bodies.contains_key(id))
            || ir.model.product_definitions.len() == 1;
        let children = definition
            .bodies
            .iter()
            .filter_map(|id| bodies.get(id).cloned())
            .chain(
                design
                    .iter()
                    .filter(|_| owns_history)
                    .flat_map(|design| design.bodies.iter().chain(&design.sheet).cloned()),
            )
            .chain(
                definition
                    .occurrences
                    .iter()
                    .filter_map(|id| occurrences.get(id).cloned()),
            )
            .collect::<Vec<_>>();
        group(&mut builder, name, &children)?;
        part_origin(&mut builder, name)?;
        dropped(
            &mut losses,
            definition.id.as_str(),
            "product fields other than label, body membership and occurrence membership",
        );
    }
    for occurrence in &ir.model.occurrences {
        let name = &occurrences[&occurrence.id];
        let Some(prototype) = definitions.get(&occurrence.prototype) else {
            return Err(CodecError::Malformed(
                "occurrence prototype is absent".to_owned(),
            ));
        };
        builder.add_object(name, "App::Link")?;
        label(
            &mut builder,
            name,
            occurrence.name.as_deref().unwrap_or(name),
        )?;
        builder.add_property(
            name,
            "LinkedObject",
            "App::PropertyXLink",
            vec![FcstdPropertyValue::attribute("XLink", "name", prototype)],
        )?;
        if let Some(transform) = occurrence.transform {
            placement(&mut builder, name, "LinkPlacement", transform)?;
        }
        dropped(
            &mut losses,
            occurrence.id.as_str(),
            "occurrence fields other than name, prototype and placement",
        );
    }
    builder.add_side_entry("GuiDocument.xml",format!("<?xml version=\"1.0\"?><Document SchemaVersion=\"1\"><ViewProviderData Count=\"{}\">{gui}</ViewProviderData></Document>",bodies.len()).into_bytes())?;
    let mut coverage = omitted_coverage();
    macro_rules! topology_coverage {
        ($($arena:ident),*) => {$({
            coverage.$arena = ArenaDisposition::Reported;
            for record in &ir.geometry.$arena {
                if !held.contains(record.id.as_str()) { dropped(&mut losses,record.id.as_str(),"record is outside the written B-rep"); }
            }
        })*};
    }
    topology_coverage!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, points, curves, surfaces
    );
    for curve in &ir.geometry.curves {
        if curve.parameter_range.is_some() || curve.source_object.is_some() {
            dropped(
                &mut losses,
                curve.id.as_str(),
                "carrier source association and independent carrier interval",
            );
        }
    }
    for surface in &ir.geometry.surfaces {
        if surface.source_object.is_some() {
            dropped(
                &mut losses,
                surface.id.as_str(),
                "surface source association",
            );
        }
    }
    for point in &ir.geometry.points {
        if point.source_object.is_some() {
            dropped(&mut losses, point.id.as_str(), "point source association");
        }
    }
    for face in &ir.geometry.faces {
        if face.color.is_some() || face.name.is_some() {
            dropped(&mut losses, face.id.as_str(), "face name and face color");
        }
    }
    if let Some(design) = &design {
        macro_rules! design_coverage {
            ($($arena:ident),*) => {$({
                coverage.design.$arena = ArenaDisposition::Reported;
                for record in &ir.design.$arena {
                    if !design.held.contains(record.id.as_str()) {
                        dropped(&mut losses, record.id.as_str(), "design record outside the written history");
                    }
                }
            })*};
        }
        design_coverage!(
            features,
            sketches,
            sketch_entities,
            sketch_constraints,
            parameters
        );
    }
    coverage.product_definitions = ArenaDisposition::Reported;
    coverage.occurrences = ArenaDisposition::Reported;
    let mut body = ExportBody::synthesized(
        builder.archive_bytes()?,
        ir,
        ArenaCoverage::Declared(coverage),
        NativeDispositions::dropped("which topology-only FCStd construction does not write"),
    );
    body.losses = losses;
    body.notes = vec!["schema-4 FCStd document constructed from neutral topology".to_owned()];
    if design.is_some() {
        body.notes
            .push("PartDesign history constructed from the neutral design layer".to_owned());
    }
    Ok(body)
}

pub(super) fn omitted_coverage() -> ArenaDispositions {
    ArenaDispositions {
        bodies: ArenaDisposition::Omitted,
        regions: ArenaDisposition::Omitted,
        shells: ArenaDisposition::Omitted,
        faces: ArenaDisposition::Omitted,
        loops: ArenaDisposition::Omitted,
        coedges: ArenaDisposition::Omitted,
        edges: ArenaDisposition::Omitted,
        vertices: ArenaDisposition::Omitted,
        points: ArenaDisposition::Omitted,
        surfaces: ArenaDisposition::Omitted,
        curves: ArenaDisposition::Omitted,
        subds: ArenaDisposition::Omitted,
        pcurves: ArenaDisposition::Omitted,
        procedural_surfaces: ArenaDisposition::Omitted,
        procedural_curves: ArenaDisposition::Omitted,
        assets: ArenaDisposition::Omitted,
        product_definitions: ArenaDisposition::Omitted,
        occurrences: ArenaDisposition::Omitted,
        drawings: ArenaDisposition::Omitted,
        tessellations: ArenaDisposition::Omitted,
        point_clouds: ArenaDisposition::Omitted,
        appearances: ArenaDisposition::Omitted,
        appearance_bindings: ArenaDisposition::Omitted,
        attributes: ArenaDisposition::Omitted,
        pmi: ArenaDisposition::Omitted,
        presentation_layers: ArenaDisposition::Omitted,
        physical_materials: ArenaDisposition::Omitted,
        mass_properties: ArenaDisposition::Omitted,
        rigid_bodies: ArenaDisposition::Omitted,
        colliders: ArenaDisposition::Omitted,
        articulations: ArenaDisposition::Omitted,
        physics_scenes: ArenaDisposition::Omitted,
        solver_settings: ArenaDisposition::Omitted,
        declared_measures: ArenaDisposition::Omitted,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(
            ArenaDisposition::Omitted,
        ),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(
            ArenaDisposition::Omitted,
        ),
    }
}

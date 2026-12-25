// SPDX-License-Identifier: Apache-2.0
//! Schema-4 export from neutral bodies and product structure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    lowering::lowering_report, stale_current_geometry, ArenaCoverage, ArenaDisposition,
    ArenaDispositions, EncodeInput, ExportBody, NativeDispositions,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, Presence};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;

pub(super) fn dropped(losses: &mut Vec<LossNote>, id: &str, reason: &str) {
    losses.push(
        FreecadLossCode::WriterRecordOmitted.note(format!("FCStd export omits {id}: {reason}")),
    );
}

/// Notes each text of `builder` that the document holds without its control
/// characters.
pub(super) fn note_shortened_texts(losses: &mut Vec<LossNote>, builder: &FcstdDocumentBuilder) {
    for (object, property) in builder.shortened_texts() {
        let id = format!("control characters in {object}.{property}");
        dropped(losses, &id, "XML has no form for them");
    }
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

pub(super) fn placement(
    builder: &mut FcstdDocumentBuilder,
    object: &str,
    property: &str,
    transform: Transform,
) -> Result<(), CodecError> {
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
    builder.add_property(
        object,
        property,
        "App::PropertyPlacement",
        vec![value("PropertyPlacement", &attributes, vec![])],
    )?;
    Ok(())
}

/// A document constructed from neutral bodies and product structure.
struct Synthesis {
    body: ExportBody,
    /// The document holds at least one body.
    holds_body: bool,
    /// The first body the document does not hold, with the reason.
    first_refused: Option<String>,
}

pub(super) fn plan(input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    synthesize(input).map(|written| written.body)
}

/// Writes a document of which `FreeCAD` can hold each body.
pub(super) fn plan_every_body(input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    let written = synthesize(input)?;
    match written.first_refused {
        Some(refused) => Err(CodecError::NotImplemented(refused)),
        None => Ok(written.body),
    }
}

/// Writes the evaluated bodies of a design whose history has no `FreeCAD`
/// form for `reason`, and reports the history as lost. A document with no
/// body that `FreeCAD` can hold keeps the refusal of its history.
pub(super) fn plan_without_history(
    input: EncodeInput<'_>,
    reason: &str,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir;
    let Synthesis {
        mut body,
        holds_body,
        first_refused,
    } = synthesize(input)?;
    if !holds_body {
        return Err(CodecError::NotImplemented(match first_refused {
            Some(refused) => format!("{reason}; {refused}"),
            None => reason.to_owned(),
        }));
    }
    let mut losses = vec![FreecadLossCode::WriterHistoryOmitted.note(format!(
        "FCStd export writes the evaluated bodies without their design history: {reason}"
    ))];
    losses.extend(stale_current_geometry(ir, "FCStd"));
    losses.append(&mut body.losses);
    body.losses = losses;
    if !ir.design.features.is_empty() {
        body.lowering = Some(lowering_report(ir, [], [])?);
    }
    Ok(body)
}

/// Why a component that no occurrence places in the product is omitted.
const OUT_OF_PRODUCT: &str = "every component that places it is out of the product";

/// The bodies that the `absent` definitions own and no other definition does.
fn absent_bodies<'a>(
    ir: &'a CadIr,
    absent: &BTreeSet<&ProductDefinitionId>,
) -> BTreeSet<&'a BodyId> {
    let owned = |out: bool| {
        ir.model
            .product_definitions
            .iter()
            .filter(move |definition| absent.contains(&definition.id) == out)
            .flat_map(|definition| &definition.bodies)
    };
    let present = owned(false).collect::<BTreeSet<_>>();
    owned(true).filter(|body| !present.contains(body)).collect()
}

fn synthesize(input: EncodeInput<'_>) -> Result<Synthesis, CodecError> {
    let ir = input.ir;
    let display = cadmpeg_ir::display::DisplayIndex::of(ir);
    let mut first_refused = None;
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut losses = Vec::new();
    let mut held = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    let mut gui = String::new();
    let topology = super::topology::index(ir);
    let presence = Presence::new(ir);
    let absent = presence.absent_definitions();
    let absent_bodies = absent_bodies(ir, &absent);
    for (index, body) in ir.geometry.bodies.iter().enumerate() {
        if absent_bodies.contains(&body.id) {
            dropped(&mut losses, body.id.as_str(), OUT_OF_PRODUCT);
            continue;
        }
        let (bytes, ids) = match super::topology::body(&topology, ir, body) {
            Ok(result) => result,
            Err(error) => {
                dropped(&mut losses, body.id.as_str(), &error.to_string());
                first_refused.get_or_insert_with(|| format!("{}: {error}", body.id));
                continue;
            }
        };
        held.extend(ids);
        let name = format!("Body{index}");
        builder.add_object(&name, "Part::Feature")?;
        label(&mut builder, &name, body.name.as_deref().unwrap_or(&name))?;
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
        let color = display
            .color(&body.id)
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
        let transparency = ((1.0 - color.a.get()) * 100.0).round();
        // The reader takes the percentage as a binary32 fraction.
        if f32_from_f64(transparency / 100.0) != f32_from_f64(1.0 - color.a.get()) {
            dropped(
                &mut losses,
                body.id.as_str(),
                "opacity precision below one percent",
            );
        }
        let packed = (channels[0] << 24) | (channels[1] << 16) | (channels[2] << 8) | 255;
        write!(gui, "<ViewProvider name=\"{name}\"><Properties Count=\"3\"><Property name=\"ShapeColor\" type=\"App::PropertyColor\"><PropertyColor value=\"{packed}\"/></Property><Property name=\"Transparency\" type=\"App::PropertyPercent\"><Integer value=\"{}\"/></Property><Property name=\"Visibility\" type=\"App::PropertyBool\"><Bool value=\"{}\"/></Property></Properties></ViewProvider>",transparency,display.is_shown(&body.id)).map_err(|error| CodecError::Malformed(error.to_string()))?;
        bodies.insert(body.id.clone(), name);
    }
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| !absent.contains(&definition.id))
        .map(|(index, definition)| (definition.id.clone(), format!("Product{index}")))
        .collect::<BTreeMap<_, _>>();
    let below_absent = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| absent.contains(&definition.id))
        .flat_map(|definition| &definition.occurrences)
        .collect::<BTreeSet<_>>();
    let refusal = |occurrence: &Occurrence| {
        if let Some(absence) = presence.absence(&[occurrence]) {
            Some(absence.stated())
        } else if below_absent.contains(&occurrence.id) {
            Some(OUT_OF_PRODUCT)
        } else if occurrence
            .transform
            .as_ref()
            .is_some_and(|transform| !transform.is_proper_rigid())
        {
            Some(
                "its placement mirrors, scales or shears; an FCStd placement is a rotation and \
                 a translation",
            )
        } else {
            None
        }
    };
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .filter(|(_, occurrence)| refusal(occurrence).is_none())
        .map(|(index, occurrence)| (occurrence.id.clone(), format!("Occurrence{index}")))
        .collect::<BTreeMap<_, _>>();
    for definition in &ir.model.product_definitions {
        let Some(name) = definitions.get(&definition.id) else {
            dropped(&mut losses, definition.id.as_str(), OUT_OF_PRODUCT);
            continue;
        };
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
        let children = definition
            .bodies
            .iter()
            .filter_map(|id| bodies.get(id).cloned())
            .chain(
                definition
                    .occurrences
                    .iter()
                    .filter_map(|id| occurrences.get(id).cloned()),
            )
            .collect::<Vec<_>>();
        group(&mut builder, name, &children)?;
        dropped(
            &mut losses,
            definition.id.as_str(),
            "product fields other than label, body membership and occurrence membership",
        );
    }
    for occurrence in &ir.model.occurrences {
        if let Some(reason) = refusal(occurrence) {
            dropped(&mut losses, occurrence.id.as_str(), reason);
            continue;
        }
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
    for edge in &ir.geometry.edges {
        if held.contains(edge.id.as_str()) && edge.carrier.param_range().is_none() {
            losses.push(FreecadLossCode::WriterIntervalAssumed.note(format!(
                "FCStd export uses a full turn for closed conic edge {} without a stated interval",
                edge.id
            )));
        }
    }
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
        let colored = display
            .stated(&face.id)
            .is_some_and(|look| look.color.is_some());
        if colored || face.name.is_some() {
            dropped(&mut losses, face.id.as_str(), "face name and face color");
        }
    }
    coverage.product_definitions = ArenaDisposition::Reported;
    coverage.occurrences = ArenaDisposition::Reported;
    note_shortened_texts(&mut losses, &builder);
    let mut body = ExportBody::synthesized(
        builder.archive_bytes()?,
        ir,
        ArenaCoverage::Declared(coverage),
        NativeDispositions::dropped("which topology-only FCStd construction does not write"),
    );
    body.losses = losses;
    body.notes = vec!["schema-4 FCStd document constructed from neutral topology".to_owned()];
    Ok(Synthesis {
        body,
        holds_body: !bodies.is_empty(),
        first_refused,
    })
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

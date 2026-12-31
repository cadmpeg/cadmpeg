// SPDX-License-Identifier: Apache-2.0
//! Schema-4 export from neutral bodies and product structure.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    output_empty, stale_current_geometry, without_faces_and_bodies, without_partial_topology,
    ArenaCoverage, ArenaDisposition, ArenaDispositions, EncodeInput, ExportBody, ListedExportLoss,
    NativeDispositions,
};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{Occurrence, Storage};
use cadmpeg_ir::queries::instances::without_nested_overrides;
use cadmpeg_ir::queries::placed::top_definitions;
use cadmpeg_ir::queries::presence::{Absence, Presence};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::edge_recovery::recover_edge_curves;
use cadmpeg_lower::lowering::lowering_report;
use cadmpeg_lower::placed_bodies::placed_bodies;
use cadmpeg_lower::solved_form_pcurves::with_redrawn_pcurves;

use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;

pub(super) fn dropped(losses: &mut Vec<LossNote>, id: &str, reason: &str) {
    losses.push(
        FreecadLossCode::WriterRecordOmitted.note(format!("FCStd export omits {id}: {reason}")),
    );
}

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

/// The name of the object `index` of its kind, as `FreeCAD` counts them.
pub(super) fn numbered(prefix: &str, index: usize) -> String {
    if index == 0 {
        prefix.to_owned()
    } else {
        format!("{prefix}{index:03}")
    }
}

/// The coordinate system of the container `owner`. `FreeCAD` cannot recompute
/// a Body or a Part without one.
pub(super) fn origin(
    builder: &mut FcstdDocumentBuilder,
    owner: &str,
    index: usize,
) -> Result<(), CodecError> {
    let origin = numbered("Origin", index);
    builder
        .add_object(&origin, "App::Origin")?
        .add_dependency(owner, &origin)?
        .add_property(
            owner,
            "Origin",
            "App::PropertyLink",
            vec![FcstdPropertyValue::attribute("Link", "value", &origin)],
        )?;
    let x = [1.0, 0.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0, 0.0];
    let z = [0.0, 0.0, 1.0, 0.0];
    let neg_z = [0.0, 0.0, -1.0, 0.0];
    let mut links = Vec::new();
    for (role, kind, rows) in [
        ("X_Axis", "App::Line", [x, y, z]),
        ("Y_Axis", "App::Line", [z, x, y]),
        ("Z_Axis", "App::Line", [[0.0, -1.0, 0.0, 0.0], neg_z, x]),
        ("XY_Plane", "App::Plane", [x, y, z]),
        ("XZ_Plane", "App::Plane", [x, neg_z, y]),
        ("YZ_Plane", "App::Plane", [z, x, y]),
    ] {
        let name = numbered(role, index);
        builder
            .add_object(&name, kind)?
            .add_dependency(&origin, &name)?
            .add_property(
                &name,
                "Role",
                "App::PropertyString",
                vec![FcstdPropertyValue::attribute("String", "value", role)],
            )?;
        let frame = Transform::affine(rows)
            .ok_or_else(|| CodecError::Malformed("invalid origin frame".into()))?;
        placement(builder, &name, "Placement", frame)?;
        links.push(FcstdPropertyValue::attribute("Link", "value", name));
    }
    builder.add_property(
        &origin,
        "OriginFeatures",
        "App::PropertyLinkList",
        vec![value(
            "LinkList",
            &[("count", links.len().to_string())],
            links,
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
    let rigid = ProperRigidTransform::new(transform).ok_or_else(|| {
        CodecError::NotImplemented("FCStd placement requires a proper rigid transform".to_owned())
    })?;
    let [[.., px], [.., py], [.., pz]] = transform.affine_rows();
    let [real, i, j, k] = rigid.quaternion();
    let attributes = ["Px", "Py", "Pz", "Q0", "Q1", "Q2", "Q3"]
        .into_iter()
        .zip([px, py, pz, i, j, k, real])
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

pub(super) fn plan(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    synthesize(ctx, input).map(|written| written.body)
}

/// Writes a document of which `FreeCAD` can hold each body with all its faces.
pub(super) fn plan_every_body(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    let written = synthesize(ctx, input)?;
    match written.first_refused {
        Some(refused) => Err(CodecError::NotImplemented(refused)),
        None => Ok(written.body),
    }
}

/// Writes the evaluated bodies and the product structure of a design whose
/// history has no `FreeCAD` form for `reason`, and reports the history as lost.
pub(super) fn plan_without_history(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    reason: &str,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir();
    let mut body = plan(ctx, input)?;
    let mut losses = vec![FreecadLossCode::WriterHistoryOmitted.note(format!(
        "FCStd export leaves out the design history: {reason}"
    ))];
    losses.extend(stale_current_geometry(ir, "FCStd"));
    losses.append(&mut body.losses);
    body.losses = losses;
    if !ir.design.features.is_empty() {
        body.lowering = Some(lowering_report(ir, [], [])?);
    }
    Ok(body)
}

/// A document constructed from neutral bodies and product structure.
struct Synthesis {
    body: ExportBody,
    /// The first body, face or other shell member that the document does not
    /// hold, with the reason.
    first_refused: Option<String>,
}

/// The first of the `written` occurrences of each definition, at which the
/// `App::Part` of the definition stands. A definition is not in the map where
/// each of its occurrences is inside it, because no `FreeCAD` group holds
/// itself.
fn homes(
    model: &Model,
    written: impl Fn(&Occurrence) -> bool,
) -> BTreeMap<&ProductDefinitionId, &Occurrence> {
    let owners: BTreeMap<_, _> = model
        .product_definitions
        .iter()
        .flat_map(|owner| owner.occurrences.iter().map(move |id| (id, &owner.id)))
        .collect();
    let mut homes = BTreeMap::<&ProductDefinitionId, &Occurrence>::new();
    for occurrence in model.occurrences.iter().filter(|row| written(row)) {
        let part = &occurrence.prototype;
        let mut groups = std::iter::successors(owners.get(&occurrence.id), |group| {
            owners.get(&homes.get(*group)?.id)
        });
        if !homes.contains_key(part) && !groups.any(|group| *group == part) {
            homes.insert(part, occurrence);
        }
    }
    homes
}

/// The view provider of a component. `FreeCAD` 1.1 hides an object without one.
fn component_provider(name: &str, home: Option<&Occurrence>) -> String {
    let shown = home.is_none_or(|occurrence| occurrence.visible != Some(false));
    format!("<ViewProvider name=\"{name}\"><Properties Count=\"1\"><Property name=\"Visibility\" type=\"App::PropertyBool\"><Bool value=\"{shown}\"/></Property></Properties></ViewProvider>")
}

const OUT_OF_PRODUCT: &str = "every component that places it is out of the product";

fn synthesize(ctx: &DecodeContext<'_>, input: EncodeInput<'_>) -> Result<Synthesis, CodecError> {
    // An `App::Link` places a component and states nothing inside it.
    let expanded = without_nested_overrides(input.ir());
    let ir = expanded.as_ref().unwrap_or(input.ir());
    let display = cadmpeg_ir::display::DisplayIndex::of(ir);
    let presence = Presence::new(ir);
    let absent = presence.absent_parts();
    let absent_bodies: BTreeSet<&str> = absent.bodies.iter().map(|id| id.as_str()).collect();
    let present = if absent_bodies.is_empty() {
        Cow::Borrowed(ir)
    } else {
        Cow::Owned(without_faces_and_bodies(
            ctx,
            ir,
            &BTreeSet::new(),
            &absent_bodies,
            &mut None,
        )?)
    };
    let (complete, mut losses) = match without_partial_topology(
        ctx,
        &present,
        "FCStd",
        "its shells are written as a compound",
    )? {
        Some((complete, losses)) => (Cow::Owned(complete), losses),
        None => (present, Vec::new()),
    };
    let mut first_refused = losses.first().map(|loss| loss.message.clone());
    let recovered = recover_edge_curves(&complete, ctx)?;
    losses.extend(recovered.sampled.losses(
        |text| FreecadLossCode::EdgePcurveAgreementSampled.note(text),
        |text| FreecadLossCode::EdgePcurveSampledToBspline.note(text),
    ));
    let moved = (recovered.document.geometry.bodies.iter())
        .filter_map(|body| {
            let transform = body.transform.filter(|at| !at.is_proper_rigid())?;
            Some((body.id.clone(), transform))
        })
        .collect();
    let placed = placed_bodies(ctx, &recovered.document, "fcstd:writer", moved)?;
    for record in &placed.untoleranced {
        dropped(
            &mut losses,
            record,
            "the scale of its body moves its tolerance out of the finite range",
        );
    }
    let unplaced: BTreeMap<_, _> = placed.kept.into_iter().collect();
    let (shaped, _) = with_redrawn_pcurves(EvaluationAdmission::Write(ctx), placed.document)?;
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut held = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    let mut providers = Vec::new();
    let topology = super::topology::Source::new(ctx, &shaped);
    let mut refused = BTreeSet::new();
    for id in &absent.bodies {
        dropped(&mut losses, id.as_str(), OUT_OF_PRODUCT);
        refused.insert(id.to_string());
    }
    for (index, body) in shaped.geometry.bodies.iter().enumerate() {
        let written = match unplaced.get(&body.id) {
            Some(reason) => Err(CodecError::NotImplemented(format!(
                "FreeCAD holds no scaled, mirrored or sheared shape, and {reason}"
            ))),
            None => super::topology::body(&topology, body),
        };
        let written = match written {
            Ok(result) => result,
            Err(error) => {
                dropped(&mut losses, body.id.as_str(), &error.to_string());
                refused.insert(body.id.to_string());
                first_refused.get_or_insert_with(|| format!("{}: {error}", body.id));
                continue;
            }
        };
        for member in &written.omitted {
            dropped(&mut losses, &member.id, &member.reason.to_string());
            refused.insert(member.id.clone());
            first_refused.get_or_insert_with(|| format!("{}: {}", member.id, member.reason));
        }
        for face in &written.untrimmed {
            dropped(
                &mut losses,
                face,
                "its boundary does not close in the parameters of its surface, so FreeCAD must \
                 repair the face",
            );
        }
        held.extend(written.held);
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
        builder.add_side_entry(file, written.bytes)?;
        if let Some(transform) = body.transform {
            placement(&mut builder, &name, "Placement", transform)?;
        }
        let color = display
            .color(&body.id)
            .unwrap_or(cadmpeg_ir::topology::Color::from_rgba8(204, 204, 204, 255));
        if !color.is_rgb8() {
            dropped(
                &mut losses,
                body.id.as_str(),
                "color component precision below one byte",
            );
        }
        let [red, green, blue, _] = color.to_rgba8();
        let transparency = ((1.0 - color.a.get()) * 100.0).round();
        // The reader takes the percentage as a binary32 fraction.
        if f32_from_f64(transparency / 100.0) != f32_from_f64(1.0 - color.a.get()) {
            dropped(
                &mut losses,
                body.id.as_str(),
                "opacity precision below one percent",
            );
        }
        let packed = cadmpeg_core::bytes::assemble_u32_be([red, green, blue, 255]);
        providers.push(format!("<ViewProvider name=\"{name}\"><Properties Count=\"3\"><Property name=\"ShapeColor\" type=\"App::PropertyColor\"><PropertyColor value=\"{packed}\"/></Property><Property name=\"Transparency\" type=\"App::PropertyPercent\"><Integer value=\"{}\"/></Property><Property name=\"Visibility\" type=\"App::PropertyBool\"><Bool value=\"{}\"/></Property></Properties></ViewProvider>",transparency,display.is_shown(&body.id)));
        bodies.insert(body.id.clone(), name);
    }
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| !absent.definitions.contains(&definition.id))
        .map(|(index, definition)| (definition.id.clone(), (index, format!("Product{index}"))))
        .collect::<BTreeMap<_, _>>();
    let refusal = |occurrence: &Occurrence| {
        if absent.occurrences.contains(&occurrence.id) {
            let absence = presence.absence(&[occurrence]);
            Some(absence.map_or(OUT_OF_PRODUCT, Absence::stated))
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
    let homes = homes(&ir.model, |occurrence| refusal(occurrence).is_none());
    let is_home = |occurrence: &Occurrence| {
        (homes.get(&occurrence.prototype)).is_some_and(|home| home.id == occurrence.id)
    };
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .filter(|(_, occurrence)| refusal(occurrence).is_none())
        .map(|(index, occurrence)| {
            let name = match definitions.get(&occurrence.prototype) {
                Some((_, part)) if is_home(occurrence) => part.clone(),
                _ => format!("Occurrence{index}"),
            };
            (occurrence.id.clone(), name)
        })
        .collect::<BTreeMap<_, _>>();
    for definition in &ir.model.product_definitions {
        let Some((index, name)) = definitions.get(&definition.id) else {
            dropped(&mut losses, definition.id.as_str(), OUT_OF_PRODUCT);
            continue;
        };
        builder.add_object(name, "App::Part")?;
        origin(&mut builder, name, *index)?;
        let home = homes.get(&definition.id).copied();
        let text = definition
            .name()
            .or_else(|| home?.name.as_deref())
            .unwrap_or(name);
        label(&mut builder, name, text)?;
        if let Some(transform) = home.and_then(|occurrence| occurrence.transform) {
            placement(&mut builder, name, "Placement", transform)?;
        }
        providers.push(component_provider(name, home));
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
        if !definition.instance_bodies.is_empty() {
            let paths = definition
                .instance_bodies
                .iter()
                .map(|entry| {
                    let steps = entry.occurrence.occurrence_ids().map_or_else(
                        || "<unresolved>".to_owned(),
                        |ids| {
                            ids.iter()
                                .map(|id| id.as_str())
                                .collect::<Vec<_>>()
                                .join("/")
                        },
                    );
                    format!("{steps} ({} bodies)", entry.bodies.len())
                })
                .collect::<Vec<_>>()
                .join(", ");
            dropped(
                &mut losses,
                definition.id.as_str(),
                &format!("per-instance body overrides (instance_bodies): {paths}"),
            );
        }
        if let Some(home) = home {
            let written = if definition.name().is_none() {
                "name, prototype"
            } else {
                "prototype"
            };
            dropped(
                &mut losses,
                home.id.as_str(),
                &format!(
                    "occurrence fields other than {written}, placement and visibility; the part \
                     of its definition stands in its place"
                ),
            );
        }
    }
    for occurrence in &ir.model.occurrences {
        if let Some(reason) = refusal(occurrence) {
            dropped(&mut losses, occurrence.id.as_str(), reason);
            continue;
        }
        let name = &occurrences[&occurrence.id];
        let Some((_, prototype)) = definitions.get(&occurrence.prototype) else {
            return Err(CodecError::Malformed(
                "occurrence prototype is absent".to_owned(),
            ));
        };
        if is_home(occurrence) {
            continue;
        }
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
            for property in ["Placement", "LinkPlacement"] {
                placement(&mut builder, name, property, transform)?;
            }
        }
        providers.push(component_provider(name, Some(occurrence)));
        dropped(
            &mut losses,
            occurrence.id.as_str(),
            "occurrence fields other than name, prototype, placement and visibility",
        );
    }
    let tops: BTreeSet<_> = top_definitions(&ir.model)
        .into_iter()
        .map(|top| &top.id)
        .collect();
    losses.extend(
        ListedExportLoss::DefinitionPlaced.note(
            "FCStd",
            "shows each part that it holds, and shows each definition that no written occurrence \
             places once, at the top of the document",
            ir.model
                .product_definitions
                .iter()
                .filter(|definition| {
                    definitions.contains_key(&definition.id)
                        && !homes.contains_key(&definition.id)
                        && !tops.contains(&definition.id)
                        && !matches!(definition.storage, Storage::External(_))
                })
                .map(|definition| definition.id.as_str()),
        ),
    );
    builder.add_side_entry("GuiDocument.xml",format!("<?xml version=\"1.0\"?><Document SchemaVersion=\"1\"><ViewProviderData Count=\"{}\">{}</ViewProviderData></Document>",providers.len(),providers.concat()).into_bytes())?;
    let mut coverage = omitted_coverage();
    macro_rules! topology_coverage {
        ($($arena:ident),*) => {$({
            coverage.$arena = ArenaDisposition::Reported;
            for record in &ir.geometry.$arena {
                let id = record.id.as_str();
                if !(held.contains(id) || refused.contains(id)) {
                    dropped(&mut losses, id, "record is outside the written B-rep");
                }
            }
        })*};
    }
    topology_coverage!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, points, curves, surfaces
    );
    coverage.pcurves = ArenaDisposition::Reported;
    let unwritten = (ir.geometry.pcurves.iter())
        .filter(|pcurve| !held.contains(pcurve.id.as_str()))
        .count();
    if unwritten > 0 {
        dropped(
            &mut losses,
            &format!("{unwritten} parameter curves"),
            "FreeCAD computes those of a plane, and the others have no written form",
        );
    }
    for edge in &ir.geometry.edges {
        if edge.curve().is_some()
            && held.contains(edge.id.as_str())
            && edge.carrier.param_range().is_none()
        {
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
    let written = |face: &&Face| held.contains(face.id.as_str());
    for face in ir.geometry.faces.iter().filter(written) {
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
    if bodies.is_empty() {
        losses.push(output_empty(
            "the FCStd document is written with no body: the document holds no body this \
             writer encodes",
        ));
    }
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
        saved_views: ArenaDisposition::Omitted,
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

// SPDX-License-Identifier: Apache-2.0
//! The v11 design of a Rhino document's history records (§5.2: the records
//! are members of one unordered `Group`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::features::geometry::{FeatureCoordinateFrame, FinitePoint3, FiniteVector3};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use super::{
    feature_id_text, native_record_id, record_keys, EvaluationParameter, HistoryPolyEdge,
    HistoryRecord, InstanceReference, ObjectReference, RecordType, SubdEdgeChain, Value,
};
use crate::polyedge::{EdgeDomains, HistoryReference, Segment};
use crate::settings::{Point3 as RhinoPoint, Vector3 as RhinoVector, Xform};
use crate::wire::Uuid;

/// A Native feature the decoder built from a cage or morph record, installed
/// after geometry commit so the design layer never joins the draft registry.
pub(crate) struct PendingNative {
    pub(crate) id: FeatureId,
    pub(crate) name: Option<String>,
    pub(crate) kind: CodecName,
    pub(crate) native_options: NativeOptions,
    pub(crate) source_settings: NativeOptions,
    pub(crate) native_ref: String,
}

/// The bodies each object of the object table committed, keyed by the
/// object's UUID, for the objects whose UUID no other object holds.
pub(crate) type ObjectBodies = HashMap<Uuid, Vec<BodyId>>;

/// States the design scope of the root definition `root` (stated here where
/// the document holds none), its history group, one `Native` feature per
/// record with its antecedents as selections, the current state each
/// record's descendants hold, and the Native features of cage and morph
/// objects in a second unordered group.
///
/// A document with no history record and no cage or morph object has no
/// design records. Each body stays listed by the definition that owns it
/// (§8.1); a body of a definition the scope spans that no record produces,
/// because no record or several list its object among their descendants, is
/// unproduced (§5.5).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    records: &[HistoryRecord],
    objects: &ObjectBodies,
    root: Option<ProductDefinitionId>,
    natives: &[PendingNative],
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    if records.is_empty() && natives.is_empty() {
        return Ok(());
    }
    let definition = match root {
        Some(root) => root,
        None => root_definition(ctx, ir)?,
    };
    let keys = record_keys(records);
    let ids = keys
        .iter()
        .map(|key| FeatureId::mint(feature_id_text(key)).map_err(CodecError::malformed))
        .collect::<Result<Vec<_>, _>>()?;
    let history = History {
        objects,
        producers: producers(records),
        keys: &keys,
        ids: &ids,
    };
    let mut features = Vec::new();
    let mut containers = Vec::new();
    let mut roots = Vec::new();
    let mut current = Vec::new();
    if !records.is_empty() {
        let group =
            ContainerId::mint("rhino:history:group#records").map_err(CodecError::malformed)?;
        let mut members = BTreeSet::new();
        for (index, record) in records.iter().enumerate() {
            ctx.charge_entities(1, "project Rhino v11 history feature")?;
            let id = ids[index].clone();
            let mut produced = distinct(&record.descendants)
                .flat_map(|descendant| history.bodies(descendant, Some(index)))
                .collect::<Vec<_>>();
            produced.sort();
            produced.dedup();
            current.push(CurrentState {
                at: Position::After(Member::Feature(id.clone())),
                bodies: produced,
                poses: BTreeMap::default(),
                status: EvaluationStatus::Current,
                native_ref: None,
            });
            members.insert(Member::Feature(id.clone()));
            let mut native_options = native_options(ctx, record)?;
            native_options.extend(history.antecedents(ctx, index, record)?);
            features.push(Feature {
                unstated: None,
                id,
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::Native {
                        kind: codec_name(&record.command_id.to_string())?,
                        native_options,
                        source_settings: source_settings(record)?,
                    },
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                native_ref: Some(native_record_id(&keys[index])),
            });
        }
        roots.push(group.clone());
        containers.push(Container::Unordered {
            id: group,
            kind: UnorderedKind::Group,
            members,
        });
    }
    if !natives.is_empty() {
        ctx.charge_entities(1, "project Rhino v11 native object group")?;
        let group =
            ContainerId::mint("rhino:objects:group#native").map_err(CodecError::malformed)?;
        let mut members = BTreeSet::new();
        for pending in natives {
            ctx.charge_entities(1, "project Rhino v11 native object feature")?;
            members.insert(Member::Feature(pending.id.clone()));
            features.push(native_feature(pending));
        }
        roots.push(group.clone());
        containers.push(Container::Unordered {
            id: group,
            kind: UnorderedKind::Group,
            members,
        });
    }
    ctx.charge_entities(2, "project Rhino v11 history scope")?;
    features.sort_by(|a, b| a.id.cmp(&b.id));
    containers.sort_by(|a, b| a.id().cmp(b.id()));
    let unproduced = unproduced(ir, &definition, &current);
    ir.design.features = features;
    ir.design.containers = containers;
    ir.design.scopes.push(DesignScope {
        definition,
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::default(),
        occurrences: BTreeMap::default(),
        current,
        unproduced,
        unstated: None,
    });
    Ok(())
}

/// The bodies of the definitions the scope of `definition` spans that no
/// current state holds (§5.5).
fn unproduced(
    ir: &CadIr,
    definition: &ProductDefinitionId,
    current: &[CurrentState],
) -> BTreeSet<BodyId> {
    let spanned = ir.spanned_definitions(definition);
    let produced = current
        .iter()
        .flat_map(|state| &state.bodies)
        .collect::<HashSet<_>>();
    let geometry = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    ir.model
        .product_definitions
        .iter()
        .filter(|candidate| spanned.contains(candidate.id.as_str()))
        .flat_map(|candidate| {
            candidate.bodies.iter().chain(
                candidate
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
        })
        .filter(|body| geometry.contains(body) && !produced.contains(body))
        .cloned()
        .collect()
}

/// The document's root definition, where the document states none.
fn root_definition(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<ProductDefinitionId, CodecError> {
    ctx.charge_entities(1, "project Rhino v11 root definition")?;
    let id = ProductDefinitionId::mint("rhino:document:definition#root")
        .map_err(CodecError::malformed)?;
    ir.model.product_definitions.push(ProductDefinition::root(
        id.clone(),
        ExternalDocument::default(),
    ));
    Ok(id)
}

/// The record that lists each object among its descendants: `Some` where
/// exactly one record does, `None` where several do.
fn producers(records: &[HistoryRecord]) -> HashMap<&Uuid, Option<usize>> {
    let mut producers = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        for descendant in distinct(&record.descendants) {
            producers
                .entry(descendant)
                .and_modify(|producer| *producer = None)
                .or_insert(Some(index));
        }
    }
    producers
}

/// The non-nil ids of a list, first occurrence of each.
fn distinct(ids: &[Uuid]) -> impl Iterator<Item = &Uuid> {
    let mut seen = HashSet::new();
    ids.iter()
        .filter(move |id| !id.is_nil() && seen.insert(**id))
}

/// What the records of one document say about the objects they name.
struct History<'a> {
    objects: &'a ObjectBodies,
    producers: HashMap<&'a Uuid, Option<usize>>,
    keys: &'a [String],
    ids: &'a [FeatureId],
}

impl History<'_> {
    /// The bodies of `object` where `producer` is the one record that lists
    /// it among its descendants, or, with `None`, where any one record does.
    fn bodies(&self, object: &Uuid, producer: Option<usize>) -> Vec<BodyId> {
        match self.producers.get(object) {
            Some(Some(index)) if producer.is_none_or(|producer| producer == *index) => {
                self.objects.get(object).cloned().unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The record's antecedents, each a pick by its object UUID. A pick of an
    /// object another record produces is anchored after that record, under
    /// `rhino:antecedents.<its key>`; every other pick is anchored `Current`,
    /// under `rhino:antecedents` (§5.8). A pick resolves to the object's bodies where its
    /// anchored state holds them.
    fn antecedents(
        &self,
        ctx: &DecodeContext<'_>,
        index: usize,
        record: &HistoryRecord,
    ) -> Result<NativeOptions, CodecError> {
        let mut groups = BTreeMap::<Option<usize>, Vec<Picked>>::new();
        for object in distinct(&record.antecedents) {
            ctx.charge_entities(1, "project Rhino v11 history antecedent")?;
            let producer = match self.producers.get(object) {
                Some(Some(producer)) if *producer != index => Some(*producer),
                _ => None,
            };
            let bodies = self.bodies(object, None);
            groups.entry(producer).or_default().push(Picked {
                target: PickTarget::Native { within: None },
                context: None,
                native: Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("rhino"),
                    value: NativeNameValue::Text(text(object.to_string())?),
                }),
                domain: None,
                witness: None,
                resolved: (!bodies.is_empty())
                    .then(|| bodies.into_iter().map(EntityRef::Body).collect()),
            });
        }
        let mut options = NativeOptions::default();
        for (producer, picks) in groups {
            let (name, at) = match producer {
                Some(producer) => (
                    format!("antecedents.{}", self.keys[producer]),
                    Anchor::Pinned(Position::After(Member::Feature(self.ids[producer].clone()))),
                ),
                None => ("antecedents".to_owned(), Anchor::Current),
            };
            let picks = Members::new(picks).map_err(CodecError::malformed)?;
            options.insert(
                codec_name(&name)?,
                NativeOption::Selection(Selection {
                    at,
                    picks: Picks::Named(picks),
                    native: None,
                }),
            );
        }
        Ok(options)
    }
}

/// Each value a record stores, under the record's value id (`rhino:value_<id>`,
/// `rhino:value_<id>_<n>` for its n-th repeat). Several elements of one value
/// are one `List`.
fn native_options(
    ctx: &DecodeContext<'_>,
    record: &HistoryRecord,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::default();
    let mut repeats = HashMap::<i32, usize>::new();
    for value in &record.values {
        let repeat = repeats.entry(value.id).or_default();
        let key = if *repeat == 0 {
            format!("value_{}", value.id)
        } else {
            format!("value_{}_{}", value.id, repeat)
        };
        *repeat += 1;
        let Some(option) = value_option(ctx, &value.value)? else {
            continue;
        };
        ctx.charge_entities(1, "project Rhino v11 history option")?;
        options.insert(codec_name(&key)?, option);
    }
    Ok(options)
}

fn value_option(
    ctx: &DecodeContext<'_>,
    value: &Value,
) -> Result<Option<NativeOption>, CodecError> {
    Ok(match value {
        Value::None => None,
        Value::Booleans(values) => wrap(values.iter().map(|value| boolean(*value)).collect()),
        Value::Integers(values) => wrap(
            values
                .iter()
                .map(|value| integer(i64::from(*value)))
                .collect(),
        ),
        Value::Doubles(values) => wrap(values.iter().map(|value| real_or_text(*value)).collect()),
        Value::Colors(values) => wrap(values.iter().map(|value| color(*value)).collect()),
        Value::Points(values) => wrap(values.iter().map(point_option).collect()),
        Value::Vectors(values) => wrap(values.iter().map(vector_option).collect()),
        Value::Transforms(values) => wrap(values.iter().map(transform_option).collect()),
        Value::Strings(values) => wrap(
            values
                .iter()
                .map(|value| text_or_blank(value.clone()))
                .collect(),
        ),
        Value::ObjectReferences(values) => wrap(
            values
                .iter()
                .map(|value| object_reference_option(ctx, value))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Geometries(values) => wrap(
            values
                .iter()
                .map(|value| uuid_text(&value.class_id))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Uuids(values) => wrap(
            values
                .iter()
                .map(uuid_text)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::PolyEdges(values) => wrap(
            values
                .iter()
                .map(|value| polyedge_option(ctx, value))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::SubdEdgeChains(values) => wrap(
            values
                .iter()
                .map(subd_chain_option)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Opaque { type_code, range } => Some(NativeOption::List(vec![
            integer(i64::from(*type_code)),
            integer_index(range.start)?,
            integer_index(range.end)?,
        ])),
    })
}

pub(crate) fn wrap(mut values: Vec<NativeOption>) -> Option<NativeOption> {
    match values.len() {
        0 => None,
        1 => Some(values.remove(0)),
        _ => Some(NativeOption::List(values)),
    }
}

pub(crate) fn boolean(value: bool) -> NativeOption {
    NativeOption::Bool(Dimension::Literal(value))
}

pub(crate) fn integer(value: i64) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value))
}

fn integer_index(value: usize) -> Result<NativeOption, CodecError> {
    i64::try_from(cadmpeg_core::decode::u64_from_index(value))
        .map(integer)
        .map_err(|_| CodecError::malformed("Rhino index exceeds i64"))
}

pub(crate) fn real(value: FiniteReal) -> NativeOption {
    NativeOption::Real(Dimension::Literal(value))
}

fn real_or_text(value: f64) -> NativeOption {
    FiniteReal::new(value).map_or_else(|| text_or_blank(value.to_string()), real)
}

fn color(value: [u8; 4]) -> NativeOption {
    NativeOption::List(
        value
            .into_iter()
            .map(|channel| integer(i64::from(channel)))
            .collect(),
    )
}

fn point_option(value: &RhinoPoint) -> NativeOption {
    NativeOption::Point(FinitePoint3::from(value.0))
}

fn vector_option(value: &RhinoVector) -> NativeOption {
    vector_from_finite(value.0)
}

pub(crate) fn transform_option(value: &Xform) -> NativeOption {
    frame_from_xform(value).map_or_else(
        || {
            NativeOption::List(
                value
                    .0
                    .get()
                    .into_iter()
                    .map(|component| {
                        FiniteReal::new(component)
                            .map_or_else(|| text_or_blank(component.to_string()), real)
                    })
                    .collect(),
            )
        },
        NativeOption::Frame,
    )
}

pub(crate) fn transform_from_vector(values: cadmpeg_ir::units::FiniteVector<16>) -> NativeOption {
    transform_option(&Xform(values))
}

fn frame_from_xform(value: &Xform) -> Option<FrameValue> {
    let m = value.0.get();
    if m[12] != 0.0 || m[13] != 0.0 || m[14] != 0.0 || m[15] != 1.0 {
        return None;
    }
    let origin = Point3::new(m[3], m[7], m[11]);
    let x_axis = Vector3::new(m[0], m[4], m[8]);
    let y_axis = Vector3::new(m[1], m[5], m[9]);
    let z_axis = Vector3::new(m[2], m[6], m[10]);
    let frame = FeatureCoordinateFrame::new(origin, x_axis, y_axis, z_axis)?;
    Some(FrameValue {
        origin: frame.origin(),
        x_axis: frame.x_axis(),
        y_axis: frame.y_axis(),
        z_axis: frame.z_axis(),
    })
}

pub(crate) fn text_or_blank(value: String) -> NativeOption {
    NonBlankString::new(value.clone())
        .map(|value| NativeOption::Text(Dimension::Literal(value)))
        .or_else(|| BlankText::new(value).map(NativeOption::Blank))
        .unwrap_or_else(blank)
}

fn blank() -> NativeOption {
    match BlankText::new(String::new()) {
        Some(text) => NativeOption::Blank(text),
        None => NativeOption::List(Vec::new()),
    }
}

fn uuid_text(value: &Uuid) -> Result<NativeOption, CodecError> {
    Ok(NativeOption::Text(Dimension::Literal(text(
        value.to_string(),
    )?)))
}

fn object_pick(ctx: &DecodeContext<'_>, object: &Uuid) -> Result<Picked, CodecError> {
    ctx.charge_entities(1, "project Rhino v11 history object pick")?;
    Ok(Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("rhino"),
            value: NativeNameValue::Text(text(object.to_string())?),
        }),
        domain: None,
        witness: None,
        resolved: None,
    })
}

fn object_selection(ctx: &DecodeContext<'_>, object: &Uuid) -> Result<NativeOption, CodecError> {
    let picks = Members::new(vec![object_pick(ctx, object)?]).map_err(CodecError::malformed)?;
    Ok(NativeOption::Selection(Selection {
        at: Anchor::Current,
        picks: Picks::Named(picks),
        native: None,
    }))
}

fn object_reference_option(
    ctx: &DecodeContext<'_>,
    value: &ObjectReference,
) -> Result<NativeOption, CodecError> {
    let mut fields = vec![
        object_selection(ctx, &value.object_id)?,
        integer(i64::from(value.component[0])),
        integer(i64::from(value.component[1])),
        integer(i64::from(value.geometry_type)),
        point_option(&value.point),
        evaluation_option(&value.evaluation),
        integer(i64::from(value.osnap_mode)),
    ];
    if let Some(path) = wrap(
        value
            .instance_path
            .iter()
            .map(instance_reference_option)
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        fields.push(path);
    }
    Ok(NativeOption::List(fields))
}

fn evaluation_option(value: &EvaluationParameter) -> NativeOption {
    let mut fields = vec![
        integer(i64::from(value.parameter_type)),
        integer(i64::from(value.component[0])),
        integer(i64::from(value.component[1])),
        wrap(
            value
                .parameters
                .iter()
                .map(|value| real_or_text(*value))
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
    ];
    for interval in value.intervals {
        match interval {
            Some([start, end]) => fields.push(NativeOption::List(vec![
                real_or_text(start),
                real_or_text(end),
            ])),
            None => fields.push(blank()),
        }
    }
    NativeOption::List(fields)
}

fn instance_reference_option(value: &InstanceReference) -> Result<NativeOption, CodecError> {
    let mut fields = vec![
        uuid_text(&value.reference_id)?,
        transform_option(&value.transform),
        uuid_text(&value.definition_id)?,
        integer(i64::from(value.geometry_index)),
    ];
    if let Some(evaluation) = &value.evaluation {
        fields.push(integer(i64::from(evaluation.component[0])));
        fields.push(integer(i64::from(evaluation.component[1])));
        fields.push(evaluation_option(&evaluation.parameter));
    }
    Ok(NativeOption::List(fields))
}

fn polyedge_option(
    ctx: &DecodeContext<'_>,
    value: &HistoryPolyEdge,
) -> Result<NativeOption, CodecError> {
    let mut fields = vec![
        wrap(
            value
                .polyedge
                .parameters
                .iter()
                .map(|value| real_or_text(*value))
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
        integer(i64::from(value.evaluation_mode)),
    ];
    for segment in &value.polyedge.segments {
        fields.push(segment_option(ctx, segment)?);
    }
    Ok(NativeOption::List(fields))
}

fn segment_option(
    ctx: &DecodeContext<'_>,
    segment: &Segment<HistoryReference>,
) -> Result<NativeOption, CodecError> {
    let mut fields = vec![
        object_reference_option(ctx, &segment.reference.curve)?,
        boolean(segment.reversed),
        interval_option(segment.domain),
        interval_option(segment.reference.sub_domain),
        interval_option(segment.proxy_domain),
    ];
    if let Some(EdgeDomains { edge, trim }) = segment.reference.domains {
        fields.push(interval_option(edge));
        fields.push(interval_option(trim));
    }
    Ok(NativeOption::List(fields))
}

fn interval_option(value: [f64; 2]) -> NativeOption {
    NativeOption::List(vec![real_or_text(value[0]), real_or_text(value[1])])
}

fn subd_chain_option(value: &SubdEdgeChain) -> Result<NativeOption, CodecError> {
    let mut fields = vec![uuid_text(&value.subd_id)?];
    for edge in &value.edges {
        fields.push(NativeOption::List(vec![
            integer(i64::from(edge.id)),
            boolean(edge.reversed),
        ]));
    }
    Ok(NativeOption::List(fields))
}

fn source_settings(record: &HistoryRecord) -> Result<NativeOptions, CodecError> {
    let mut settings = NativeOptions::default();
    settings.insert(
        codec_name("record_version")?,
        integer(i64::from(record.version)),
    );
    settings.insert(
        codec_name("record_type")?,
        NativeOption::Text(Dimension::Literal(text(
            match record.record_type {
                RecordType::HistoryParameters => "history_parameters",
                RecordType::FeatureParameters => "feature_parameters",
            }
            .to_owned(),
        )?)),
    );
    settings.insert(
        codec_name("copy_on_replace")?,
        boolean(record.copy_on_replace),
    );
    Ok(settings)
}

fn native_feature(pending: &PendingNative) -> Feature {
    Feature {
        unstated: None,
        id: pending.id.clone(),
        name: pending.name.clone(),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Native {
                kind: pending.kind.clone(),
                native_options: pending.native_options.clone(),
                source_settings: pending.source_settings.clone(),
            },
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        native_ref: Some(pending.native_ref.clone()),
    }
}

/// A native option key or operation kind, `rhino:<name>` (§2.7).
pub(crate) fn codec_name(name: &str) -> Result<CodecName, CodecError> {
    CodecName::new(&cadmpeg_ir::codec_id!("rhino"), name)
        .ok_or_else(|| CodecError::malformed("Rhino v11 history name is blank"))
}

fn text(value: String) -> Result<NonBlankString, CodecError> {
    NonBlankString::new(value)
        .ok_or_else(|| CodecError::malformed("Rhino v11 history text is blank"))
}

/// A Native feature for a decoded NURBS cage.
pub(crate) fn cage_native(
    cage: &crate::cage::Cage,
    key: cadmpeg_ir::ids::IdentityKey,
    name: Option<String>,
    native_ref: String,
) -> Result<PendingNative, CodecError> {
    let id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "cage", "feature"),
        key,
    );
    let mut native_options = NativeOptions::default();
    native_options.insert(codec_name("dimension")?, integer_index(cage.dimension)?);
    native_options.insert(codec_name("rational")?, boolean(cage.rational()));
    if let Some(orders) = wrap(
        cage.orders
            .iter()
            .map(|order| integer_index(*order))
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        native_options.insert(codec_name("orders")?, orders);
    }
    if let Some(counts) = wrap(
        cage.counts
            .iter()
            .map(|count| integer_index(*count))
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        native_options.insert(codec_name("counts")?, counts);
    }
    for (axis, knots) in ["u_knots", "v_knots", "w_knots"]
        .into_iter()
        .zip(&cage.knots)
    {
        if let Some(knots) = wrap(knots.iter().copied().map(real).collect()) {
            native_options.insert(codec_name(axis)?, knots);
        }
    }
    if let Some(points) = wrap(
        cage.control_points
            .iter()
            .map(|point| control_point_option(point))
            .collect(),
    ) {
        native_options.insert(codec_name("control_points")?, points);
    }
    if let Some(weights) = &cage.weights {
        if let Some(weights) = wrap(
            weights
                .iter()
                .map(|weight| real_or_text(weight.get()))
                .collect(),
        ) {
            native_options.insert(codec_name("weights")?, weights);
        }
    }
    let mut source_settings = NativeOptions::default();
    source_settings.insert(
        codec_name("source_offset")?,
        integer_index(cage.source_range.start)?,
    );
    Ok(PendingNative {
        id,
        name,
        kind: codec_name("nurbs_cage")?,
        native_options,
        source_settings,
        native_ref,
    })
}

fn control_point_option(point: &[cadmpeg_ir::scalar::FiniteReal]) -> NativeOption {
    if let [x, y, z] = point {
        NativeOption::Point(FinitePoint3::from_coordinates(*x, *y, *z))
    } else {
        wrap(point.iter().copied().map(real).collect())
            .unwrap_or_else(|| NativeOption::List(Vec::new()))
    }
}

/// A Native feature for a decoded morph control.
pub(crate) fn morph_native(
    morph: &crate::morph::Morph,
    key: cadmpeg_ir::ids::IdentityKey,
    name: Option<String>,
    native_ref: String,
    mut resolve_captive: impl FnMut(crate::wire::Uuid) -> Option<String>,
) -> Result<PendingNative, CodecError> {
    use crate::morph::Control;
    let id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "morph", "feature"),
        key,
    );
    let mut native_options = NativeOptions::default();
    match &morph.control {
        Control::Curve { start, end } => {
            native_options.insert(codec_name("variant")?, text_or_blank("curve".to_owned()));
            native_options.insert(codec_name("start")?, nurbs_curve_option(start));
            native_options.insert(codec_name("end")?, nurbs_curve_option(end));
        }
        Control::Surface { start, end } => {
            native_options.insert(codec_name("variant")?, text_or_blank("surface".to_owned()));
            native_options.insert(codec_name("start")?, nurbs_surface_option(start));
            native_options.insert(codec_name("end")?, nurbs_surface_option(end));
        }
        Control::Cage {
            start_transform,
            end,
        } => {
            native_options.insert(codec_name("variant")?, text_or_blank("cage".to_owned()));
            native_options.insert(
                codec_name("start_transform")?,
                transform_from_vector(*start_transform),
            );
            native_options.extend(cage_fields("end", end)?);
        }
    }
    native_options.insert(
        codec_name("tolerance")?,
        real_or_text(morph.tolerance.get()),
    );
    native_options.insert(codec_name("quick_preview")?, boolean(morph.quick_preview));
    native_options.insert(
        codec_name("preserve_structure")?,
        boolean(morph.preserve_structure),
    );
    let resolved = morph
        .captive_ids
        .iter()
        .map(|id| resolve_captive(*id))
        .collect::<Vec<_>>();
    let captives = morph
        .captive_ids
        .iter()
        .zip(&resolved)
        .map(|(id, record)| captive_pick(id, record.clone()))
        .collect::<Result<Vec<_>, _>>()?;
    match Members::<_, cadmpeg_ir::design::selection::Ordered>::new(captives) {
        Ok(picks) if !picks.as_slice().is_empty() => {
            native_options.insert(
                codec_name("captives")?,
                NativeOption::OrderedSelection(Selection {
                    at: Anchor::Current,
                    picks: cadmpeg_ir::design::selection::Picks::Named(picks),
                    native: None,
                }),
            );
        }
        _ => {
            if let Some(ids) = wrap(
                morph
                    .captive_ids
                    .iter()
                    .map(uuid_text)
                    .collect::<Result<Vec<_>, _>>()?,
            ) {
                native_options.insert(codec_name("captive_ids")?, ids);
            }
        }
    }
    for (index, record) in resolved.into_iter().enumerate() {
        if let Some(record) = record {
            native_options.insert(
                codec_name(&format!("captive_{index}_object"))?,
                text_or_blank(record),
            );
        }
    }
    if let Some(localizers) = wrap(morph.localizers.iter().map(localizer_option).collect()) {
        native_options.insert(codec_name("localizers")?, localizers);
    }
    let mut source_settings = NativeOptions::default();
    source_settings.insert(
        codec_name("source_offset")?,
        integer_index(morph.source_range.start)?,
    );
    Ok(PendingNative {
        id,
        name,
        kind: codec_name("morph_control")?,
        native_options,
        source_settings,
        native_ref,
    })
}

fn captive_pick(object: &Uuid, _resolved: Option<String>) -> Result<Picked, CodecError> {
    Ok(Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("rhino"),
            value: NativeNameValue::Text(text(object.to_string())?),
        }),
        domain: None,
        witness: None,
        resolved: None,
    })
}

fn cage_fields(prefix: &str, cage: &crate::cage::Cage) -> Result<NativeOptions, CodecError> {
    let pending = cage_native(
        cage,
        cadmpeg_ir::ids::IdentityKey::try_new(format!("{prefix}-cage"))
            .map_err(|error| CodecError::malformed(error.to_string()))?,
        None,
        prefix.to_owned(),
    )?;
    let mut options = NativeOptions::default();
    for (name, value) in pending.native_options {
        let key = name
            .as_str()
            .strip_prefix("rhino:")
            .ok_or_else(|| CodecError::malformed("Rhino cage option is not a rhino name"))?;
        options.insert(codec_name(&format!("{prefix}_{key}"))?, value);
    }
    Ok(options)
}

fn localizer_option(localizer: &crate::morph::Localizer) -> NativeOption {
    let mut fields = vec![
        integer(i64::from(localizer.kind.0)),
        NativeOption::Point(FinitePoint3::from(localizer.point)),
        vector_from_finite(localizer.vector),
        NativeOption::List(
            localizer
                .interval
                .get()
                .into_iter()
                .map(real_or_text)
                .collect(),
        ),
    ];
    if let Some(curve) = &localizer.curve {
        fields.push(nurbs_curve_option(curve));
    }
    if let Some(surface) = &localizer.surface {
        fields.push(nurbs_surface_option(surface));
    }
    NativeOption::List(fields)
}

fn vector_from_finite(value: cadmpeg_ir::units::FiniteVector<3>) -> NativeOption {
    let [x, y, z] = value.get();
    match FiniteVector3::new(Vector3::new(x, y, z)) {
        Some(vector) => NativeOption::Vector(vector),
        None => wrap(value.get().into_iter().map(real_or_text).collect())
            .unwrap_or_else(|| NativeOption::List(Vec::new())),
    }
}

fn nurbs_curve_option(curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve) -> NativeOption {
    let (degree, knots, poles, periodic) = curve.clone().into_parts();
    NativeOption::List(vec![
        integer(i64::from(degree)),
        wrap(knots.as_slice().iter().copied().map(real_or_text).collect())
            .unwrap_or_else(|| NativeOption::List(Vec::new())),
        poles_option(&poles),
        boolean(periodic),
    ])
}

fn poles_option(poles: &cadmpeg_ir::geometry::nurbs::NurbsPoles3<FinitePoint3>) -> NativeOption {
    match poles {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            wrap(points.iter().copied().map(NativeOption::Point).collect())
                .unwrap_or_else(|| NativeOption::List(Vec::new()))
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => wrap(
            points
                .iter()
                .map(|pole| {
                    NativeOption::List(vec![
                        NativeOption::Point(pole.point),
                        real_or_text(pole.weight.get()),
                    ])
                })
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
    }
}

fn nurbs_surface_option(surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface) -> NativeOption {
    NativeOption::List(vec![
        integer(i64::from(surface.u_degree())),
        integer(i64::from(surface.v_degree())),
        wrap(
            surface
                .u_knots()
                .as_slice()
                .iter()
                .copied()
                .map(real_or_text)
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
        wrap(
            surface
                .v_knots()
                .as_slice()
                .iter()
                .copied()
                .map(real_or_text)
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
        pole_grid_option(surface.pole_grid()),
        boolean(surface.normal_reversed()),
        boolean(surface.u_periodic()),
        boolean(surface.v_periodic()),
    ])
}

fn pole_grid_option(
    grid: &cadmpeg_ir::geometry::nurbs::NurbsPoleGrid<FinitePoint3>,
) -> NativeOption {
    match grid {
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Polynomial { rows } => wrap(
            rows.iter()
                .map(|row| {
                    wrap(row.iter().copied().map(NativeOption::Point).collect())
                        .unwrap_or_else(|| NativeOption::List(Vec::new()))
                })
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Rational { rows } => wrap(
            rows.iter()
                .map(|row| {
                    wrap(
                        row.iter()
                            .map(|pole| {
                                NativeOption::List(vec![
                                    NativeOption::Point(pole.point),
                                    real_or_text(pole.weight.get()),
                                ])
                            })
                            .collect(),
                    )
                    .unwrap_or_else(|| NativeOption::List(Vec::new()))
                })
                .collect(),
        )
        .unwrap_or_else(|| NativeOption::List(Vec::new())),
    }
}

#[cfg(test)]
mod tests;

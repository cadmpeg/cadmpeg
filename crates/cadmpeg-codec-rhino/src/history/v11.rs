// SPDX-License-Identifier: Apache-2.0
//! The v11 design of a Rhino document's history records (§5.2: the records
//! are members of one unordered `Group`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Members, Picked, Picks, Selection};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::CadIr;

use super::{
    feature_id_text, native_record_id, record_keys, EmbeddedGeometry, EvaluationParameter,
    HistoryPolyEdge, HistoryRecord, ObjectReference, SubdEdgeChain, Value,
};
use crate::chunks::ArchiveVersion;
use crate::curves::{DecodedGeometry, GeometryError};
use crate::loss::RhinoLossCode;
use crate::mesh::MeshExpand;
use crate::settings::MillimeterScale;
use crate::surfaces::DecodedSurface;
use crate::wire::Uuid;

mod objects;
pub(crate) mod options;

pub(crate) use objects::{NativeObject, PendingNative};
pub(crate) use options::is_unset;

use options::{
    boolean, codec_name, integer, pick, real_list, scalar, text_or_blank, unset, uuid, Options,
    Space,
};

/// The bodies each object of the object table committed, keyed by the
/// object's UUID, for the objects whose UUID no other object holds.
pub(crate) type ObjectBodies = HashMap<Uuid, Vec<BodyId>>;

/// What the values of the history records are read with.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) expand: MeshExpand<'a>,
    pub(crate) archive: ArchiveVersion,
    /// `None` where the document binds no length unit.
    pub(crate) scale: Option<MillimeterScale>,
}

/// The design of one document.
pub(crate) struct Design {
    pub(crate) features: Vec<Feature>,
    pub(crate) containers: Vec<Container>,
    pub(crate) scope: DesignScope,
    pub(crate) losses: Vec<LossNote>,
}

/// The design scope of the root definition `root`: its history group, one
/// `Native` feature per record with its antecedents as selections, the
/// current state each record's descendants hold, and the Native features of
/// the objects `natives` states in a second unordered group.
///
/// Each body stays listed by the definition that owns it (§8.1); a body of a
/// definition the scope spans that no record produces, because no record or
/// several list its object among their descendants, is unproduced (§5.5).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    records: &[HistoryRecord],
    objects: &ObjectBodies,
    source: Source<'_>,
    root: ProductDefinitionId,
    natives: &[PendingNative],
    ir: &CadIr,
) -> Result<Design, CodecError> {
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
    let mut unread = Unread::default();
    let mut unplaced = 0_usize;
    if !records.is_empty() {
        let group =
            ContainerId::mint("rhino:history:group#records").map_err(CodecError::malformed)?;
        let mut members = BTreeSet::new();
        for (index, record) in records.iter().enumerate() {
            ctx.charge_entities(1, "project Rhino v11 history feature")?;
            let id = ids[index].clone();
            let mut produced = distinct(&record.descendants)
                .flat_map(|descendant| history.produced(descendant, index))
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
            let mut values = Values {
                options: Options::new(ctx),
                history: &history,
                source,
                record: index,
                unread: Unread::default(),
            };
            values.antecedents(record)?;
            values.record(record)?;
            let Values {
                options,
                unread: missing,
                ..
            } = values;
            unread.add(&missing);
            features.push(native_feature(
                id,
                None,
                FeatureOperation::Native {
                    kind: codec_name(&record.command_id.to_string())?,
                    marker: None,
                    native_options: options.into_map(),
                    source_settings: source_settings(record)?,
                },
                missing.any().then_some(Unstated::Members),
                native_record_id(&keys[index]),
            ));
        }
        roots.push(group.clone());
        containers.push(Container::Unordered {
            name: None,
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
            if pending.unstated.is_some() {
                unplaced += 1;
            }
            let mut native_options = pending.native_options.clone();
            for (key, picks) in &pending.picks {
                // A pick of a member of another unordered container is
                // anchored `Current` (§5.8).
                let selection = history.selection(ctx, Anchor::Current, distinct(picks))?;
                native_options.insert(key.clone(), selection);
            }
            features.push(native_feature(
                pending.id.clone(),
                pending.name.clone(),
                FeatureOperation::Native {
                    kind: pending.kind.clone(),
                    marker: None,
                    native_options,
                    source_settings: NativeOptions::default(),
                },
                pending.unstated,
                pending.native_ref.clone(),
            ));
        }
        roots.push(group.clone());
        containers.push(Container::Unordered {
            name: None,
            id: group,
            kind: UnorderedKind::Group,
            members,
        });
    }
    ctx.charge_entities(2, "project Rhino v11 history scope")?;
    features.sort_by(|a, b| a.id.cmp(&b.id));
    containers.sort_by(|a, b| a.id().cmp(b.id()));
    let unproduced = unproduced(ir, &root, &current);
    let mut losses = unread.losses();
    if unplaced != 0 {
        losses.push(
            RhinoLossCode::ReferenceNativeValuesNotStated.note(format_args!(
                "{unplaced} insert(s) of a native object state only some of its values"
            )),
        );
    }
    Ok(Design {
        features,
        containers,
        scope: DesignScope {
            definition: root,
            roots,
            active_configuration: None,
            active_arrangements: BTreeSet::default(),
            occurrences: BTreeMap::default(),
            current,
            unproduced,
            unstated: None,
        },
        losses,
    })
}

/// The stored values a feature does not state, by cause.
#[derive(Default)]
struct Unread {
    /// Embedded geometry with no native form, or whose form holds only some
    /// of its stored values.
    unformed: usize,
    /// Embedded geometry with no coordinate unit.
    unbound: usize,
    /// Embedded geometry of a readable class whose decode failed.
    failed: usize,
    /// Values of a type with no grammar.
    opaque: usize,
    /// Edge chains whose redundant counts disagree.
    chains: usize,
    /// Repairs of optional channels of a stated geometry.
    repairs: usize,
}

impl Unread {
    fn any(&self) -> bool {
        self.unformed + self.unbound + self.failed + self.opaque + self.chains != 0
    }

    fn add(&mut self, other: &Self) {
        self.unformed += other.unformed;
        self.unbound += other.unbound;
        self.failed += other.failed;
        self.opaque += other.opaque;
        self.chains += other.chains;
        self.repairs += other.repairs;
    }

    fn losses(&self) -> Vec<LossNote> {
        [
            (
                RhinoLossCode::HistoryGeometryNotTransferred,
                self.unformed,
                "embedded history geometry value(s) have no native form or are stated in part",
            ),
            (
                RhinoLossCode::HistoryGeometryNotTransferred,
                self.unbound,
                "embedded history geometry value(s) have no coordinate-unit binding",
            ),
            (
                RhinoLossCode::HistoryEmbeddedGeometryDropped,
                self.failed,
                "embedded history geometry value(s) could not be decoded",
            ),
            (
                RhinoLossCode::HistoryValueNotTransferred,
                self.opaque,
                "history value(s) of a type with no grammar are retained in their record",
            ),
            (
                RhinoLossCode::RedundantFieldRepaired,
                self.repairs,
                "history geometry optional channel repair(s)",
            ),
        ]
        .into_iter()
        .filter(|(_, count, _)| *count != 0)
        .map(|(code, count, text)| code.note(format_args!("{count} {text}")))
        .collect()
    }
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

/// The record that lists each object among its descendants: `Some` where
/// exactly one record does, `None` where several do.
pub(super) fn producers(records: &[HistoryRecord]) -> HashMap<&Uuid, Option<usize>> {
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
    /// The bodies of `object` where `record` is the one record that lists it
    /// among its descendants.
    fn produced(&self, object: &Uuid, record: usize) -> Vec<BodyId> {
        match self.producers.get(object) {
            Some(Some(producer)) if *producer == record => {
                self.objects.get(object).cloned().unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The one other record that produces `object`.
    fn producer(&self, object: &Uuid, record: usize) -> Option<usize> {
        self.producers
            .get(object)
            .copied()
            .flatten()
            .filter(|producer| *producer != record)
    }

    /// The state a record's pick of `producer`'s object resolves in (§5.8).
    fn anchor(&self, producer: Option<usize>) -> Anchor {
        match producer {
            Some(producer) => {
                Anchor::Pinned(Position::After(Member::Feature(self.ids[producer].clone())))
            }
            None => Anchor::Current,
        }
    }

    /// A pick of an object by its UUID. It resolves to the object's bodies,
    /// unless several records produce the object.
    fn pick(&self, object: &Uuid) -> Result<Picked, CodecError> {
        let bodies = match self.producers.get(object) {
            Some(None) => None,
            Some(Some(_)) | None => self.objects.get(object),
        };
        pick(
            object.to_string(),
            bodies.map(|bodies| bodies.iter().cloned().map(EntityRef::Body).collect()),
        )
    }

    fn selection<'o>(
        &self,
        ctx: &DecodeContext<'_>,
        at: Anchor,
        objects: impl IntoIterator<Item = &'o Uuid>,
    ) -> Result<NativeOption, CodecError> {
        let picks = objects
            .into_iter()
            .map(|object| {
                ctx.charge_entities(1, "project Rhino v11 object pick")?;
                self.pick(object)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(NativeOption::Selection(Selection {
            at,
            picks: Picks::Named(Members::new(picks).map_err(CodecError::malformed)?),
            native: None,
        }))
    }
}

/// The options of one history record under construction.
struct Values<'h, 'a, 'c, 'd> {
    options: Options<'c, 'd>,
    history: &'h History<'a>,
    source: Source<'h>,
    record: usize,
    unread: Unread,
}

impl Values<'_, '_, '_, '_> {
    /// The record's antecedents, each a pick by its object UUID. A pick of an
    /// object another record produces is anchored after that record, under
    /// `rhino:antecedents.<its key>`; every other pick is anchored `Current`,
    /// under `rhino:antecedents` (§5.8).
    fn antecedents(&mut self, record: &HistoryRecord) -> Result<(), CodecError> {
        let mut groups = BTreeMap::<Option<usize>, Vec<&Uuid>>::new();
        for object in distinct(&record.antecedents) {
            groups
                .entry(self.history.producer(object, self.record))
                .or_default()
                .push(object);
        }
        for (producer, objects) in groups {
            let key = match producer {
                Some(producer) => format!("antecedents.{}", self.history.keys[producer]),
                None => "antecedents".to_owned(),
            };
            let at = self.history.anchor(producer);
            let selection = self.history.selection(self.options.ctx, at, objects)?;
            self.options.set(&key, selection)?;
        }
        Ok(())
    }

    /// Each value the record stores, under its value id: `value_<id>`, or
    /// `value_<id>_<n>` for its n-th repeat.
    fn record(&mut self, record: &HistoryRecord) -> Result<(), CodecError> {
        let mut repeats = HashMap::<i32, usize>::new();
        for value in &record.values {
            let repeat = repeats.entry(value.id).or_default();
            let key = if *repeat == 0 {
                format!("value_{}", value.id)
            } else {
                format!("value_{}_{}", value.id, repeat)
            };
            *repeat += 1;
            self.options
                .integer(&format!("{key}.type"), value.value.type_code())?;
            self.value(&key, &value.value)?;
        }
        Ok(())
    }

    fn value(&mut self, key: &str, value: &Value) -> Result<(), CodecError> {
        let options = &mut self.options;
        let scale = self.source.scale;
        let mut list = |values: Vec<NativeOption>| options.set(key, NativeOption::List(values));
        match value {
            Value::None => Ok(()),
            Value::Booleans(values) => list(values.iter().map(|value| boolean(*value)).collect()),
            Value::Integers(values) => list(
                values
                    .iter()
                    .map(|value| integer(i64::from(*value)))
                    .collect(),
            ),
            Value::Doubles(values) => list(
                values
                    .iter()
                    .map(|value| scalar(*value).unwrap_or_else(unset))
                    .collect(),
            ),
            Value::Colors(values) => list(values.iter().map(|value| color(*value)).collect()),
            Value::Points(values) => {
                let values = values.iter().map(|value| value.0.get()).collect::<Vec<_>>();
                options.points(key, &values, scale)
            }
            Value::Vectors(values) => list(
                values
                    .iter()
                    .map(|value| {
                        if value.0.get().into_iter().any(is_unset) {
                            unset()
                        } else {
                            vector(value.0)
                        }
                    })
                    .collect(),
            ),
            Value::Transforms(values) => options.transforms(key, values, scale),
            Value::Strings(values) => list(
                values
                    .iter()
                    .map(|value| text_or_blank(value.clone()))
                    .collect(),
            ),
            Value::Uuids(values) => list(values.iter().map(uuid).collect()),
            Value::ObjectReferences(values) => self.elements(key, values, |this, prefix, value| {
                this.object_reference(prefix, value)
            }),
            Value::Geometries(values) => self.elements(key, values, Self::geometry),
            Value::PolyEdges(values) => self.elements(key, values, Self::polyedge),
            Value::SubdEdgeChains(values) => self.elements(key, values, Self::subd_edge_chain),
            Value::Opaque { .. } => {
                self.unread.opaque += 1;
                Ok(())
            }
        }
    }

    fn elements<T>(
        &mut self,
        key: &str,
        values: &[T],
        state: impl Fn(&mut Self, &str, &T) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.options.count(&format!("{key}.count"), values.len())?;
        for (index, value) in values.iter().enumerate() {
            state(self, &format!("{key}.{index}"), value)?;
        }
        Ok(())
    }

    fn object(&mut self, key: &str, object: &Uuid) -> Result<(), CodecError> {
        if object.is_nil() {
            return Ok(());
        }
        let at = self
            .history
            .anchor(self.history.producer(object, self.record));
        let selection = self.history.selection(self.options.ctx, at, [object])?;
        self.options.set(key, selection)
    }

    fn object_reference(
        &mut self,
        prefix: &str,
        value: &ObjectReference,
    ) -> Result<(), CodecError> {
        let scale = self.source.scale;
        self.object(&format!("{prefix}.object"), &value.object_id)?;
        let options = &mut self.options;
        options.component(prefix, value.component)?;
        options.integer(&format!("{prefix}.geometry_type"), value.geometry_type)?;
        options.point(&format!("{prefix}.point"), value.point.0.get(), scale)?;
        evaluation(options, &format!("{prefix}.evaluation"), &value.evaluation)?;
        if let Some(osnap_mode) = value.osnap_mode {
            options.integer(&format!("{prefix}.osnap_mode"), osnap_mode)?;
        }
        options.count(&format!("{prefix}.path.count"), value.instance_path.len())?;
        for (index, step) in value.instance_path.iter().enumerate() {
            let prefix = format!("{prefix}.path.{index}");
            for (key, id) in [
                ("reference_id", &step.reference_id),
                ("definition_id", &step.definition_id),
            ] {
                if !id.is_nil() {
                    options.set(&format!("{prefix}.{key}"), uuid(id))?;
                }
            }
            options.transform(&format!("{prefix}.transform"), &step.transform, scale)?;
            options.integer(&format!("{prefix}.geometry_index"), step.geometry_index)?;
            if let Some(value) = &step.evaluation {
                options.component(&prefix, value.component)?;
                evaluation(options, &format!("{prefix}.evaluation"), &value.parameter)?;
            }
        }
        Ok(())
    }

    fn polyedge(&mut self, prefix: &str, value: &HistoryPolyEdge) -> Result<(), CodecError> {
        self.options.set(
            &format!("{prefix}.parameters"),
            real_list(&value.polyedge.parameters),
        )?;
        self.options
            .integer(&format!("{prefix}.evaluation_mode"), value.evaluation_mode)?;
        self.elements(
            &format!("{prefix}.segment"),
            &value.polyedge.segments,
            |this, prefix, segment| {
                this.object_reference(&format!("{prefix}.curve"), &segment.reference.curve)?;
                let options = &mut this.options;
                options.bool(&format!("{prefix}.reversed"), segment.reversed)?;
                options.interval(&format!("{prefix}.domain"), segment.domain)?;
                options.interval(
                    &format!("{prefix}.sub_domain"),
                    segment.reference.sub_domain,
                )?;
                options.interval(&format!("{prefix}.proxy_domain"), segment.proxy_domain)?;
                if let Some(domains) = &segment.reference.domains {
                    options.interval(&format!("{prefix}.edge_domain"), domains.edge)?;
                    options.interval(&format!("{prefix}.trim_domain"), domains.trim)?;
                }
                Ok(())
            },
        )
    }

    fn subd_edge_chain(&mut self, prefix: &str, value: &SubdEdgeChain) -> Result<(), CodecError> {
        self.object(&format!("{prefix}.subd"), &value.subd_id)?;
        let Some(edges) = &value.edges else {
            self.unread.chains += 1;
            return Ok(());
        };
        self.elements(&format!("{prefix}.edge"), edges, |this, prefix, edge| {
            this.options
                .set(&format!("{prefix}.id"), integer(i64::from(edge.id)))?;
            this.options
                .bool(&format!("{prefix}.reversed"), edge.reversed)
        })
    }

    /// One embedded geometry: its class, and its values where the class is a
    /// point, a point cloud, a curve or a surface. A null object has no key.
    fn geometry(&mut self, prefix: &str, value: &EmbeddedGeometry) -> Result<(), CodecError> {
        if value.class_id.is_nil() {
            return Ok(());
        }
        self.options
            .set(&format!("{prefix}.class"), uuid(&value.class_id))?;
        if !crate::curves::supported_class(value.class_id) {
            self.unread.unformed += 1;
            return Ok(());
        }
        let Some(scale) = self.source.scale else {
            self.unread.unbound += 1;
            return Ok(());
        };
        match self.embedded(prefix, value, scale) {
            Ok(Stated::Whole) => Ok(()),
            Ok(Stated::Part) => {
                self.unread.unformed += 1;
                Ok(())
            }
            Err(GeometryError::Codec(error)) => Err(error),
            Err(_) => {
                self.unread.failed += 1;
                Ok(())
            }
        }
    }

    fn embedded(
        &mut self,
        prefix: &str,
        value: &EmbeddedGeometry,
        scale: MillimeterScale,
    ) -> Result<Stated, GeometryError> {
        let ctx = self.source.expand.ctx();
        let data = self.source.expand.data();
        let range = value.class_data_range.clone();
        let archive = self.source.archive;
        if value.class_id == crate::curve_on_surface::CLASS {
            let value = crate::curve_on_surface::decode(ctx, data, range, scale, archive, 0)?;
            let options = &mut self.options;
            options
                .text(&format!("{prefix}.form"), "curve_on_surface")
                .map_err(GeometryError::Codec)?;
            options
                .curve(
                    &format!("{prefix}.parameter_curve"),
                    &value.parameter_curve,
                    Space::Parameter,
                )
                .map_err(GeometryError::Codec)?;
            if let Some(curve) = &value.model_curve {
                options
                    .curve(&format!("{prefix}.model_curve"), curve, Space::Model)
                    .map_err(GeometryError::Codec)?;
            }
            options
                .surface(&format!("{prefix}.support_surface"), &value.surface, scale)
                .map_err(GeometryError::Codec)?;
            return Ok(surface_stated(value.support_class, &value.surface));
        }
        let decoded = crate::curves::decode(ctx, data, value.class_id, range, scale, archive)?;
        let options = &mut self.options;
        match decoded {
            DecodedGeometry::Point { position, .. } => options
                .text(&format!("{prefix}.form"), "point")
                .and_then(|()| {
                    options.set(&format!("{prefix}.point"), NativeOption::Point(position))
                })
                .map(|()| Stated::Whole),
            DecodedGeometry::PointCloud(cloud) => {
                self.unread.repairs += cloud.warnings.len();
                let stated = if cloud.has_channels {
                    Stated::Part
                } else {
                    Stated::Whole
                };
                options
                    .text(&format!("{prefix}.form"), "point_cloud")
                    .and_then(|()| {
                        let points = cloud.points.into_iter().map(NativeOption::Point).collect();
                        options.set(&format!("{prefix}.points"), NativeOption::List(points))
                    })
                    .map(|()| stated)
            }
            DecodedGeometry::Curve { curve } => options
                .curve(prefix, &curve, Space::Model)
                .map(|()| Stated::Whole),
            DecodedGeometry::Surface { surface } => options
                .surface(prefix, &surface, scale)
                .map(|()| surface_stated(value.class_id, &surface)),
        }
        .map_err(GeometryError::Codec)
    }
}

/// How much of an embedded geometry its keys hold.
enum Stated {
    Whole,
    Part,
}

/// The keys of a surface hold its carrier: not the clipping of a clipping
/// plane, and not the construction of a surface of revolution or a sum
/// surface.
fn surface_stated(class: Uuid, surface: &DecodedSurface) -> Stated {
    match surface {
        DecodedSurface::Typed { .. } if class != crate::surfaces::CLIPPING_PLANE_SURFACE => {
            Stated::Whole
        }
        DecodedSurface::Typed { .. } | DecodedSurface::Procedural { .. } => Stated::Part,
    }
}

fn evaluation(
    options: &mut Options<'_, '_>,
    prefix: &str,
    value: &EvaluationParameter,
) -> Result<(), CodecError> {
    options.integer(&format!("{prefix}.type"), value.parameter_type)?;
    options.component(prefix, value.component)?;
    for (index, parameter) in value.parameters.into_iter().enumerate() {
        options.scalar(&format!("{prefix}.parameter.{index}"), parameter)?;
    }
    for (index, interval) in value.intervals.into_iter().enumerate() {
        if let Some(interval) = interval {
            options.interval(&format!("{prefix}.interval.{index}"), interval)?;
        }
    }
    Ok(())
}

/// The stored color bytes: red, green, blue, and alpha (0 is opaque).
fn color(value: [u8; 4]) -> NativeOption {
    NativeOption::List(
        value
            .into_iter()
            .map(|channel| integer(i64::from(channel)))
            .collect(),
    )
}

fn vector(value: FiniteVector<3>) -> NativeOption {
    let [x, y, z] = value.get();
    FiniteVector3::new(Vector3::new(x, y, z))
        .map_or_else(|| real_list(&value.get()), NativeOption::Vector)
}

fn source_settings(record: &HistoryRecord) -> Result<NativeOptions, CodecError> {
    let mut settings = NativeOptions::default();
    settings.insert(
        codec_name("record_version")?,
        integer(i64::from(record.version)),
    );
    if let Some(record_type) = record.record_type {
        settings.insert(
            codec_name("record_type")?,
            text_or_blank(record_type.name().to_owned()),
        );
    }
    if let Some(copy_on_replace) = record.copy_on_replace {
        settings.insert(codec_name("copy_on_replace")?, boolean(copy_on_replace));
    }
    Ok(settings)
}

fn native_feature(
    id: FeatureId,
    name: Option<String>,
    operation: FeatureOperation,
    unstated: Option<Unstated>,
    native_ref: String,
) -> Feature {
    Feature {
        unstated,
        id,
        name,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: cadmpeg_ir::native::native_record_id(native_ref),
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Lower a design scope to the records used by the `SolidCraft` writer.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::graph::dependency_order;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::taken_names::TakenNames;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr_eval::cache_value;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::queries::configured::{ConfiguredFeature, ConfiguredParameter};
use cadmpeg_ir::queries::history::{DependencyEdgeKind, DependencyNode};
use cadmpeg_ir::queries::state_view::{EvaluationResolver, ResolvedState};
use cadmpeg_ir::queries::timeline::{ScopeTimeline, Timelines};
use cadmpeg_lower::parameter_table::{parameter_table, NoExpression};

use super::expr::{self, Names, Rendered};

#[derive(Clone, Copy)]
pub(super) struct PlaneFrame {
    pub origin: [f64; 3],
    pub x_axis: [f64; 3],
    pub normal: [f64; 3],
}

impl PlaneFrame {
    pub(super) fn from_axes(
        origin: cadmpeg_ir::scalar::FinitePoint3,
        x_axis: cadmpeg_ir::scalar::UnitVector3,
        normal: cadmpeg_ir::scalar::UnitVector3,
    ) -> Self {
        let origin = origin.get();
        let x_axis = cadmpeg_ir::math::Vector3::from(x_axis);
        let normal = cadmpeg_ir::math::Vector3::from(normal);
        Self {
            origin: [origin.x, origin.y, origin.z],
            x_axis: [x_axis.x, x_axis.y, x_axis.z],
            normal: [normal.x, normal.y, normal.z],
        }
    }

    pub(super) fn agrees(&self, other: &Self, tolerance: f64) -> bool {
        let close = |left: [f64; 3], right: [f64; 3]| {
            left.iter()
                .zip(right)
                .all(|(left, right)| (left - right).abs() <= tolerance)
        };
        close(self.origin, other.origin)
            && close(self.x_axis, other.x_axis)
            && close(self.normal, other.normal)
    }
}

impl From<&cadmpeg_ir::design::construction::PlaneValue> for PlaneFrame {
    fn from(plane: &cadmpeg_ir::design::construction::PlaneValue) -> Self {
        Self::from_axes(plane.origin, plane.x_axis, plane.normal)
    }
}

impl From<&cadmpeg_ir::design::construction::FrameValue> for PlaneFrame {
    fn from(frame: &cadmpeg_ir::design::construction::FrameValue) -> Self {
        Self::from_axes(frame.origin, frame.x_axis, frame.z_axis)
    }
}

pub(super) struct SplitFaceMeta {
    pub target_id: u64,
    pub body: String,
    pub plane_origin: [f64; 3],
    pub plane_normal: [f64; 3],
    pub faces: Vec<String>,
}

/// What becomes of an edge set that is not stated whole.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PartialSets {
    /// Its feature is refused.
    #[default]
    Refuse,
    /// Its named edges are written, where the design cannot be written otherwise.
    Write,
}

/// The bodies that the writer counts.
#[derive(Clone, Copy)]
pub(super) struct BodyTotal {
    pub count: usize,
    /// Whether a pattern or a move made copies, which `count` leaves out.
    pub has_copies: bool,
}

#[derive(Default)]
pub(super) struct Lineage {
    pub body_counter: crate::body_counter::BodyCounter<FeatureId>,
    pub active_bodies: Vec<String>,
    /// [`Self::body_total`] before the first rolled-back feature.
    pub live_total: Option<BodyTotal>,
    pub feature_bodies: BTreeMap<FeatureId, String>,
    pub body_ids: BTreeMap<BodyId, String>,
    pub datum_planes: BTreeMap<FeatureId, u64>,
    pub datum_plane_frames: BTreeMap<FeatureId, PlaneFrame>,
    /// The distances, as expressions of parameters, of the datum planes that
    /// are offsets of an origin plane.
    pub datum_offsets: BTreeMap<FeatureId, String>,
    pub splits: BTreeMap<FeatureId, SplitFaceMeta>,
    pub losses: RefCell<Vec<cadmpeg_ir::report::loss::LossNote>>,
    pub sketch_frames: BTreeMap<SketchId, ([f64; 3], [f64; 3])>,
    /// The normals of the sketches whose record states a plane that no edit
    /// turns.
    pub fixed_normals: BTreeMap<SketchId, [f64; 3]>,
    pub producers: BTreeMap<FeatureId, ProducerMeta>,
    /// Only emitted parameters have names. A missing binding must fail at
    /// the consuming feature so the builder can try a stored-state cut.
    pub parameters: Names,
    pub features: BTreeMap<FeatureId, u64>,
    /// Whether each feature has the id and each parameter the name that a
    /// `SolidCraft` design gave it, so that a record of that design names
    /// them as the document does.
    pub keeps_source_names: bool,
    pub sketches: BTreeMap<SketchId, super::sketch::SketchEntityMap>,
    /// Bodies whose topology after an operation is not tracked, so a later
    /// feature cannot use them as a target, a tool, a face anchor, or an edge.
    pub unavailable_bodies: BTreeSet<String>,
    /// Features whose bodies, faces, or edges a later feature cannot reference.
    pub unavailable_features: BTreeSet<FeatureId>,
    /// A feature that the writer left out made or changed a body, so the one
    /// body in `active_bodies` can be another than an unread pick means.
    pub omits_bodies: bool,
    /// Bodies each feature modifies, when the writer recorded them.
    pub feature_targets: BTreeMap<FeatureId, Vec<String>>,
    pub partial_sets: PartialSets,
    /// Set when a feature is refused for such a set. All attempts at one
    /// document share it.
    pub refused_partial_set: Rc<Cell<bool>>,
}

pub(super) enum ProducerMeta {
    Extrude {
        target_id: u64,
        sketch: SketchId,
        body: String,
        plane_origin: [f64; 3],
        plane_normal: [f64; 3],
        reversed: bool,
        symmetric: bool,
        start_offset: bool,
        two_sided: bool,
    },
    PrimitiveBox {
        target_id: u64,
        body: String,
        corner: [f64; 3],
        size: Option<[f64; 3]>,
    },
    PrimitiveCylinder {
        target_id: u64,
        body: String,
        base: [f64; 3],
        axis: [f64; 3],
    },
}

impl ProducerMeta {
    fn body(&self) -> &str {
        match self {
            Self::Extrude { body, .. }
            | Self::PrimitiveBox { body, .. }
            | Self::PrimitiveCylinder { body, .. } => body,
        }
    }
}

impl Lineage {
    /// Notes that the document has no record of `feature`.
    pub(super) fn leave_out(&mut self, feature: &FeatureId) {
        self.features.remove(feature);
        self.unavailable_features.insert(feature.clone());
    }

    pub(super) fn require_body(&self, body: &str) -> Result<(), CodecError> {
        if self.unavailable_bodies.contains(body) {
            Err(refuse(format!(
                "SolidCraft body {body} lineage is unavailable"
            )))
        } else {
            Ok(())
        }
    }

    fn feature_body_name(&self, feature: &FeatureId) -> Option<&str> {
        self.feature_bodies
            .get(feature)
            .map(String::as_str)
            .or_else(|| self.splits.get(feature).map(|split| split.body.as_str()))
            .or_else(|| {
                self.feature_targets
                    .get(feature)
                    .and_then(|targets| targets.first().map(String::as_str))
            })
            .or_else(|| self.producers.get(feature).map(ProducerMeta::body))
    }

    pub(super) fn require_feature(&self, feature: &FeatureId) -> Result<(), CodecError> {
        if !self.unavailable_features.contains(feature) {
            return Ok(());
        }
        let message = match self.feature_body_name(feature) {
            Some(body) => {
                format!("SolidCraft feature {feature} on body {body} lineage is unavailable")
            }
            None => format!("SolidCraft feature {feature} lineage is unavailable"),
        };
        Err(refuse(message))
    }

    pub(super) fn seal_body(&mut self, body: &str) {
        if !self.unavailable_bodies.insert(body.to_owned()) {
            return;
        }
        let marked: Vec<FeatureId> = self
            .feature_bodies
            .iter()
            .filter(|(_, name)| name.as_str() == body)
            .map(|(id, _)| id.clone())
            .chain(
                self.feature_targets
                    .iter()
                    .filter(|(_, targets)| targets.iter().any(|target| target == body))
                    .map(|(id, _)| id.clone()),
            )
            .chain(
                self.splits
                    .iter()
                    .filter(|(_, split)| split.body == body)
                    .map(|(id, _)| id.clone()),
            )
            .chain(
                self.producers
                    .iter()
                    .filter(|(_, meta)| meta.body() == body)
                    .map(|(id, _)| id.clone()),
            )
            .collect();
        self.unavailable_features.extend(marked);
    }

    /// Forgets `bodies`, which no longer exist: nothing later can use the
    /// features that made or changed them.
    pub(super) fn drop_bodies(&mut self, bodies: &[String]) {
        for body in bodies {
            self.seal_body(body);
            self.unavailable_bodies.remove(body);
        }
        self.active_bodies.retain(|body| !bodies.contains(body));
        self.feature_bodies.retain(|_, body| !bodies.contains(body));
        self.body_ids.retain(|_, body| !bodies.contains(body));
    }

    pub(super) fn body_total(&self) -> BodyTotal {
        BodyTotal {
            count: self.active_bodies.len(),
            has_copies: self.body_counter.is_uncounted(),
        }
    }

    pub(super) fn sole_active_body(&self) -> Result<Option<&String>, CodecError> {
        if self.body_counter.is_uncounted() {
            return Err(refuse(
                "SolidCraft body set is untracked after a feature that allocates bodies",
            ));
        }
        self.refuse_omitted_candidate()?;
        let [body] = self.active_bodies.as_slice() else {
            return Ok(None);
        };
        self.require_body(body)?;
        Ok(Some(body))
    }

    pub(super) fn refuse_omitted_candidate(&self) -> Result<(), CodecError> {
        if self.omits_bodies {
            return Err(refuse(
                "the target body is unread and an omitted component has a body that it can be",
            ));
        }
        Ok(())
    }

    pub(super) fn refuse_untargeted(&self) -> Result<(), CodecError> {
        if self.unavailable_bodies.is_empty() && !self.body_counter.is_uncounted() {
            return Ok(());
        }
        Err(refuse(
            "SolidCraft untargeted feature cannot choose a body while another body's lineage is unavailable",
        ))
    }
}

/// The id that a `SolidCraft` design gave the feature `id`. The writer gives
/// the id back to the feature, so that a design keeps the ids of its
/// features through other formats.
fn native_feature(id: &str) -> Option<u64> {
    let key = id.strip_prefix("solidcraft:design:feature#")?;
    let number = key.parse::<u64>().ok().filter(|number| *number > 0)?;
    (number.to_string() == key).then_some(number)
}

/// The id that a `SolidCraft` sketch gave the entity or the constraint `id`
/// of kind `kind`.
pub(super) fn native_sketch_part<'a>(id: &'a str, kind: &str) -> Option<&'a str> {
    let key = id
        .strip_prefix("solidcraft:design:")?
        .strip_prefix(kind)?
        .strip_prefix('#')?;
    let (feature, name) = key.split_once("%3A")?;
    let plain = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric());
    (feature.bytes().all(|b| b.is_ascii_digit()) && plain(name) && name != "origin").then_some(name)
}

#[derive(Clone)]
pub(super) struct LoweredParameter {
    pub name: String,
    pub expression: String,
    pub unit: Option<&'static str>,
    /// Whether a `SolidCraft` design states that a dimension of the model
    /// made the parameter.
    pub model: bool,
}

#[derive(Clone)]
pub(super) struct LoweredFeature {
    pub feature: Feature,
    pub id: u64,
    pub suppressed: bool,
    pub rolled_back: bool,
    /// Whether a container around the feature has a placement, so that the
    /// feature's coordinates are not those of the timeline.
    pub in_placed_container: bool,
}

pub(super) struct LoweredDesign {
    pub scope: Option<ProductDefinitionId>,
    pub configuration: Option<ConfigurationId>,
    pub lineage: Lineage,
    pub parameters: Vec<LoweredParameter>,
    pub features: Vec<LoweredFeature>,
    pub order: Order,
}

/// Where the order of the features comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    /// The containers state it, or it changes no body.
    Stated,
    /// An unordered container holds features that make or change bodies. Each
    /// feature stands after those that it reads.
    Derived,
    /// The features cannot stand in one timeline, for this reason.
    Unusable(&'static str),
}

fn refuse(message: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(message.into())
}

fn parameter_names(parameters: &[&DesignParameter]) -> (Names, Names) {
    let mut names = Names::new();
    let mut original_names = Names::new();
    let mut taken = TakenNames::default();
    let bases: Vec<_> = parameters
        .iter()
        .map(|parameter| match &parameter.name {
            Some(name) => {
                original_names.insert(parameter.id.clone(), name.as_str().to_owned());
                cadmpeg_ir::codec::taken_names::legal_identifier(
                    name.as_str(),
                    crate::history::is_reserved_name,
                )
            }
            None => "parameter".to_owned(),
        })
        .collect();
    for base in &bases {
        taken.keep(base);
    }
    for (parameter, base) in parameters.iter().zip(&bases) {
        names.insert(parameter.id.clone(), taken.unique(base, "_", 2));
    }
    (names, original_names)
}

fn cached_literal(
    parameter: &DesignParameter,
    state: Option<&ConfiguredParameter>,
) -> Option<String> {
    if matches!(parameter.definition, ParameterDefinition::Unset) {
        return None;
    }
    let cache = match state {
        Some(state) => state.value.as_ref()?,
        None => parameter.value.as_ref()?,
    };
    let value = cache_value(parameter.kind.as_ref()?, cache)?;
    expr::literal(&value, super::parameter_unit(parameter))
}

pub(super) fn lower_parameters(
    mut parameters: Vec<&DesignParameter>,
    configured: &BTreeMap<ParameterId, ConfiguredParameter>,
    base: bool,
    lineage: &mut Lineage,
) -> Vec<LoweredParameter> {
    let losses = lineage.losses.get_mut();
    parameters.retain(|parameter| {
        if parameter.kind != Some(ValueKind::Text) {
            return true;
        }
        losses.push(
            crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.note(format!(
                "The writer omits parameter {}. The parameter value is text.",
                parameter.id
            )),
        );
        false
    });
    let (names, original_names) = parameter_names(&parameters);
    lineage.keeps_source_names =
        (names.iter()).all(|(id, name)| original_names.get(id) == Some(name));
    let expressions = parameters
        .iter()
        .map(|parameter| {
            let expression = match configured.get(&parameter.id) {
                Some(state) => state.expression.as_ref(),
                None => parameter.definition.expression(),
            };
            (&parameter.id, expression)
        })
        .collect::<Vec<_>>();
    let mut table = parameter_table(
        &expressions,
        |_, expression| {
            let expression = expression.ok_or("no expression")?;
            expr::translate(expression, &names, &original_names, base)
        },
        |_, rendered, _| Ok(rendered),
        |index, _| {
            let parameter = parameters[index];
            let text = cached_literal(parameter, configured.get(&parameter.id))?;
            Some(Rendered {
                text,
                flattened_measure: false,
            })
        },
    );
    losses.extend(
        ListedExportLoss::DependencyCycleBroken.note(
            "SolidCraft",
            "does not write the expressions of these parameters, each of which closes a cycle of \
         parameter references",
            table
                .cycle_breaks()
                .map(|index| parameters[index].id.to_string()),
        ),
    );
    let entry = |index: usize, reason: &NoExpression<String>| {
        let id = &parameters[index].id;
        match reason {
            NoExpression::NoForm(reason) => format!("{id} ({reason})"),
            NoExpression::ReadsOmitted(read) => format!("{id} (reads omitted parameter {read})"),
            NoExpression::ClosesCycle => format!("{id} (closes a cycle of references)"),
        }
    };
    losses.extend(ListedExportLoss::ParameterFlattened.note(
        "SolidCraft",
        "writes cached values for parameters",
        table.rows.iter().filter_map(|row| match &row.instead {
            None | Some(NoExpression::ClosesCycle) => None,
            Some(reason) => Some(entry(row.index, reason)),
        }),
    ));
    losses.extend(
        ListedExportLoss::ParameterFlattened.note(
            "SolidCraft",
            "omits parameters without a writable expression or usable cache",
            table
                .omitted
                .iter()
                .map(|(index, reason)| entry(*index, reason)),
        ),
    );
    table.rows.sort_unstable_by_key(|row| row.index);
    let mut measures = Vec::new();
    let mut renamed = Vec::new();
    let mut lowered = Vec::new();
    for row in table.rows {
        let parameter = parameters[row.index];
        if row.content.flattened_measure {
            measures.push(parameter.id.to_string());
        }
        let name = names[&parameter.id].clone();
        let original = original_names.get(&parameter.id).map(String::as_str);
        if original != Some(name.as_str()) {
            renamed.push(format!(
                "{}: {} -> {name}",
                parameter.id,
                original.unwrap_or("<unnamed>")
            ));
        }
        lineage
            .parameters
            .insert(parameter.id.clone(), name.clone());
        lowered.push(LoweredParameter {
            name,
            expression: row.content.text,
            unit: super::parameter_unit(parameter).map(UnitSymbol::name),
            model: parameter.source_settings.iter().any(|(name, option)| {
                name.as_str() == "solidcraft:model"
                    && *option
                        == cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(true))
            }),
        });
    }
    losses.extend(ListedExportLoss::ParameterFlattened.note(
        "SolidCraft",
        "replaces measures with cached literals in parameters",
        measures,
    ));
    losses.extend(ListedExportLoss::ParameterRenamed.note(
        "SolidCraft",
        "renames parameters",
        renamed,
    ));
    lowered
}

struct Placed<'a> {
    feature: &'a Feature,
    rolled_back: bool,
    in_placed_container: bool,
}

fn placed_features<'a>(
    ir: &'a CadIr,
    timelines: &Timelines<'a>,
    states: &BTreeMap<FeatureId, ConfiguredFeature>,
    scope: &'a DesignScope,
) -> Result<(Vec<Placed<'a>>, Order), CodecError> {
    let features = ir
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<BTreeMap<_, _>>();
    let timeline = timelines.of(scope);
    if let Some(problem) = timeline.problems.first() {
        return Err(refuse(problem.to_string()));
    }
    let mut order = Order::Stated;
    let mut placed = timeline
        .features
        .iter()
        .map(|placed| {
            let feature = *features
                .get(placed.feature)
                .ok_or_else(|| refuse("a feature is missing"))?;
            let definition = states
                .get(&feature.id)
                .and_then(|state| state.definition.as_ref())
                .unwrap_or(&feature.definition);
            let in_group = timeline
                .around(placed)
                .any(|(container, _)| matches!(container, Container::Unordered { .. }));
            if in_group
                && !matches!(
                    definition.operation,
                    FeatureOperation::Sketch(_)
                        | FeatureOperation::Datum(_)
                        | FeatureOperation::Spreadsheet(_)
                        | FeatureOperation::Joint(_)
                )
            {
                order = Order::Derived;
            }
            Ok(Placed {
                feature,
                rolled_back: placed.rolled_back,
                in_placed_container: timeline.around(placed).any(|(container, _)| {
                    matches!(
                        container,
                        Container::Ordered {
                            placement: Some(_),
                            ..
                        }
                    )
                }),
            })
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    let mut containers = timeline.containers.iter().map(|held| held.container);
    if !placed.is_empty() && containers.any(|held| matches!(held, Container::Unstated { .. })) {
        order = Order::Unusable("the source does not state whether its features have an order");
    }
    if order == Order::Derived {
        let sorted = reading_order(ir, &timeline)?;
        let rolled_back = sorted.iter().map(|at| placed[*at].rolled_back);
        if sorted.len() < placed.len() {
            order = Order::Unusable("features of a group read each other in a cycle");
        } else if !rolled_back.is_sorted() {
            order = Order::Unusable("a feature reads another one that is rolled back");
        } else {
            let mut unsorted: Vec<_> = placed.into_iter().map(Some).collect();
            placed = sorted
                .into_iter()
                .filter_map(|at| unsorted[at].take())
                .collect();
        }
    }
    Ok((placed, order))
}

/// The places of the features of `timeline`, each feature after those that it
/// names and after the one before it in an ordered container. Features of a
/// cycle, and their readers, have no place.
fn reading_order(ir: &CadIr, timeline: &ScopeTimeline<'_>) -> Result<Vec<usize>, CodecError> {
    let reads = ir
        .design_dependencies()
        .map_err(|error| refuse(error.to_string()))?;
    let features = &timeline.features;
    let places: BTreeMap<_, _> = features
        .iter()
        .enumerate()
        .map(|(at, held)| (held.feature, at))
        .collect();
    let earlier = |at: usize| {
        let node = DependencyNode::Feature(features[at].feature.clone());
        let mut earlier: BTreeSet<_> = reads
            .direct_edges(&node)
            .iter()
            .filter(|edge| edge.kind != DependencyEdgeKind::StateRead)
            .filter_map(|edge| match &edge.to {
                DependencyNode::Feature(id) => places.get(id).copied(),
                DependencyNode::Parameter(_) => None,
            })
            .filter(|read| *read != at)
            .collect();
        let (mut start, mut around) = (at, Some(features[at].container));
        while let Some(held) = around.map(|at| &timeline.containers[at]) {
            if matches!(held.container, Container::Ordered { .. }) && start > held.features.start {
                earlier.insert(start - 1);
            }
            start = held.features.start;
            around = held.parent.map(|(parent, _)| parent);
        }
        earlier
    };
    Ok(dependency_order(features.len(), earlier, |at| {
        (features[at].rolled_back, at)
    }))
}

pub(super) fn lower(ir: &CadIr) -> Result<LoweredDesign, CodecError> {
    let scope = ir.root_scope();
    let timelines = Timelines::new(&ir.design);
    for other in &ir.design.scopes {
        if scope.is_some_and(|scope| scope.definition == other.definition) {
            continue;
        }
        if !timelines.of(other).features.is_empty()
            || ir
                .design
                .parameters
                .iter()
                .any(|parameter| parameter.scope == other.definition)
        {
            return Err(refuse(
                "features or parameters in a non-root product scope are unsupported",
            ));
        }
    }
    let (configured, states) = match scope {
        Some(s) => (
            ir.configured_parameters(&s.definition, s.active_configuration.as_ref())
                .map_err(|e| refuse(e.to_string()))?,
            ir.configured_feature_states(&s.definition, s.active_configuration.as_ref())
                .map_err(|e| refuse(e.to_string()))?,
        ),
        None => (BTreeMap::new(), BTreeMap::new()),
    };
    let mut lineage = Lineage::default();
    let parameters = ir
        .design
        .parameters
        .iter()
        .filter(|p| scope.is_none_or(|s| p.scope == s.definition))
        .collect();
    let base =
        scope.is_none_or(|s| s.active_configuration.is_none() && s.active_arrangements.is_empty());
    let lowered_parameters = lower_parameters(parameters, &configured, base, &mut lineage);
    let (placed, order) = match scope {
        Some(scope) => placed_features(ir, &timelines, &states, scope)?,
        None => {
            let features = ir.design.features.iter().map(|feature| Placed {
                feature,
                rolled_back: false,
                in_placed_container: false,
            });
            (features.collect(), Order::Stated)
        }
    };
    let mut native = BTreeSet::new();
    let stated: Vec<Option<u64>> = placed
        .iter()
        .map(|placed| native_feature(placed.feature.id.as_str()).filter(|id| native.insert(*id)))
        .collect();
    lineage.keeps_source_names &= stated.iter().all(Option::is_some);
    let mut next = 0_u64;
    let mut features = Vec::new();
    for (placed, stated) in placed.into_iter().zip(stated) {
        let mut feature = placed.feature.clone();
        let id = feature.id.clone();
        let suppressed = if scope.is_some() {
            let state = states
                .get(&id)
                .ok_or_else(|| refuse("a configured feature is missing"))?;
            if let Some(definition) = &state.definition {
                feature.definition = definition.clone();
            }
            match state.suppressed {
                Some(suppressed) => suppressed,
                None if feature.suppressed.is_none() => false,
                None => return Err(refuse(format!("feature {id} has unresolved suppression"))),
            }
        } else {
            feature
                .suppressed_under([], |id| {
                    match (ir.design.parameters.iter())
                        .find(|parameter| &parameter.id == id)
                        .and_then(|parameter| parameter.value.as_ref())
                    {
                        Some(ParameterValue::Boolean(value)) => Ok(Some(*value)),
                        _ => Err(refuse("a feature has unresolved suppression")),
                    }
                })?
                .unwrap_or(false)
        };
        if let Some((parameter, _)) = feature.suppressed.as_ref().and_then(Dimension::binding) {
            lineage
                .losses
                .get_mut()
                .extend(ListedExportLoss::ParameterFlattened.note(
                    "SolidCraft",
                    "writes fixed suppression for parameter and feature",
                    [format!("{parameter} -> {id}")],
                ));
        }
        let target = match stated {
            Some(target) => target,
            None => loop {
                next = next
                    .checked_add(1)
                    .ok_or_else(|| refuse("the feature ids are exhausted"))?;
                if !native.contains(&next) {
                    break next;
                }
            },
        };
        lineage.features.insert(id, target);
        features.push(LoweredFeature {
            feature,
            id: target,
            suppressed,
            rolled_back: placed.rolled_back,
            in_placed_container: placed.in_placed_container,
        });
    }
    Ok(LoweredDesign {
        scope: scope.map(|s| s.definition.clone()),
        configuration: scope.and_then(|s| s.active_configuration.clone()),
        lineage,
        parameters: lowered_parameters,
        features,
        order,
    })
}

pub(super) fn identity_state(
    ir: &CadIr,
    states: &mut EvaluationResolver<'_>,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    position: &Position,
    limits: &ResourceLimits,
) -> Result<Option<ResolvedState>, CodecError> {
    let of = Evaluated::State(position.clone());
    let Some(evaluation) = ir.design.evaluation_of(Some(scope), configuration, &of) else {
        return Ok(None);
    };
    match states.resolve(&evaluation.id, limits) {
        Ok(state) => Ok(Some(state)),
        Err(error) => match error.resource_limit() {
            Some(limit) => Err(CodecError::ResourceLimit(limit)),
            None => Ok(None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::configuration::{
        Arrangement, DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
    };
    use cadmpeg_ir::design::container::{Rollback, UnorderedKind};
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{
        parse, Expression, ExpressionDialect, ExpressionToken, Measure, MeasureKind, MeasureTarget,
        Neutral, Node,
    };
    use cadmpeg_ir::design::feature::Driver;
    use cadmpeg_ir::design::ids::{ArrangementId, ContainerId};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::{Member, Position};
    use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
    use cadmpeg_ir::design::units::{Quantity, Unit};
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_test_support::solidcraft::solidcraft_text;

    fn ir() -> CadIr {
        crate::test_support::design_ir(&crate::test_support::box_document("solidcraft/87"))
    }

    fn opaque() -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("other").unwrap()),
            tokens: vec![ExpressionToken::Text("w * 3".into())],
            unplaced: Vec::new(),
        }
    }

    fn reference(id: &ParameterId) -> ParameterRef {
        ParameterRef::new(RefTarget::Parameter(id.clone()))
    }

    fn number(value: f64) -> ParameterValue {
        ParameterValue::Number(FiniteReal::new(value).unwrap())
    }

    fn assert_unavailable(lowered: &LoweredDesign, id: &ParameterId) {
        assert!(!lowered.lineage.parameters.contains_key(id));
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.severity == Severity::Warning
                && note.message.contains(id.as_str())
        }));
        let bound = Dimension::<f64>::Parameter(id.clone());
        let error =
            expr::dimension(Some(&bound), &lowered.lineage.parameters, |n| n, " mm").unwrap_err();
        assert!(error.to_string().contains(id.as_str()));
    }

    #[test]
    fn driven_parameter_uses_numeric_cache() {
        let mut ir = ir();
        let parameter = &mut ir.design.parameters[0];
        parameter.definition = ParameterDefinition::Driven;
        parameter.kind = Some(ValueKind::Quantity(Quantity::LENGTH));
        parameter.unit = None;
        parameter.value = Some(ParameterValue::Number(FiniteReal::new(10.0).unwrap()));
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "10 mm");
        assert_eq!(lowered.parameters[0].unit, Some("mm"));

        ir.design.parameters[0].unit = Some(Unit::from(UnitSymbol::In));
        ir.design.parameters[0].value = Some(number(3.0));
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered.parameters[0].expression,
            format!("{} in", 3.0 / 25.4)
        );
        assert_eq!(lowered.parameters[0].unit, Some("in"));
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.message.contains(ir.design.parameters[0].id.as_str())
        }));
        ir.design.parameters[0].value = None;
        assert_unavailable(&lower(&ir).unwrap(), &ir.design.parameters[0].id);
        ir.design.parameters[0].value = Some(ParameterValue::Text("ten".into()));
        assert_unavailable(&lower(&ir).unwrap(), &ir.design.parameters[0].id);
    }

    #[test]
    fn a_text_parameter_is_omitted_and_a_numeric_reference_is_refused() {
        let mut document = ir();
        let mut text = document.design.parameters[0].clone();
        text.id = "test:lower:parameter#text".try_into().unwrap();
        text.name = cadmpeg_core::text::NonBlankString::new("sketch_text");
        text.kind = Some(ValueKind::Text);
        text.definition = ParameterDefinition::Driven;
        text.value = Some(ParameterValue::Text("pathtext".into()));
        document.design.parameters.push(text.clone());

        let lowered = lower(&document).unwrap();
        assert!(lowered
            .parameters
            .iter()
            .all(|parameter| parameter.name != "sketch_text"));
        assert!(lowered.lineage.losses.borrow().iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.kind()
                && loss.message.contains("test:lower:parameter#text")
        }));

        document.design.parameters[0].definition = ParameterDefinition::Expression(
            Expression::Neutral(Neutral(Node::Reference(reference(&text.id)))),
        );
        document.design.parameters[0].value = None;
        assert_unavailable(
            &lower(&document).unwrap(),
            &document.design.parameters[0].id,
        );
    }

    #[test]
    fn base_scope_and_unique_names() {
        let mut ir = ir();
        let mut second = ir.design.parameters[0].clone();
        second.id = "test:lower:parameter#2".try_into().unwrap();
        ir.design.parameters.push(second);
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered
                .parameters
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["w", "w_2"]
        );
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.renamed"
                && note.severity == Severity::Info
                && note.message.contains("test:lower:parameter#2: w -> w_2")
        }));
        assert_eq!(lowered.features.len(), 1);
        assert!(!lowered.features[0].suppressed);
        assert_eq!(lowered.features[0].id, 1);
    }

    #[test]
    fn a_renamed_parameter_leaves_a_later_legal_name_alone() {
        let mut ir = ir();
        let first = ir.design.parameters[0].clone();
        ir.design.parameters = ["w 1", "w_1", "w_1_2"]
            .into_iter()
            .enumerate()
            .map(|(at, name)| {
                let mut parameter = first.clone();
                parameter.id = format!("test:lower:parameter#{at}").try_into().unwrap();
                parameter.name = NonBlankString::new(name);
                parameter
            })
            .collect();
        let parameters: Vec<_> = ir.design.parameters.iter().collect();
        let (names, _) = super::parameter_names(&parameters);
        let written = parameters.iter().map(|parameter| &names[&parameter.id]);
        assert_eq!(written.collect::<Vec<_>>(), ["w_1", "w_1_3", "w_1_2"]);
    }

    #[test]
    fn unnamed_and_illegal_names_are_reported_and_references_follow_ids() {
        let mut ir = ir();
        ir.design.parameters[0].name = NonBlankString::new("2 widths");
        let mut second = ir.design.parameters[0].clone();
        second.id = "test:lower:parameter#2".try_into().unwrap();
        second.name = None;
        second.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            Node::Reference(reference(&ir.design.parameters[0].id)),
        )));
        ir.design.parameters.push(second);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].name, "_2_widths");
        assert_eq!(lowered.parameters[1].name, "parameter");
        assert_eq!(lowered.parameters[1].expression, "_2_widths");
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.renamed"
                && note.message.contains("2 widths -> _2_widths")
                && note.message.contains("<unnamed> -> parameter")
        }));
    }

    #[test]
    fn an_opaque_parameter_stops_at_its_first_usable_cache() {
        let mut ir = ir();
        let mut foreign = ir.design.parameters[0].clone();
        foreign.id = "test:lower:parameter#foreign".try_into().unwrap();
        foreign.name = NonBlankString::new("depth");
        foreign.definition = ParameterDefinition::Expression(opaque());
        foreign.value = None;
        ir.design.parameters.push(foreign.clone());
        let lowered = lower(&ir).unwrap();
        assert_unavailable(&lowered, &foreign.id);
        assert_eq!(lowered.parameters[0].name, "w");
        assert_eq!(lowered.features.len(), 1);

        let reader = &mut ir.design.parameters[0];
        reader.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse("2 * $0", &[reference(&foreign.id)], &[]).unwrap(),
        )));
        reader.value = Some(number(12.0));
        let lowered = lower(&ir).unwrap();
        assert_unavailable(&lowered, &foreign.id);
        assert_eq!(lowered.parameters[0].expression, "12 mm");
        ir.design.parameters[0].value = None;
        let lowered = lower(&ir).unwrap();
        assert!(lowered.parameters.is_empty());
        assert_unavailable(&lowered, &ir.design.parameters[0].id);

        ir.design.parameters[1].value = Some(number(6.0));
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "2 * depth");
        assert_eq!(lowered.parameters[1].expression, "6 mm");
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.message.contains(foreign.id.as_str())
                && !note.message.contains(ir.design.parameters[0].id.as_str())
        }));
        assert!(super::super::expression_text(&ir, &ir.design.parameters[1]).is_err());
    }

    #[test]
    fn one_parameter_of_a_cycle_is_written_by_its_cached_value() {
        let mut ir = ir();
        let mut second = ir.design.parameters[0].clone();
        second.id = "test:lower:parameter#second".try_into().unwrap();
        second.name = NonBlankString::new("depth");
        let twice = |id: &ParameterId| {
            ParameterDefinition::Expression(Expression::Neutral(Neutral(
                parse("2 * $0", &[reference(id)], &[]).unwrap(),
            )))
        };
        second.definition = twice(&ir.design.parameters[0].id);
        ir.design.parameters[0].definition = twice(&second.id);
        ir.design.parameters[0].value = Some(number(6.0));
        ir.design.parameters.push(second);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "6 mm");
        assert_eq!(lowered.parameters[1].expression, "2 * w");
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/dependency.cycle-broken"
                && note.message.contains(ir.design.parameters[0].id.as_str())
                && !note.message.contains(ir.design.parameters[1].id.as_str())
        }));
    }

    #[test]
    fn only_the_measure_is_frozen_and_patch_cannot_hide_it() {
        let mut ir = ir();
        let mut measured = ir.design.parameters[0].clone();
        measured.id = "test:lower:parameter#measured".try_into().unwrap();
        measured.name = NonBlankString::new("measured");
        let measure = Measure {
            cached: FiniteReal::new(3.0),
            ..Measure::new(MeasureKind::Length, MeasureTarget::Model)
        };
        measured.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse(
                "$0 + @0",
                &[reference(&ir.design.parameters[0].id)],
                &[measure],
            )
            .unwrap(),
        )));
        measured.value = None;
        ir.design.parameters.push(measured.clone());
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[1].expression, "w + 3 mm");
        assert!(lowered.lineage.losses.borrow().iter().any(|loss| {
            loss.code.to_string() == "export/parameter.flattened"
                && loss.message.contains(measured.id.as_str())
        }));
        assert!(super::super::expression_text(&ir, &measured).is_err());
    }

    #[test]
    fn base_arrangement_replaces_expression_cache_definition_and_suppression() {
        let mut ir = ir();
        let id: ArrangementId = "test:lower:arrangement#1".try_into().unwrap();
        let parameter = ir.design.parameters[0].id.clone();
        let mut overrides = Overrides::default();
        overrides.parameters.insert(
            parameter.clone(),
            ParameterOverride {
                expression: Some(opaque()),
                value: Some(number(7.0)),
                ..ParameterOverride::new()
            },
        );
        let mut definition = ir.design.features[0].definition.clone();
        definition.operation = FeatureOperation::Sketch("test:lower:sketch#1".try_into().unwrap());
        overrides.features.insert(
            ir.design.features[0].id.clone(),
            FeatureStateOverride {
                suppressed: Some(true),
                definition: Some(definition.clone()),
                ..FeatureStateOverride::new()
            },
        );
        ir.design.arrangements.push(Arrangement::new(
            id.clone(),
            ir.design.scopes[0].definition.clone(),
            overrides,
        ));
        ir.design.scopes[0].active_arrangements.insert(id);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "7 mm");
        assert!(lowered.features[0].suppressed);
        assert_eq!(lowered.features[0].feature.definition, definition);

        ir.design.arrangements[0]
            .overrides
            .parameters
            .get_mut(&parameter)
            .unwrap()
            .value = None;
        assert_unavailable(&lower(&ir).unwrap(), &parameter);
        ir.design.arrangements[0].overrides.parameters.clear();
        ir.design.parameters[0].definition = ParameterDefinition::Driven;
        ir.design.parameters[0].value = Some(number(5.0));
        assert_unavailable(&lower(&ir).unwrap(), &parameter);
    }

    #[test]
    fn unknown_suppression_does_not_default_to_active() {
        let mut ir = ir();
        let flag = &mut ir.design.parameters[0];
        flag.definition = ParameterDefinition::Expression(opaque());
        flag.kind = Some(ValueKind::Boolean);
        flag.unit = None;
        flag.value = None;
        ir.design.features[0].suppressed = Some(Dimension::Parameter(flag.id.clone()));
        assert!(matches!(lower(&ir), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn refuses_features_and_parameters_in_a_non_root_scope() {
        let mut with_feature = ir();
        let definition: ProductDefinitionId = "test:lower:product-definition#2".try_into().unwrap();
        let mut scope = with_feature.design.scopes[0].clone();
        scope.definition = definition.clone();
        with_feature.design.scopes.push(scope);
        assert!(matches!(
            lower(&with_feature),
            Err(CodecError::NotImplemented(_))
        ));

        let mut with_parameter = ir();
        let mut scope = with_parameter.design.scopes[0].clone();
        scope.definition = definition.clone();
        scope.roots.clear();
        with_parameter.design.scopes.push(scope);
        let mut parameter = with_parameter.design.parameters[0].clone();
        parameter.id = "test:lower:parameter#2".try_into().unwrap();
        parameter.scope = definition;
        with_parameter.design.parameters.push(parameter);
        assert!(matches!(
            lower(&with_parameter),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn configuration_overrides_parameter_and_feature() {
        let mut ir = ir();
        let scope = ir.design.scopes[0].definition.clone();
        let id: ConfigurationId = "test:lower:configuration#1".try_into().unwrap();
        let mut overrides = Overrides::default();
        overrides.parameters.insert(
            ir.design.parameters[0].id.clone(),
            ParameterOverride {
                expression: Some(solidcraft_text("30 mm")),
                ..ParameterOverride::new()
            },
        );
        overrides.features.insert(
            ir.design.features[0].id.clone(),
            FeatureStateOverride {
                suppressed: Some(true),
                ..FeatureStateOverride::new()
            },
        );
        ir.design
            .configurations
            .push(DesignConfiguration::new(id.clone(), scope, overrides));
        ir.design.scopes[0].active_configuration = Some(id);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "30 mm");
        assert!(lowered.features[0].suppressed);
    }

    #[test]
    fn a_group_gives_its_features_the_order_in_which_they_read_each_other() {
        let mut ir = ir();
        let root = ir.design.scopes[0].roots[0].clone();
        let feature = ir.design.features[0].id.clone();
        ir.design.containers[0] = Container::Unordered {
            id: root,
            name: None,
            kind: UnorderedKind::Group,
            members: [Member::Feature(feature.clone())].into_iter().collect(),
        };
        assert_eq!(lower(&ir).unwrap().order, Order::Derived);
        let mut reader = ir.design.features[0].clone();
        reader.id = "test:lower:feature#0".try_into().unwrap();
        reader.driven_by = Some(Driver::Feature(feature.clone()));
        let mut grouped = ir.clone();
        grouped.design.features.insert(0, reader.clone());
        let Container::Unordered { members, .. } = &mut grouped.design.containers[0] else {
            panic!()
        };
        *members = [reader.id.clone(), feature.clone()]
            .map(Member::Feature)
            .into_iter()
            .collect();
        grouped.design.scopes[0].current[0].at =
            Position::After(Member::Feature(reader.id.clone()));
        grouped.design.features[1].definition.operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("test:operation"),
            marker: None,
            geometry: None,
            native_options: [(
                cadmpeg_ir::codec_name!("test:inputs"),
                NativeOption::OrderedSelection(Selection::new(Anchor::Current, Picks::Unread)),
            )]
            .into(),
            source_settings: BTreeMap::new(),
        };
        let lowered = lower(&grouped).unwrap();
        assert_eq!(lowered.order, Order::Derived);
        let ids: Vec<_> = lowered
            .features
            .iter()
            .map(|item| &item.feature.id)
            .collect();
        assert_eq!(ids, [&feature, &reader.id]);
        ir.design.features[0].definition.operation =
            FeatureOperation::Sketch("test:lower:sketch#1".try_into().unwrap());
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.features[0].feature.id, feature);
        ir.design.features[0].definition.operation =
            FeatureOperation::Spreadsheet("test:lower:spreadsheet#1".try_into().unwrap());
        assert_eq!(lower(&ir).unwrap().features[0].feature.id, feature);
    }

    #[test]
    fn nested_container_rollback() {
        let mut ir = ir();
        let original = ir.design.features[0].id.clone();
        let mut second = ir.design.features[0].clone();
        second.id = "test:lower:feature#2".try_into().unwrap();
        ir.design.features.push(second.clone());
        let nested: ContainerId = "test:lower:container#2".try_into().unwrap();
        ir.design.containers.push(Container::Ordered {
            id: nested.clone(),
            name: None,
            kind: cadmpeg_ir::design::container::OrderedKind::Body,
            members: vec![Member::Feature(second.id.clone())],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        let root = ir.design.scopes[0].roots[0].clone();
        let Container::Ordered {
            members, rollback, ..
        } = ir
            .design
            .containers
            .iter_mut()
            .find(|c| c.id() == &root)
            .unwrap()
        else {
            panic!()
        };
        *members = vec![Member::Feature(original), Member::Container(nested.clone())];
        *rollback = Some(Rollback::Before(Member::Container(nested)));
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered
                .features
                .iter()
                .map(|f| f.rolled_back)
                .collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn unit_and_function_parameter_names_are_escaped() {
        let mut ir = ir();
        for reserved in ["m", "mm", "sin", "pi", "PI"] {
            let mut parameter = ir.design.parameters[0].clone();
            parameter.id = format!("test:lower:parameter#{reserved}")
                .try_into()
                .unwrap();
            parameter.name = NonBlankString::new(reserved);
            parameter.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
                parse("1", &[], &[]).unwrap(),
            )));
            parameter.kind = Some(ValueKind::Quantity(Quantity::REAL));
            parameter.unit = None;
            ir.design.parameters.push(parameter);
        }
        let lowered = lower(&ir).unwrap();
        for reserved in ["m", "mm", "sin", "pi", "PI"] {
            let id: ParameterId = format!("test:lower:parameter#{reserved}")
                .try_into()
                .unwrap();
            let written = &lowered.lineage.parameters[&id];
            assert_ne!(
                written, reserved,
                "reserved word {reserved} was not escaped"
            );
        }
    }
}
